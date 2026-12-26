//! Private storage for separately compiled runtimes:
//! their Wasm, manifest and Wasmtime-compiled native code. Every failure is a
//! miss; writes are atomic; the number of stored files is bounded, and
//! storing a build's entry retires those of older builds of the same
//! executable.
#[cfg(all(target_os = "linux", not(offscript_compact)))]
#[path = "runtime_cache_watch.rs"]
pub(crate) mod watch;

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;

use anyhow::{Context, Result, ensure};
use rustix::fs::{AtFlags, FileType, Mode, OFlags, fstat, open, openat};

/// At most this many stored runtime files remain after a write, oldest
/// removed first. Sized to hold multiple runtime targets (e.g. `host_fetch`
/// plus `host_fetch+node_compat`), optional engines, and extracted embedded
/// artifacts without self-eviction.
const STORED_FILES: usize = 128;
const STORED_PREFIX: &str = "runtime-";
/// Compiled program units and native code: at most
/// this many bytes remain after a write, least recently used removed first.
pub(crate) const UNIT_BYTES: u64 = 512 << 20;
const UNIT_PREFIX: &str = "unit-";
const STAGING_PREFIX: &str = ".offscript-write-";

/// A short process stamp and sequence distinguish simultaneous writers,
/// even for the same key. Exclusive creation handles a collision as a miss.
fn staging_name() -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static START: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
    let start = START.get_or_init(|| std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64);
    let serial = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("{STAGING_PREFIX}{:08x}{start:016x}{serial:016x}", std::process::id())
}

/// A killed compiler can leave a partial image. Check only our own staging
/// names while scanning the private cache. A day of grace keeps concurrent
/// publications out of the cleanup path, including a suspended compiler.
fn retire_staging(directory: &OwnedFd, name: &std::ffi::CStr) {
    let Some(token) = name.to_bytes().strip_prefix(STAGING_PREFIX.as_bytes()) else { return };
    if token.len() != 40 || !token.iter().all(u8::is_ascii_hexdigit) { return; }
    let Ok(stat) = rustix::fs::statat(directory, name, AtFlags::SYMLINK_NOFOLLOW) else { return };
    let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else { return };
    if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile && stat.st_nlink == 1
        && stat.st_uid == rustix::process::geteuid().as_raw()
        && (now.as_secs() as i64).saturating_sub(stat.st_mtime) >= 86_400
    {
        let _ = rustix::fs::unlinkat(directory, name, AtFlags::empty());
    }
}

pub(crate) fn security_diagnostic(detail: impl std::fmt::Display) {
    static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !ONCE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("offscript: ignoring unsafe precompiled runtime: {detail}");
    }
}

fn trusted(uid: u32, mode: u32) -> bool {
    (uid == 0 || uid == rustix::process::geteuid().as_raw()) && mode & 0o022 == 0
}

fn stored(name: &str) -> bool {
    (name.starts_with(STORED_PREFIX) || name.starts_with(UNIT_PREFIX)) && !name.contains('/')
}

#[derive(Clone, Copy, PartialEq)]
enum Access { Private, ReadOnly, Publish }

pub(crate) struct FileStore {
    directory: OwnedFd,
    access: Access,
}

/// Publish related files individually, but scan and sort the directory only
/// once. Dropping the batch also enforces the bounds after a partial write.
pub(crate) struct WriteBatch<'a> {
    store: &'a FileStore,
    changed: bool,
}

impl Drop for WriteBatch<'_> {
    fn drop(&mut self) {
        if self.changed && self.store.access == Access::Private {
            self.store.evict();
        }
    }
}

impl FileStore {
    /// The Test262 runner's private cache directory when it provides one,
    /// otherwise a private directory under the user's cache directory.
    pub(crate) fn open() -> Option<Self> {
        #[cfg(all(feature = "test262-cache", target_os = "linux", not(offscript_compact)))]
        if let Some(directory) = crate::test262_cache::private_directory() {
            return Some(Self { directory, access: Access::Private });
        }
        if std::env::var_os("OFFSCRIPT_TEST262_CACHE_DIR").is_some() {
            // A runner asked for its own cache; never fall back to another.
            return None;
        }
        Self::user().ok()
    }

    /// Open the user-owned 0700 runtimes directory without following symlinks.
    fn user() -> Result<Self> {
        Self::in_root(&crate::cache_dir::root().context("no absolute cache directory")?)
    }

    #[cfg(test)]
    pub(crate) fn for_test(root: &std::path::Path) -> Result<Self> { Self::in_root(root) }

    fn in_root(root: &std::path::Path) -> Result<Self> {
        ensure!(root.is_absolute(), "cache directory must be absolute");
        std::fs::create_dir_all(root).context("create cache directory")?;
        let parent = open(
            root,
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
        Ok(Self { directory, access: Access::Private })
    }

    /// Distribution files are native code. Verify every directory component,
    /// without following symlinks, before accepting root/current-user ownership.
    pub(crate) fn distribution(path: &std::path::Path, publish: bool) -> Result<Self> {
        use std::path::Component;
        ensure!(path.is_absolute(), "precompiled directory must be absolute");
        let mut directory = open("/", OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
        for part in path.components() {
            match part {
                Component::RootDir | Component::CurDir => continue,
                Component::Normal(name) => {
                    directory = openat(&directory, name,
                        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
                        Mode::empty())?;
                    let stat = fstat(&directory)?;
                    ensure!(trusted(stat.st_uid, stat.st_mode as u32), "unsafe precompiled directory {}", path.display());
                }
                _ => anyhow::bail!("invalid precompiled directory"),
            }
        }
        Ok(Self { directory, access: if publish { Access::Publish } else { Access::ReadOnly } })
    }

    /// Bounded discovery for caches seeded by page loads before a warm-up
    /// receipt exists. Do not retain source-specific unit names.
    pub(crate) fn runtime_names(&self) -> Option<Vec<String>> {
        let mut names = Vec::new();
        let directory = rustix::fs::Dir::read_from(&self.directory).ok()?;
        for (at, entry) in directory.enumerate() {
            if at >= 4096 { return None; }
            let entry = entry.ok()?;
            let name = entry.file_name().to_str().ok()?;
            if name.starts_with(STORED_PREFIX) {
                if names.len() >= STORED_FILES * 2 { return None; }
                names.push(name.to_owned());
            }
        }
        Some(names)
    }

    pub(crate) fn read(&self, name: &str, limit: u64) -> Option<Vec<u8>> {
        let (file, size) = self.open_file(name, limit)?;
        let mut bytes = Vec::with_capacity(size as usize);
        { file }.read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    /// Cache entries are published by rename, never modified in place. Keep
    /// their immutable bytes file-backed, including across cache eviction.
    pub(crate) fn bytes(&self, name: &str, limit: u64) -> Option<StoredBytes> {
        let (file, size) = self.open_file(name, limit)?;
        let len = usize::try_from(size).ok()?;
        if len == 0 { return None; }
        Some(StoredBytes { file, len })
    }

    /// The stored file `name`, opened and verified as `read` verifies it, and
    /// its size: for mapping native code instead of copying it.
    pub(crate) fn open_file(&self, name: &str, limit: u64) -> Option<(File, u64)> {
        if !stored(name) { return None; }
        let fd = openat(
            &self.directory,
            name,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW
                | if self.access == Access::Private { OFlags::empty() } else { OFlags::NONBLOCK },
            Mode::empty(),
        ).map_err(|error| {
            if self.access != Access::Private && error != rustix::io::Errno::NOENT {
                security_diagnostic(name);
            }
        }).ok()?;
        let stat = fstat(&fd).ok()?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
            || if self.access == Access::Private {
                stat.st_uid != rustix::process::geteuid().as_raw()
                    || stat.st_nlink != 1 || stat.st_mode & 0o777 != 0o600
            } else { !trusted(stat.st_uid, stat.st_mode as u32) }
            || stat.st_size as u64 > limit
        {
            if self.access != Access::Private { security_diagnostic(name); }
            return None;
        }
        if self.access == Access::Private && name.starts_with(UNIT_PREFIX) {
            // Least recently used: a hit counts as a use.
            let _ = rustix::fs::futimens(&fd, &rustix::fs::Timestamps {
                last_access: rustix::fs::Timespec { tv_sec: 0, tv_nsec: rustix::fs::UTIME_NOW },
                last_modification: rustix::fs::Timespec { tv_sec: 0, tv_nsec: rustix::fs::UTIME_NOW },
            });
        }
        Some((File::from(fd), stat.st_size as u64))
    }

    /// Unlink the stored file `name` (only a valid stored name, never through
    /// a symbolic link): a reader that has it open or mapped keeps its inode.
    pub(crate) fn remove(&self, name: &str) {
        if self.access == Access::ReadOnly || !stored(name) { return; }
        let _ = rustix::fs::unlinkat(&self.directory, name, AtFlags::empty());
    }

    pub(crate) fn batch(&self) -> WriteBatch<'_> {
        WriteBatch { store: self, changed: false }
    }

    pub(crate) fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        self.batch().write(name, bytes)
    }

    pub(crate) fn write_with(&self, name: &str, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
        self.batch().write_with(name, write)
    }
}

impl WriteBatch<'_> {
    pub(crate) fn write(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        self.write_with(name, |file| {
            // On Linux a large contiguous write can populate large file
            // folios. A subsequent mmap then faults in substantially more
            // native code than the worker touches. Bound each write while
            // retaining the same temporary file and atomic publication.
            if cfg!(target_os = "linux") && name.ends_with(".cwasm") {
                for chunk in bytes.chunks(64 * 1024) {
                    file.write_all(chunk)?;
                }
            } else {
                file.write_all(bytes)?;
            }
            Ok(())
        })
    }

    /// Publish a tier image and its link record in a single rename. Take
    /// a read-only handle to our own inode before publishing. Reopening
    /// the final name could pick up another writer's code for our metadata.
    pub(crate) fn write_tier(&mut self, name: &str, native: &[u8], record: &[u8]) -> Result<File> {
        let store = self.store;
        ensure!(store.access == Access::Private, "tier code requires the private cache");
        self.publish(name, |file, temporary| {
            // Keep the same bounded writes as standalone native images.
            for bytes in [native, record] {
                for chunk in bytes.chunks(64 * 1024) {
                    file.write_all(chunk)?;
                }
            }
            let reader = openat(&store.directory, temporary,
                OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
                Mode::empty())?;
            let a = fstat(file)?;
            let b = fstat(&reader)?;
            ensure!(a.st_dev == b.st_dev && a.st_ino == b.st_ino
                && b.st_nlink == 1 && b.st_mode & 0o777 == 0o600
                && b.st_uid == rustix::process::geteuid().as_raw(),
                "tier cache file changed during publication");
            Ok(File::from(reader))
        })
    }

    fn write_with(&mut self, name: &str, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
        self.publish(name, |file, _| write(file))
    }

    /// Publish only after the complete record is written successfully.
    fn publish<T>(&mut self, name: &str, write: impl FnOnce(&mut File, &str) -> Result<T>) -> Result<T> {
        ensure!(self.store.access != Access::ReadOnly, "precompiled directory is read-only");
        ensure!(stored(name), "invalid stored name");
        let directory = &self.store.directory;
        // The final key can already approach NAME_MAX. Use an independent
        // name for the temporary file, including when two workers race.
        let temporary = staging_name();
        let fd = openat(
            directory,
            &temporary,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::RUSR | Mode::WUSR,
        )
        .context("create stored runtime file")?;
        let mut file = File::from(fd);
        let written = write(&mut file, &temporary);
        drop(file);
        let renamed = written.and_then(|result| {
            rustix::fs::renameat(directory, &temporary, directory, name)?;
            Ok(result)
        });
        if renamed.is_err() {
            let _ = rustix::fs::unlinkat(directory, &temporary, AtFlags::empty());
        }
        let result = renamed?;
        self.changed = true;
        Ok(result)
    }
}

impl FileStore {
    /// Removes the stored files whose names contain `owner` (one executable
    /// path) but not `current` (its running build): older builds of the same
    /// executable never load again, so they need not wait for the global
    /// bound. Entries of other executables are left to that bound.
    pub(crate) fn retire(&self, owner: &str, current: &str) {
        if self.access != Access::Private { return; }
        debug_assert!(current.contains(owner));
        let Ok(directory) = rustix::fs::Dir::read_from(&self.directory) else {
            return;
        };
        for entry in directory.flatten() {
            let name = entry.file_name().to_string_lossy();
            if stored(&name) && name.contains(owner) && !name.contains(current) {
                let _ = rustix::fs::unlinkat(&self.directory, name.as_ref(), AtFlags::empty());
            }
        }
    }

    fn evict(&self) {
        #[cfg(all(target_os = "linux", not(offscript_compact)))]
        if watch::within_limits(self) {
            return;
        }
        let _ = self.scan_and_evict(false);
    }

    /// Return conservative totals only after a complete scan. Still evict
    /// what we can on a read error, just as when tracking is unavailable.
    fn scan_and_evict(&self, make_room: bool) -> Option<(usize, u64)> {
        let directory = rustix::fs::Dir::read_from(&self.directory).ok()?;
        let mut files = Vec::new();
        let mut units = Vec::new();
        let mut complete = true;
        for entry in directory {
            let Ok(entry) = entry else {
                complete = false;
                continue;
            };
            let name = entry.file_name();
            let unit = name.to_bytes().starts_with(UNIT_PREFIX.as_bytes());
            if !unit && !name.to_bytes().starts_with(STORED_PREFIX.as_bytes()) {
                if self.access == Access::Private { retire_staging(&self.directory, name); }
                continue;
            }
            let stat = match rustix::fs::statat(&self.directory, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => stat,
                Err(rustix::io::Errno::NOENT) => continue,
                Err(_) => {
                    complete = false;
                    continue;
                }
            };
            let entry = ((stat.st_mtime, stat.st_mtime_nsec), name.to_owned(), stat.st_size as u64);
            if unit { units.push(entry) } else { files.push(entry) }
        }
        let remove = |name: &std::ffi::CStr| {
            matches!(
                rustix::fs::unlinkat(&self.directory, name, AtFlags::empty()),
                Ok(()) | Err(rustix::io::Errno::NOENT)
            )
        };
        if files.len() > STORED_FILES {
            files.sort();
            for (_, name, _) in &files[..files.len() - STORED_FILES] {
                complete &= remove(name);
            }
        }
        // At the byte limit, making room for just one file would force
        // another full scan on nearly every promotion. Reclaim at most
        // 16 MiB extra, in LRU order, and spare recently published pairs.
        let mut total = units.iter().fold(0u64, |sum, (_, _, size)| sum.saturating_add(*size));
        let target = if make_room { UNIT_BYTES - (16 << 20) } else { UNIT_BYTES };
        if total > target {
            units.sort();
            let &((newest, _), _, _) = units.last()?;
            for &((seconds, _), ref name, size) in &units {
                if total <= UNIT_BYTES
                    && (total.saturating_sub(size) < target || newest.saturating_sub(seconds) < 60)
                {
                    break;
                }
                complete &= remove(name);
                total = total.saturating_sub(size);
            }
        }
        complete.then_some((files.len().min(STORED_FILES), total))
    }
}

pub(crate) struct StoredBytes {
    file: File,
    len: usize,
}
impl StoredBytes {
    pub(crate) fn map(&self) -> Option<MappedFile> {
        let ptr = unsafe {
            rustix::mm::mmap(std::ptr::null_mut(), self.len, rustix::mm::ProtFlags::READ,
                rustix::mm::MapFlags::PRIVATE, &self.file, 0).ok()?
        };
        // Rust slices require a non-null pointer even on hosts permitting a
        // mapping at address zero. Fall back to positional I/O in that case.
        if ptr.is_null() {
            let _ = unsafe { rustix::mm::munmap(ptr, self.len) };
            return None;
        }
        Some(MappedFile { ptr, len: self.len })
    }

    pub(crate) fn read(&self) -> Option<Vec<u8>> {
        // An owned caller needs independent bytes, not a transient second
        // resident copy in a file mapping. Positional I/O also keeps reads
        // independent of other threads' file cursors.
        let mut bytes = Vec::<u8>::with_capacity(self.len);
        while bytes.len() < self.len {
            let offset = bytes.len();
            let remaining = self.len - offset;
            let count = match rustix::io::pread(
                &self.file, &mut bytes.spare_capacity_mut()[..remaining], offset as u64,
            ) {
                Ok((initialized, _)) => initialized.len(),
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => return None,
            };
            if count == 0 { return None; }
            // pread initialized exactly this prefix of the spare capacity.
            // Errors/EOF leave only the previously initialized prefix live.
            unsafe { bytes.set_len(offset + count); }
        }
        Some(bytes)
    }
}

#[derive(Debug)]
pub(crate) struct MappedFile {
    ptr: *mut std::ffi::c_void,
    len: usize,
}
// The mapping is immutable, owns its address range, and published cache files
// are replaced by rename rather than modified. Last-owner drop unmaps it.
unsafe impl Send for MappedFile {}
unsafe impl Sync for MappedFile {}

impl MappedFile {
    /// Forget pages touched only by decoding. Immutable file bytes remain
    /// available on demand; no retained slice or other mapping is invalidated.
    pub(crate) fn discard_resident(&self) {
        #[cfg(target_os = "linux")]
        let _ = unsafe { rustix::mm::madvise(self.ptr, self.len, rustix::mm::Advice::LinuxDontNeed) };
    }
}
impl AsRef<[u8]> for MappedFile {
    fn as_ref(&self) -> &[u8] {
        // Non-null, read-only mapping of len verified bytes. Published cache
        // files are immutable; replacement/eviction only rename or unlink.
        unsafe { std::slice::from_raw_parts(self.ptr.cast(), self.len) }
    }
}
impl Drop for MappedFile {
    fn drop(&mut self) {
        let _ = unsafe { rustix::mm::munmap(self.ptr, self.len) };
    }
}

#[cfg(test)]
mod tests {
    use super::FileStore;

    #[test]
    fn batch_enforces_bounds_even_after_a_partial_failure() {
        let root = std::env::current_dir().unwrap().join("target")
            .join(format!("runtime-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = FileStore::in_root(&root).unwrap();
        let count = || std::fs::read_dir(root.join("runtimes")).unwrap().count();
        {
            let mut batch = store.batch();
            for i in 0..=super::STORED_FILES {
                batch.write(&format!("runtime-{i}"), b"ok").unwrap();
            }
            assert_eq!(count(), super::STORED_FILES + 1);
            assert!(batch.write("invalid-name", b"ignored").is_err());
        }
        assert_eq!(count(), super::STORED_FILES);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cache_scan_retires_only_old_private_staging_files() {
        let root = std::env::current_dir().unwrap().join("target")
            .join(format!("runtime-staging-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = FileStore::in_root(&root).unwrap();
        let dir = root.join("runtimes");
        let stale = dir.join(super::staging_name());
        let fresh = dir.join(super::staging_name());
        let unrelated = dir.join(".offscript-write-not-a-temporary");
        let link = dir.join(super::staging_name());
        for file in [&stale, &unrelated] {
            std::fs::File::create(file).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
        }
        std::fs::File::create(&fresh).unwrap();
        std::os::unix::fs::symlink(&unrelated, &link).unwrap();
        assert_eq!(store.scan_and_evict(false), Some((0, 0)));
        assert!(!stale.exists());
        assert!(fresh.exists() && unrelated.exists() && link.is_symlink());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_tier_writers_keep_their_own_images() {
        use std::io::Read;
        let root = std::env::current_dir().unwrap().join("target")
            .join(format!("runtime-tier-writers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = FileStore::in_root(&root).unwrap();
        let start = std::sync::Barrier::new(4);
        let name = "unit-other-writer.tier";
        std::thread::scope(|scope| {
            for byte in 1..=4 {
                let (store, start) = (&store, &start);
                scope.spawn(move || {
                    start.wait();
                    let result = store.batch().write_tier(name, &[byte; 65537], &[byte]);
                    start.wait();
                    let mut image = result.unwrap();
                    let mut bytes = Vec::new();
                    image.read_to_end(&mut bytes).unwrap();
                    assert_eq!(bytes, vec![byte; 65538]);
                });
            }
        });
        assert_eq!(std::fs::read_dir(root.join("runtimes")).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn maximum_length_keys_publish_and_replace_atomically() {
        let root = std::env::current_dir().unwrap().join("target")
            .join(format!("runtime-long-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = FileStore::in_root(&root).unwrap();
        let name = format!("unit-{}.wasm", "a".repeat(245));
        assert_eq!(name.len(), 255);
        store.write(&name, b"original").unwrap();
        let held = store.bytes(&name, 1024).unwrap();
        store.write(&name, b"replacement").unwrap();
        assert_eq!(held.read().unwrap(), b"original");
        assert_eq!(store.read(&name, 1024).unwrap(), b"replacement");
        assert_eq!(std::fs::read_dir(root.join("runtimes")).unwrap().count(), 1);
        drop(held);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stored_bytes_survive_replacement_and_eviction() {
        let root = std::env::current_dir().unwrap().join("target")
            .join(format!("runtime-bytes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = FileStore::in_root(&root).unwrap();
        let name = "runtime-mapped-bytes.wasm";
        store.write(name, b"original runtime").unwrap();
        assert!(store.bytes(name, 1).is_none());
        let bytes = std::sync::Arc::new(store.bytes(name, 1024).unwrap());
        store.write(name, b"replacement").unwrap();
        std::fs::remove_file(root.join("runtimes").join(name)).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                let bytes = bytes.clone();
                scope.spawn(move || {
                    let mut first = bytes.read().unwrap();
                    first[0] = b'X';
                    assert_eq!(bytes.read().unwrap(), b"original runtime");
                });
            }
        });
        drop(bytes);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn owned_reads_fill_spare_capacity_and_reject_truncation() {
        let root = std::env::current_dir().unwrap().join("target")
            .join(format!("runtime-owned-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = FileStore::in_root(&root).unwrap();
        let name = "runtime-owned-read.wasm";
        for length in [1, 4097, 1 << 20] {
            let expected: Vec<u8> = (0..length).map(|i| (i % 251) as u8).collect();
            store.write(name, &expected).unwrap();
            let bytes = store.bytes(name, 2 << 20).unwrap();
            let mut first = bytes.read().unwrap();
            assert_eq!(first, expected);
            first[0] ^= 0xff;
            assert_eq!(bytes.read().unwrap(), expected);
            // Simulate a corrupt cache file after the descriptor's length
            // was recorded. A partial read must not publish spare capacity.
            std::fs::OpenOptions::new().write(true)
                .open(root.join("runtimes").join(name)).unwrap()
                .set_len((length / 2) as u64).unwrap();
            assert!(bytes.read().is_none());
        }
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Storing a build's entry removes older builds of the same executable,
    /// keeps that build's other variants and other executables' entries, and
    /// the global bound still applies.
    #[test]
    fn older_builds_of_the_same_executable_are_retired() {
        let root = std::env::temp_dir().join(format!("offscript-runtime-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = FileStore::in_root(&root).unwrap();
        let old = [
            "runtime-v8-script-7ff-p00000000000000aa-b0000000000000001.wasm",
            "runtime-v8-script-7ff-p00000000000000aa-b0000000000000001.json",
            "runtime-v8-script-7ff-p00000000000000aa-b0000000000000001-00ff-00ee.cwasm",
            "runtime-v8-test262-1ff-p00000000000000aa-b0000000000000001.wasm",
        ];
        let kept = [
            "runtime-v8-test262-1ff-p00000000000000aa-b0000000000000002.wasm",
            "runtime-v8-script-7ff-p00000000000000bb-b0000000000000001.wasm",
            "runtime-v7-script-7ff-0123456789abcdef.wasm",
        ];
        for name in old.iter().chain(&kept) {
            store.write(name, b"x").unwrap();
        }
        let current = "runtime-v8-script-7ff-p00000000000000aa-b0000000000000002.wasm";
        store.write(current, b"y").unwrap();
        store.retire("-p00000000000000aa-", "-p00000000000000aa-b0000000000000002");
        let mut names: Vec<String> = std::fs::read_dir(root.join("runtimes"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        let mut expected: Vec<String> = kept.iter().chain([&current]).map(|n| n.to_string()).collect();
        expected.sort();
        assert_eq!(names, expected);
        // The global bound: STORED_FILES at most, oldest removed first.
        for index in 0..(super::STORED_FILES + 12) {
            store.write(&format!("runtime-v8-script-7ff-p{index:016x}-b0000000000000001.wasm"), b"z").unwrap();
        }
        let count = std::fs::read_dir(root.join("runtimes")).unwrap().count();
        assert_eq!(count, super::STORED_FILES);
        assert!(!root.join("runtimes").join(current).exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
