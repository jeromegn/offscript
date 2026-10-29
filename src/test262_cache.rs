//! Experimental fixed-slot storage for Wasmtime's Cranelift function cache.
//!
//! Test262 launches a fresh CLI process for each variant, so the store is shared
//! across processes within one shard. One sparse file holds the complete fixed
//! capacity. Collisions, corrupt records, interrupted writes, and oversized
//! entries only cause cache misses; they never affect compilation correctness.

use std::borrow::Cow;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(test)]
use std::{fs, path::PathBuf};

use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{FileType, Mode, OFlags, fstat, open, openat};
use wasmtime::{CacheStore, Config};

// A full shard repeatedly compiles a shared runtime alongside many distinct
// test functions. Keep enough direct-mapped slots for the common functions to
// survive between variants. The file is sparse: 2 GiB is a strict logical
// limit, while only written slots consume disk blocks.
const SLOT_COUNT: usize = 65_536;
const SLOT_BYTES: usize = 32 * 1024;
const HEADER_BYTES: usize = 48;
const MAX_ENTRY_BYTES: usize = SLOT_BYTES - HEADER_BYTES;
const FILE_BYTES: u64 = (SLOT_COUNT * SLOT_BYTES) as u64;
const MAGIC: [u8; 4] = *b"FSC1";
const KEY_BYTES: usize = 32;

#[derive(Debug)]
pub(crate) struct DiskCache {
    file: std::sync::Mutex<File>,
    hits: AtomicUsize,
    misses: AtomicUsize,
    inserts: AtomicUsize,
    collisions: AtomicUsize,
    oversize: AtomicUsize,
    corrupt: AtomicUsize,
    bytes_written: AtomicUsize,
}

impl DiskCache {
    fn new(directory: &Path, trusted_parent: &Path) -> Result<Self> {
        let directory_fd = open_private_directory(directory, trusted_parent)?;
        let file = open_fixed_file(&directory_fd)?;
        Ok(Self {
            file: std::sync::Mutex::new(file),
            hits: AtomicUsize::new(0),
            misses: AtomicUsize::new(0),
            inserts: AtomicUsize::new(0),
            collisions: AtomicUsize::new(0),
            oversize: AtomicUsize::new(0),
            corrupt: AtomicUsize::new(0),
            bytes_written: AtomicUsize::new(0),
        })
    }

    fn slot_offset(key: &[u8]) -> Option<u64> {
        if key.len() != KEY_BYTES {
            return None;
        }
        // Cranelift currently supplies SHA-256 keys. Use high entropy from the
        // key directly; full-key comparison below makes slot collisions safe.
        let index = u64::from_le_bytes(key[..8].try_into().ok()?) as usize & (SLOT_COUNT - 1);
        Some((index * SLOT_BYTES) as u64)
    }

    fn with_shared_file<T>(
        &self,
        operation: impl FnOnce(&mut File) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut file = self
            .file
            .lock()
            .map_err(|_| io::Error::other("cache file lock poisoned"))?;
        file.lock_shared()?;
        let result = operation(&mut file);
        let unlock = file.unlock();
        match (result, unlock) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(error),
        }
    }

    fn with_exclusive_file<T>(
        &self,
        operation: impl FnOnce(&mut File) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut file = self
            .file
            .lock()
            .map_err(|_| io::Error::other("cache file lock poisoned"))?;
        file.lock()?;
        let result = operation(&mut file);
        let unlock = file.unlock();
        match (result, unlock) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(error),
        }
    }

    fn miss(&self) -> Option<Cow<'_, [u8]>> {
        self.misses.fetch_add(1, Ordering::Relaxed);
        None
    }

    pub(crate) fn hits(&self) -> usize {
        self.hits.load(Ordering::Relaxed)
    }
    pub(crate) fn misses(&self) -> usize {
        self.misses.load(Ordering::Relaxed)
    }
    pub(crate) fn inserts(&self) -> usize {
        self.inserts.load(Ordering::Relaxed)
    }
    pub(crate) fn collisions(&self) -> usize {
        self.collisions.load(Ordering::Relaxed)
    }
    pub(crate) fn oversize(&self) -> usize {
        self.oversize.load(Ordering::Relaxed)
    }
    pub(crate) fn corrupt(&self) -> usize {
        self.corrupt.load(Ordering::Relaxed)
    }
    pub(crate) fn bytes_written(&self) -> usize {
        self.bytes_written.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    fn file_len(&self) -> u64 {
        self.file.lock().unwrap().metadata().unwrap().len()
    }

    #[cfg(test)]
    fn corrupt_slot(&self, key: &[u8]) {
        let offset = Self::slot_offset(key).unwrap() + HEADER_BYTES as u64;
        self.with_exclusive_file(|file| {
            file.seek(SeekFrom::Start(offset))?;
            file.write_all(&[0xff])
        })
        .unwrap();
    }

    #[cfg(test)]
    fn corrupt_length(&self, key: &[u8]) {
        let offset = Self::slot_offset(key).unwrap() + 4;
        self.with_exclusive_file(|file| {
            file.seek(SeekFrom::Start(offset))?;
            file.write_all(&u32::MAX.to_le_bytes())
        })
        .unwrap();
    }
}

impl CacheStore for DiskCache {
    fn get(&self, key: &[u8]) -> Option<Cow<'_, [u8]>> {
        let Some(offset) = Self::slot_offset(key) else {
            return self.miss();
        };
        let mut header = [0u8; HEADER_BYTES];
        let mut value = Vec::new();
        let read_result = self.with_shared_file(|file| {
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(&mut header)?;
            if header[..4] != MAGIC {
                return Ok(false);
            }
            let length = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
            if length > MAX_ENTRY_BYTES || &header[8..40] != key {
                return Ok(false);
            }
            value
                .try_reserve_exact(length)
                .map_err(|_| io::Error::other("cache entry allocation failed"))?;
            value.resize(length, 0);
            file.seek(SeekFrom::Start(offset + HEADER_BYTES as u64))?;
            file.read_exact(&mut value)?;
            Ok(true)
        });
        let Ok(record_read) = read_result else {
            self.corrupt.fetch_add(1, Ordering::Relaxed);
            return self.miss();
        };
        if !record_read {
            if header[..4] != MAGIC && header.iter().any(|byte| *byte != 0) {
                self.corrupt.fetch_add(1, Ordering::Relaxed);
            } else if header[..4] == MAGIC && &header[8..40] != key {
                self.collisions.fetch_add(1, Ordering::Relaxed);
            } else if header[..4] == MAGIC
                && u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize > MAX_ENTRY_BYTES
            {
                self.corrupt.fetch_add(1, Ordering::Relaxed);
            }
            return self.miss();
        }
        if header[..4] != MAGIC {
            return self.miss();
        }
        let length = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let expected = u64::from_le_bytes(header[40..48].try_into().unwrap());
        if checksum(key, length as u32, &value) != expected {
            self.corrupt.fetch_add(1, Ordering::Relaxed);
            return self.miss();
        }
        self.hits.fetch_add(1, Ordering::Relaxed);
        Some(Cow::Owned(value))
    }

    fn insert(&self, key: &[u8], value: Vec<u8>) -> bool {
        let Some(offset) = Self::slot_offset(key) else {
            return false;
        };
        if value.len() > MAX_ENTRY_BYTES {
            self.oversize.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let mut metadata = [0u8; HEADER_BYTES - 4];
        metadata[..4].copy_from_slice(&(value.len() as u32).to_le_bytes());
        metadata[4..36].copy_from_slice(key);
        metadata[36..44].copy_from_slice(&checksum(key, value.len() as u32, &value).to_le_bytes());

        // One exclusive advisory lock covers invalidation through commit;
        // readers hold shared locks over header and payload reads. The local
        // Mutex also serializes callers sharing this File handle in one process.
        let result = self.with_exclusive_file(|file| {
            file.seek(SeekFrom::Start(offset))?;
            file.write_all(&[0; 4])?;
            file.seek(SeekFrom::Start(offset + HEADER_BYTES as u64))?;
            file.write_all(&value)?;
            file.seek(SeekFrom::Start(offset + 4))?;
            file.write_all(&metadata)?;
            file.seek(SeekFrom::Start(offset))?;
            file.write_all(&MAGIC)
        });
        if result.is_err() {
            return false;
        }
        self.inserts.fetch_add(1, Ordering::Relaxed);
        self.bytes_written.fetch_add(value.len(), Ordering::Relaxed);
        true
    }
}

fn checksum(key: &[u8], length: u32, value: &[u8]) -> u64 {
    // FNV-1a is used only as a cheap torn-write/corruption check. The cache
    // directory is private and Wasmtime still validates serialized stencils.
    let mut hash = 0xcbf29ce484222325u64;
    for byte in key
        .iter()
        .copied()
        .chain(length.to_le_bytes())
        .chain(value.iter().copied())
    {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn open_private_directory(path: &Path, trusted_parent: &Path) -> Result<OwnedFd> {
    let parent = trusted_parent
        .canonicalize()
        .with_context(|| format!("resolve Test262 cache parent {}", trusted_parent.display()))?;
    ensure!(
        parent.file_name().is_some_and(|name| name
            .to_string_lossy()
            .starts_with("ferroscript-test262-cache-root-")),
        "Test262 cache parent was not created by the runner"
    );
    ensure!(
        path.is_absolute(),
        "Test262 cache directory must be an absolute path"
    );
    let path_parent = path
        .parent()
        .context("cache directory has no parent")?
        .canonicalize()
        .context("resolve Test262 cache directory parent")?;
    ensure!(
        path_parent == parent,
        "Test262 cache must be a direct child of its trusted temp parent"
    );
    let name = path.file_name().context("cache directory has no name")?;
    ensure!(
        name.to_string_lossy()
            .starts_with("ferroscript-test262-cache-"),
        "Test262 cache directory was not created by the runner"
    );

    let parent_fd = open(
        &parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .context("open trusted Test262 temp parent")?;
    let parent_stat = fstat(&parent_fd).context("stat trusted Test262 temp parent")?;
    ensure!(
        FileType::from_raw_mode(parent_stat.st_mode) == FileType::Directory,
        "trusted Test262 temp parent is not a directory"
    );
    ensure!(
        parent_stat.st_uid == rustix::process::geteuid().as_raw(),
        "trusted Test262 temp parent has a different owner"
    );
    ensure!(
        parent_stat.st_mode & 0o022 == 0,
        "trusted Test262 temp parent is group/world writable"
    );

    let directory_fd = openat(
        &parent_fd,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .context("open private Test262 cache directory without following symlinks")?;
    let stat = fstat(&directory_fd).context("stat private Test262 cache directory")?;
    ensure!(
        FileType::from_raw_mode(stat.st_mode) == FileType::Directory,
        "Test262 cache path is not a directory"
    );
    ensure!(
        stat.st_uid == rustix::process::geteuid().as_raw(),
        "Test262 cache directory has a different owner"
    );
    ensure!(
        stat.st_mode & 0o777 == 0o700,
        "Test262 cache directory must have mode 0700"
    );
    Ok(directory_fd)
}

fn open_fixed_file(directory_fd: &OwnedFd) -> Result<File> {
    // openat pins the lookup to the already-verified directory descriptor;
    // NOFOLLOW and the post-open inode checks reject symlinks and hard links.
    let fd = openat(
        directory_fd,
        "functions-v2.slots",
        OFlags::RDWR | OFlags::CREATE | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::RUSR | Mode::WUSR,
    )
    .context("open private Test262 cache slots without following symlinks")?;
    let file = File::from(fd);
    let stat = fstat(&file).context("stat Test262 cache slots")?;
    ensure!(
        FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile,
        "Test262 cache slots are not a regular file"
    );
    ensure!(
        stat.st_uid == rustix::process::geteuid().as_raw(),
        "Test262 cache slots have a different owner"
    );
    ensure!(
        stat.st_nlink == 1,
        "Test262 cache slots must not have hard links"
    );
    ensure!(
        stat.st_mode & 0o777 == 0o600,
        "Test262 cache slots must have mode 0600"
    );

    // Concurrent shard processes may race to initialize the same file. The
    // exclusive advisory lock protects sizing and all slot operations.
    file.lock()
        .context("lock Test262 cache slots during initialization")?;
    let size = file.metadata()?.len();
    if size == 0 {
        file.set_len(FILE_BYTES)
            .context("size Test262 cache slots")?;
    } else if size != FILE_BYTES {
        let _ = file.unlock();
        bail!("invalid Test262 cache file length: {size}");
    }
    file.unlock()
        .context("unlock Test262 cache slots after initialization")?;
    Ok(file)
}

pub(crate) fn configure(config: &mut Config) -> Option<Arc<DiskCache>> {
    if std::env::var_os("FERROSCRIPT_TEST262_CACHE_FAILURE").is_some() {
        eprintln!("test262-cache disabled: runner could not create private cache directory");
        return None;
    }
    let Some(value) = std::env::var_os("FERROSCRIPT_TEST262_CACHE_DIR") else {
        return None;
    };
    if value.is_empty() {
        return None;
    }
    let Some(parent) = std::env::var_os("FERROSCRIPT_TEST262_CACHE_PARENT") else {
        eprintln!("test262-cache disabled: cache directory has no trusted temp parent");
        return None;
    };
    configure_at(config, Path::new(&value), Path::new(&parent))
}

fn configure_at(config: &mut Config, directory: &Path, parent: &Path) -> Option<Arc<DiskCache>> {
    let cache = match DiskCache::new(directory, parent) {
        Ok(cache) => Arc::new(cache),
        Err(error) => {
            eprintln!("test262-cache disabled: {error:#}");
            return None;
        }
    };
    if let Err(error) = config.enable_incremental_compilation(cache.clone()) {
        eprintln!("test262-cache disabled: could not enable Wasmtime cache: {error:#}");
        return None;
    }
    Some(cache)
}

/// Whole files kept beside the function cache in the same verified private
/// directory: the separately compiled runtime's Wasm, manifest and native code
/// (docs/runtime-split.md). Every failure is a miss; writes are atomic.
pub(crate) struct FileStore {
    directory: OwnedFd,
}

/// At most this many stored files remain after a write, oldest removed first.
const STORED_FILES: usize = 48;
const STORED_PREFIX: &str = "runtime-";

impl FileStore {
    pub(crate) fn open() -> Option<Self> {
        let directory = std::env::var_os("FERROSCRIPT_TEST262_CACHE_DIR")?;
        let parent = std::env::var_os("FERROSCRIPT_TEST262_CACHE_PARENT")?;
        if std::env::var_os("FERROSCRIPT_TEST262_CACHE_FAILURE").is_some() || directory.is_empty() {
            return None;
        }
        let directory = open_private_directory(Path::new(&directory), Path::new(&parent)).ok()?;
        Some(Self { directory })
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
        let written = File::from(fd).write_all(bytes);
        let renamed = written
            .map_err(anyhow::Error::from)
            .and_then(|()| {
                rustix::fs::renameat(&self.directory, &temporary, &self.directory, name)
                    .map_err(anyhow::Error::from)
            });
        if renamed.is_err() {
            let _ = rustix::fs::unlinkat(&self.directory, &temporary, rustix::fs::AtFlags::empty());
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
            if let Ok(stat) = rustix::fs::statat(
                &self.directory,
                name.as_str(),
                rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
            ) {
                files.push(((stat.st_mtime, stat.st_mtime_nsec), name));
            }
        }
        if files.len() <= STORED_FILES {
            return;
        }
        files.sort();
        for (_, name) in &files[..files.len() - STORED_FILES] {
            let _ = rustix::fs::unlinkat(&self.directory, name.as_str(), rustix::fs::AtFlags::empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::thread;
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory {
        root: PathBuf,
        path: PathBuf,
    }
    impl TestDirectory {
        fn new() -> Self {
            let nonce = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "ferroscript-test262-cache-root-test-{}-{timestamp}-{nonce}",
                std::process::id()
            ));
            fs::create_dir(&root).unwrap();
            let path = root.join(format!("ferroscript-test262-cache-{nonce}"));
            fs::create_dir(&path).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            }
            Self { root, path }
        }
    }
    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn key(value: u8) -> [u8; KEY_BYTES] {
        let mut key = [0u8; KEY_BYTES];
        key[..8].copy_from_slice(&7u64.to_le_bytes()); // force the same slot
        key[31] = value;
        key
    }

    #[test]
    fn fixed_slot_round_trip_collision_and_oversize_are_bounded() {
        let dir = TestDirectory::new();
        let cache = DiskCache::new(&dir.path, &dir.root).unwrap();
        assert_eq!(cache.file_len(), FILE_BYTES);
        let a = key(1);
        let b = key(2);
        assert!(cache.get(&a).is_none());
        assert!(cache.insert(&a, vec![11; 400]));
        assert_eq!(cache.get(&a).unwrap().as_ref(), vec![11; 400]);
        assert!(cache.get(&b).is_none());
        assert_eq!(cache.collisions(), 1);
        assert!(!cache.insert(&a, vec![0; MAX_ENTRY_BYTES + 1]));
        assert_eq!(cache.oversize(), 1);
        assert_eq!(cache.file_len(), FILE_BYTES);
        assert_eq!(cache.hits(), 1);
    }

    #[test]
    fn corrupt_entry_is_a_miss_and_is_replaced() {
        let dir = TestDirectory::new();
        let cache = DiskCache::new(&dir.path, &dir.root).unwrap();
        let k = key(3);
        assert!(cache.insert(&k, b"first".to_vec()));
        cache.corrupt_slot(&k);
        assert!(cache.get(&k).is_none());
        assert_eq!(cache.corrupt(), 1);
        assert!(cache.insert(&k, b"replacement".to_vec()));
        assert_eq!(cache.get(&k).unwrap().as_ref(), b"replacement");
        cache.corrupt_length(&k);
        assert!(cache.get(&k).is_none());
        assert_eq!(cache.corrupt(), 2);
    }

    #[test]
    fn concurrent_same_slot_writes_never_return_another_keys_value() {
        let dir = TestDirectory::new();
        let cache = Arc::new(DiskCache::new(&dir.path, &dir.root).unwrap());
        let workers = (0..8)
            .map(|worker| {
                let cache = cache.clone();
                thread::spawn(move || {
                    let k = key(worker);
                    let expected = vec![worker; 512];
                    for _ in 0..400 {
                        if let Some(value) = cache.get(&k) {
                            assert_eq!(value.as_ref(), expected.as_slice());
                        }
                        assert!(cache.insert(&k, expected.clone()));
                    }
                })
            })
            .collect::<Vec<_>>();
        for worker in workers {
            worker.join().unwrap();
        }
        assert_eq!(cache.file_len(), FILE_BYTES);
    }

    #[test]
    fn child_process_writer() {
        let Ok(directory) = std::env::var("FERRO_TEST_CACHE_CHILD_DIR") else {
            return;
        };
        let worker: u8 = std::env::var("FERRO_TEST_CACHE_CHILD_KEY")
            .unwrap()
            .parse()
            .unwrap();
        let parent = PathBuf::from(std::env::var("FERRO_TEST_CACHE_CHILD_PARENT").unwrap());
        let cache = DiskCache::new(Path::new(&directory), &parent).unwrap();
        let k = key(worker);
        let expected = vec![worker; 1024];
        for _ in 0..500 {
            if let Some(value) = cache.get(&k) {
                assert_eq!(value.as_ref(), expected.as_slice());
            }
            assert!(cache.insert(&k, expected.clone()));
        }
    }

    #[test]
    fn cross_process_collisions_and_partial_record_reads_are_safe() {
        let dir = TestDirectory::new();
        let cache = DiskCache::new(&dir.path, &dir.root).unwrap();
        let workers = (1..=4)
            .map(|worker| {
                Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "test262_cache::tests::child_process_writer",
                        "--test-threads=1",
                    ])
                    .env("FERRO_TEST_CACHE_CHILD_DIR", &dir.path)
                    .env("FERRO_TEST_CACHE_CHILD_PARENT", &dir.root)
                    .env("FERRO_TEST_CACHE_CHILD_KEY", worker.to_string())
                    .stdout(Stdio::null())
                    .stderr(Stdio::inherit())
                    .spawn()
                    .unwrap()
            })
            .collect::<Vec<_>>();
        let k = key(9);
        for _ in 0..500 {
            if let Some(value) = cache.get(&k) {
                assert_eq!(value.as_ref(), vec![9; 1024]);
            }
            assert!(cache.insert(&k, vec![9; 1024]));
        }
        for mut worker in workers {
            assert!(worker.wait().unwrap().success());
        }
        if let Some(value) = cache.get(&k) {
            assert_eq!(value.as_ref(), vec![9; 1024]);
        }
        assert_eq!(cache.file_len(), FILE_BYTES);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_directory_and_hard_linked_slot_file_are_rejected() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = TestDirectory::new();
        let other = TestDirectory::new();
        let link = dir.root.join("ferroscript-test262-cache-link");
        symlink(&other.path, &link).unwrap();
        assert!(DiskCache::new(&link, &dir.root).is_err());

        let linked_file = dir.path.join("functions-v2.slots");
        let external_file = dir.root.join("external-slots");
        fs::write(&external_file, b"private").unwrap();
        fs::set_permissions(&external_file, fs::Permissions::from_mode(0o600)).unwrap();
        fs::hard_link(&external_file, &linked_file).unwrap();
        assert!(DiskCache::new(&dir.path, &dir.root).is_err());
    }

    #[test]
    fn rejected_cache_directory_fails_open_to_uncached_compilation() {
        use std::os::unix::fs::symlink;

        let dir = TestDirectory::new();
        let other = TestDirectory::new();
        let link = dir.root.join("ferroscript-test262-cache-rejected");
        symlink(&other.path, &link).unwrap();
        let mut config = Config::new();
        assert!(configure_at(&mut config, &link, &dir.root).is_none());
    }
}
