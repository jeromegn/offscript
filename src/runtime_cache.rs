//! Private storage for separately compiled runtimes (docs/runtime-split.md):
//! their Wasm, manifest and Wasmtime-compiled native code. Every failure is a
//! miss; writes are atomic; the number of stored files is bounded.
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use rustix::fs::{AtFlags, FileType, Mode, OFlags, fstat, open, openat};

/// At most this many stored files remain after a write, oldest removed first.
const STORED_FILES: usize = 48;
const STORED_PREFIX: &str = "runtime-";

pub(crate) struct FileStore {
    directory: OwnedFd,
}

impl FileStore {
    /// The Test262 runner's private cache directory when it provides one,
    /// otherwise a private directory under the user's cache directory.
    pub(crate) fn open() -> Option<Self> {
        #[cfg(feature = "test262-cache")]
        if let Some(directory) = crate::test262_cache::private_directory() {
            return Some(Self { directory });
        }
        if std::env::var_os("FERROSCRIPT_TEST262_CACHE_DIR").is_some() {
            // A runner asked for its own cache; never fall back to another.
            return None;
        }
        Self::user().ok()
    }

    /// `$FERROSCRIPT_CACHE_DIR`, `$XDG_CACHE_HOME/ferroscript` or
    /// `~/.cache/ferroscript`, then a 0700 `runtimes` directory owned by
    /// this user, opened without following symbolic links.
    fn user() -> Result<Self> {
        let root = match std::env::var_os("FERROSCRIPT_CACHE_DIR") {
            Some(directory) => PathBuf::from(directory),
            None => match std::env::var_os("XDG_CACHE_HOME").filter(|d| !d.is_empty()) {
                Some(directory) => PathBuf::from(directory).join("ferroscript"),
                None => PathBuf::from(std::env::var_os("HOME").context("no home directory")?)
                    .join(".cache/ferroscript"),
            },
        };
        ensure!(root.is_absolute(), "cache directory must be absolute");
        std::fs::create_dir_all(&root).context("create cache directory")?;
        let parent = open(
            &root,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        match rustix::fs::mkdirat(&parent, "runtimes", Mode::RWXU) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(error) => return Err(error.into()),
        }
        let directory = openat(
            &parent,
            "runtimes",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )?;
        let stat = fstat(&directory)?;
        ensure!(
            FileType::from_raw_mode(stat.st_mode) == FileType::Directory
                && stat.st_uid == rustix::process::geteuid().as_raw()
                && stat.st_mode & 0o777 == 0o700,
            "runtime cache must be a 0700 directory owned by this user"
        );
        Ok(Self { directory })
    }

    pub(crate) fn read(&self, name: &str, limit: u64) -> Option<Vec<u8>> {
        debug_assert!(name.starts_with(STORED_PREFIX) && !name.contains('/'));
        let fd = openat(
            &self.directory,
            name,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .ok()?;
        let stat = fstat(&fd).ok()?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
            || stat.st_uid != rustix::process::geteuid().as_raw()
            || stat.st_nlink != 1
            || stat.st_mode & 0o777 != 0o600
            || stat.st_size as u64 > limit
        {
            return None;
        }
        let mut bytes = Vec::with_capacity(stat.st_size as usize);
        File::from(fd).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    pub(crate) fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        ensure!(name.starts_with(STORED_PREFIX) && !name.contains('/'), "invalid stored name");
        let temporary = format!(".{name}.{}.tmp", std::process::id());
        let fd = openat(
            &self.directory,
            &temporary,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::RUSR | Mode::WUSR,
        )
        .context("create stored runtime file")?;
        let renamed = File::from(fd)
            .write_all(bytes)
            .map_err(anyhow::Error::from)
            .and_then(|()| {
                rustix::fs::renameat(&self.directory, &temporary, &self.directory, name)
                    .map_err(anyhow::Error::from)
            });
        if renamed.is_err() {
            let _ = rustix::fs::unlinkat(&self.directory, &temporary, AtFlags::empty());
        }
        renamed?;
        self.evict();
        Ok(())
    }

    fn evict(&self) {
        let Ok(directory) = rustix::fs::Dir::read_from(&self.directory) else {
            return;
        };
        let mut files = Vec::new();
        for entry in directory.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with(STORED_PREFIX) {
                continue;
            }
            if let Ok(stat) =
                rustix::fs::statat(&self.directory, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            {
                files.push(((stat.st_mtime, stat.st_mtime_nsec), name));
            }
        }
        if files.len() <= STORED_FILES {
            return;
        }
        files.sort();
        for (_, name) in &files[..files.len() - STORED_FILES] {
            let _ = rustix::fs::unlinkat(&self.directory, name.as_str(), AtFlags::empty());
        }
    }
}
