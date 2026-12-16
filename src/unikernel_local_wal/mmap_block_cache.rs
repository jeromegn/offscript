// Adapted from jeromegn/blobtree at 15d48b8, crates/greff-core/src/mmap_block_cache.rs.
// Offscript uses the Greff WAL re-export of SlateDB. Cache fills and cold
// page faults run on the shared blocking pool. See the tests at the end.
//
// MIT License
//
// Copyright (c) 2026 Jerome Gravel-Niquet
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

//! File-backed mmap `DbCache` for SlateDB's SST data block tier.
//!
//! Stores serialized SlateDB SST data blocks in fixed-capacity append-only
//! segment files (`seg-<id:016x>.btbc`) mapped read-only via `memmap2::Mmap`.
//! Cached block bytes therefore reside in the OS page cache rather than
//! process anonymous RSS, so the kernel can cleanly reclaim cold pages under
//! container memory pressure (`MemoryHigh`/`MemoryMax`) without OOMs.
//!
//! # Concurrency & Memory Safety
//!
//! - **Exclusive OS lock**: [`MmapBlockCache::open`] acquires a non-blocking
//!   (or bounded-wait) exclusive `flock` on `<dir>/.mmap-cache.lock` before
//!   reading or modifying any cache file, and releases it strictly last in
//!   [`MmapBlockCache::close_async`] (or [`Drop`]) after syncing, writing
//!   `index.bin`, and dropping all segment mappings and file handles.
//! - **Append-only `pwrite` + immutable `Mmap`**: each active segment is sized
//!   once (`set_len(segment_bytes)`) before mapping and never shrunk while
//!   mapped. Writers serialize under a single `writer` mutex, write new
//!   records only past `written_len` via positional `write_all_at`, and
//!   publish the new tail with `Ordering::Release`. Readers load `written_len`
//!   with `Ordering::Acquire` and only read immutable bytes strictly below it,
//!   never forming `&mut [u8]` aliases to the mapping.
//! - **Safe eviction**: each segment mapping is reference-counted via
//!   `Arc<SegmentMap>`. Readers clone the `Arc` briefly under a shared lock,
//!   release all locks, verify CRC32C and full `CachedKey` equality, and
//!   deserialize an owned `CachedEntry` before dropping the `Arc`. Even if a
//!   concurrent writer rotates and unlinks that segment file on POSIX, the
//!   mapping remains valid until the last reader finishes.
//! - **Warm blue/green handoff**: graceful close (`flush_on_close = true`)
//!   syncs the active segment and atomically writes a compact binary CRC32C
//!   snapshot (`index.bin`, magic `BTBI`). The next opener consumes and
//!   unlinks `index.bin` (single-use) to restore the index in O(index size)
//!   without scanning every segment page, falling back automatically to a
//!   CRC-verified sequential segment scan after crashes or corruption.

use std::{
    collections::{BTreeMap, HashSet},
    fmt,
    fs::{self, File, OpenOptions},
    hash::{BuildHasher, Hash, Hasher},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use greff_wal::slatedb as slatedb_fork;
use rustc_hash::{FxBuildHasher, FxHashMap};
use slatedb_fork::db_cache::{
    CacheFetch, CacheLoader, CacheLookup, CachedEntry, CachedKey, DbCache,
};
use tokio::sync::Notify;

/// Prefix for segment files inside the cache directory.
const SEGMENT_FILE_PREFIX: &str = "seg-";
/// Extension for segment files inside the cache directory.
const SEGMENT_FILE_EXT: &str = ".btbc";
/// Compact binary index snapshot written on graceful close (`flush_on_close = true`).
const INDEX_FILENAME: &str = "index.bin";
/// Temporary file name used for atomic rename into [`INDEX_FILENAME`].
const INDEX_TMP_FILENAME: &str = "index.bin.tmp";
/// Exclusive advisory lockfile held inside the cache directory itself.
/// Never unlinked, and distinct from `BlockCacheDirLock`'s sibling
/// `<root_dir>/block-cache.lock`.
const LOCK_FILENAME: &str = ".mmap-cache.lock";

/// 4-byte binary magic prefix for `.btbc` segment headers.
const SEGMENT_MAGIC: [u8; 4] = *b"BTBC";
/// Binary format version for `.btbc` segments.
pub(crate) const SEGMENT_VERSION: u16 = 1;
/// Fixed segment header length:
/// `magic(4) | version(2) | flags(2) | segment_id(8) | header_crc32c(4) | reserved(4)`.
const SEGMENT_HEADER_LEN: usize = 24;

/// 4-byte binary magic prefix for each record inside a segment.
const RECORD_MAGIC: [u8; 4] = *b"BTR1";
/// Fixed record header length:
/// `magic(4) | key_len(4) | payload_len(4) | crc32c(4)`.
const RECORD_HEADER_LEN: usize = 16;

/// 4-byte binary magic prefix for `index.bin`.
const INDEX_MAGIC: [u8; 4] = *b"BTBI";
/// Binary format version for `index.bin`.
pub(crate) const INDEX_VERSION: u16 = 1;
/// Fixed index snapshot header length:
/// `magic(4) | version(2) | flags(2) | next_segment_id(8) | segment_count(4) | entry_count(8)`.
const INDEX_HEADER_LEN: usize = 28;
/// Encoded size of one segment descriptor in `index.bin`:
/// `segment_id(8) | written_len(8) | file_len(8)`.
const INDEX_SEG_ENTRY_LEN: usize = 24;
/// Minimum encoded size of one index entry in `index.bin`:
/// `key_len(2) | segment_id(8) | offset(4) | record_len(4)`.
const INDEX_MIN_ENTRY_LEN: usize = 18;
/// Trailing CRC32C length of `index.bin`.
const INDEX_TRAILER_LEN: usize = 4;

/// Page alignment for preallocated segment sizes.
const PAGE_ALIGN: usize = 4096;
/// Minimum segment size for tiny test budgets (< 2 MiB).
const MIN_TEST_SEGMENT_BYTES: usize = 64 * 1024;
/// Minimum segment size for standard budgets (>= 2 MiB).
const MIN_SEGMENT_BYTES: usize = 1024 * 1024;
/// Maximum segment size (caps open segment size while keeping FD count low).
const MAX_SEGMENT_BYTES: usize = 32 * 1024 * 1024;

/// Upper bound on serialized `CachedKey` bytes.
const MAX_KEY_BYTES: usize = 4096;
/// Upper bound on `index.bin` size accepted during recovery.
const MAX_INDEX_FILE_BYTES: usize = 256 * 1024 * 1024;
/// Upper bound on segment files recovered from one directory.
const MAX_RECOVERED_SEGMENTS: usize = 65_536;
/// Number of independent index shards (power of two).
const NUM_SHARDS: usize = 16;

/// Approximate heap bytes per allocated hash-table bucket in a shard
/// (`CachedKey` + `Slot` + 1 hashbrown control byte).
const INDEX_BUCKET_BYTES: u64 =
    (std::mem::size_of::<CachedKey>() + std::mem::size_of::<Slot>() + 1) as u64;

#[inline]
fn crc32c(bytes: &[u8]) -> u32 {
    crc_fast::checksum(crc_fast::CrcAlgorithm::Crc32Iscsi, bytes) as u32
}

#[inline]
fn u16_le(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

#[inline]
fn u32_le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

#[inline]
fn u64_le(bytes: &[u8]) -> u64 {
    u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ])
}

#[inline]
fn lock_unpoison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[inline]
fn lock_read_unpoison<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

#[inline]
fn lock_write_unpoison<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

fn sub_saturating(counter: &AtomicU64, amount: u64) {
    let mut cur = counter.load(Ordering::Relaxed);
    while let Err(next) = counter.compare_exchange_weak(
        cur,
        cur.saturating_sub(amount),
        Ordering::Relaxed,
        Ordering::Relaxed,
    ) {
        cur = next;
    }
}

fn choose_segment_bytes(capacity_bytes: u64) -> usize {
    let cap = usize::try_from(capacity_bytes).unwrap_or(usize::MAX);
    if cap >= MIN_SEGMENT_BYTES * 2 {
        let raw = (cap / 16).clamp(MIN_SEGMENT_BYTES, MAX_SEGMENT_BYTES);
        (raw & !(PAGE_ALIGN - 1)).max(MIN_SEGMENT_BYTES)
    } else {
        let raw = (cap / 4).max(MIN_TEST_SEGMENT_BYTES);
        let aligned = (raw & !(PAGE_ALIGN - 1)).max(MIN_TEST_SEGMENT_BYTES);
        aligned.min(cap.max(MIN_TEST_SEGMENT_BYTES))
    }
}

fn segment_filename(id: u64) -> String {
    format!("{SEGMENT_FILE_PREFIX}{id:016x}{SEGMENT_FILE_EXT}")
}

fn parse_segment_filename(name: &str) -> Option<u64> {
    let hex = name
        .strip_prefix(SEGMENT_FILE_PREFIX)?
        .strip_suffix(SEGMENT_FILE_EXT)?;
    if hex.len() != 16 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    u64::from_str_radix(hex, 16).ok()
}

fn shard_index(key: &CachedKey) -> usize {
    let mut hasher = FxBuildHasher::default().build_hasher();
    key.hash(&mut hasher);
    let h = hasher.finish();
    ((h ^ (h >> 32)) as usize) & (NUM_SHARDS - 1)
}

fn write_all_at(file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.write_all_at(buf, offset)
    }
    #[cfg(not(unix))]
    {
        use std::io::{Seek, SeekFrom};
        let mut f = file;
        f.seek(SeekFrom::Start(offset))?;
        f.write_all(buf)
    }
}

fn create_segment_file(path: &Path, segment_bytes: usize) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(path)?;
    if let Err(err) = file.set_len(segment_bytes as u64) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(err);
    }
    Ok(file)
}

fn encode_segment_header(segment_id: u64) -> [u8; SEGMENT_HEADER_LEN] {
    let mut hdr = [0u8; SEGMENT_HEADER_LEN];
    hdr[0..4].copy_from_slice(&SEGMENT_MAGIC);
    hdr[4..6].copy_from_slice(&SEGMENT_VERSION.to_le_bytes());
    hdr[6..8].copy_from_slice(&0u16.to_le_bytes());
    hdr[8..16].copy_from_slice(&segment_id.to_le_bytes());
    let crc = crc32c(&hdr[0..16]);
    hdr[16..20].copy_from_slice(&crc.to_le_bytes());
    hdr[20..24].copy_from_slice(&0u32.to_le_bytes());
    hdr
}

fn validate_segment_header(bytes: &[u8], expected_id: u64) -> bool {
    if bytes.len() < SEGMENT_HEADER_LEN {
        return false;
    }
    if bytes[0..4] != SEGMENT_MAGIC {
        return false;
    }
    if u16_le(&bytes[4..6]) != SEGMENT_VERSION {
        return false;
    }
    if u16_le(&bytes[6..8]) != 0 {
        return false;
    }
    if u64_le(&bytes[8..16]) != expected_id {
        return false;
    }
    let stored_crc = u32_le(&bytes[16..20]);
    crc32c(&bytes[0..16]) == stored_crc
}

/// Error returned when opening [`MmapBlockCache`].
#[derive(Debug)]
pub(crate) enum MmapBlockCacheError {
    /// Another process or cache handle already holds the exclusive OS file
    /// lock on `<dir>/.mmap-cache.lock`.
    AlreadyLocked {
        dir: PathBuf,
        lock_path: PathBuf,
        holder: String,
    },
    /// Underlying filesystem or mmap I/O failure.
    Io(io::Error),
}

impl fmt::Display for MmapBlockCacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyLocked {
                dir,
                lock_path,
                holder,
            } => write!(
                f,
                "mmap block cache directory {} is already locked ({}, holder={holder})",
                dir.display(),
                lock_path.display()
            ),
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for MmapBlockCacheError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::AlreadyLocked { .. } => None,
            Self::Io(err) => Some(err),
        }
    }
}

impl From<io::Error> for MmapBlockCacheError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// Acquire an exclusive advisory OS lock on `<dir>/.mmap-cache.lock`.
///
/// Fails closed with [`MmapBlockCacheError::AlreadyLocked`] if another handle
/// holds the lock past `timeout` (with `Duration::ZERO`, fails immediately).
fn acquire_dir_lock(dir: &Path, timeout: Duration) -> Result<Option<File>, MmapBlockCacheError> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use std::io::{Seek, SeekFrom};
        use std::os::unix::fs::OpenOptionsExt;
        use std::os::unix::io::AsRawFd;
        use std::time::{Instant, SystemTime, UNIX_EPOCH};

        let lock_path = dir.join(LOCK_FILENAME);
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&lock_path)?;

        let deadline = Instant::now().checked_add(timeout);
        let mut backoff = Duration::from_millis(10);
        loop {
            // SAFETY: `file.as_raw_fd()` is a valid open file descriptor for
            // the duration of this syscall.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
                let ts_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis());
                let meta = format!("pid={} ts_ms={ts_ms}\n", std::process::id());
                let _ = file.seek(SeekFrom::Start(0));
                let _ = file.set_len(0);
                let _ = file.write_all(meta.as_bytes());
                let _ = file.flush();
                return Ok(Some(file));
            }
            let err = io::Error::last_os_error();
            match err.raw_os_error() {
                Some(code) if code == libc::EINTR => continue,
                Some(code) if code == libc::EWOULDBLOCK || code == libc::EAGAIN => {
                    let sleep_for = match deadline {
                        Some(deadline) => {
                            let now = Instant::now();
                            if now >= deadline {
                                let holder = fs::read_to_string(&lock_path)
                                    .ok()
                                    .map(|raw| raw.trim().to_owned())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| "<unknown>".to_owned());
                                return Err(MmapBlockCacheError::AlreadyLocked {
                                    dir: dir.to_path_buf(),
                                    lock_path,
                                    holder,
                                });
                            }
                            backoff.min(deadline.saturating_duration_since(now))
                        }
                        None => backoff,
                    };
                    std::thread::sleep(sleep_for);
                    backoff = if backoff < Duration::from_millis(25) {
                        Duration::from_millis(25)
                    } else {
                        Duration::from_millis(50)
                    };
                }
                _ => return Err(MmapBlockCacheError::Io(err)),
            }
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (dir, timeout);
        Ok(None)
    }
}

/// Compact 16-byte index locator pointing to one record inside a segment file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
    segment_id: u64,
    offset: u32,
    record_len: u32,
}

/// Immutable memory-mapped view of one `.btbc` segment file.
///
/// The underlying file is sized once before mapping and never shrunk while
/// mapped. Writers only append past `written_len` and publish the new tail
/// with `Ordering::Release`; readers load `written_len` with `Ordering::Acquire`
/// and only slice bytes strictly below it.
struct SegmentMap {
    id: u64,
    map_len: usize,
    mmap: Option<memmap2::Mmap>,
    written_len: AtomicUsize,
    path: PathBuf,
    #[cfg(not(unix))]
    unlink_on_drop: AtomicBool,
}

impl SegmentMap {
    fn new(id: u64, mmap: memmap2::Mmap, written_len: usize, path: PathBuf) -> Self {
        let map_len = mmap.len();
        Self {
            id,
            map_len,
            mmap: Some(mmap),
            written_len: AtomicUsize::new(written_len),
            path,
            #[cfg(not(unix))]
            unlink_on_drop: AtomicBool::new(false),
        }
    }

    #[inline]
    fn bytes(&self) -> &[u8] {
        self.mmap.as_deref().expect("segment mmap alive until drop")
    }

    #[inline]
    fn map_len(&self) -> usize {
        self.map_len
    }

    #[cfg(unix)]
    fn advise_random(&self) {
        if let Some(mmap) = &self.mmap {
            let _ = mmap.advise(memmap2::Advice::Random);
        }
    }

    fn resident(&self, slot: Slot) -> bool {
        // Linux x86-64 maps these files in 4 KiB pages. Oversized records
        // use the blocking path too. Keep the hot path allocation-free.
        let start = slot.offset as usize & !(PAGE_ALIGN - 1);
        let end = slot.offset as usize + slot.record_len as usize;
        let mut pages = [0u8; 64];
        let count = (end - start).div_ceil(PAGE_ALIGN);
        if count == 0 || count > pages.len() || end > self.map_len {
            return false;
        }
        // SAFETY: The page-aligned range lies inside this live mapping.
        // mincore writes exactly one byte per covered page into pages.
        let result = unsafe {
            libc::mincore(
                self.bytes().as_ptr().add(start).cast_mut().cast(),
                end - start,
                pages.as_mut_ptr(),
            )
        };
        result == 0 && pages[..count].iter().all(|v| v & 1 != 0)
    }

    fn unlink_file(&self) {
        #[cfg(unix)]
        {
            // On POSIX, unlinking an open/mapped file keeps the inode and its
            // mapped pages valid until the last `Mmap` (`Arc<SegmentMap>`) drops.
            let _ = fs::remove_file(&self.path);
        }
        #[cfg(not(unix))]
        {
            self.unlink_on_drop.store(true, Ordering::Release);
        }
    }
}

impl Drop for SegmentMap {
    fn drop(&mut self) {
        // Always unmap before any potential file removal.
        drop(self.mmap.take());
        #[cfg(not(unix))]
        if self.unlink_on_drop.load(Ordering::Acquire) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

struct SegmentTable {
    /// Live segments in ascending `segment_id` order (oldest first for FIFO eviction).
    ordered: BTreeMap<u64, Arc<SegmentMap>>,
    /// Sum of `seg.map_len()` across all live segments in `ordered`.
    total_allocated_bytes: u64,
}

struct ActiveSegment {
    id: u64,
    file: File,
    map: Arc<SegmentMap>,
    write_pos: usize,
    capacity: usize,
}

struct WriterState {
    active: Option<ActiveSegment>,
    next_segment_id: u64,
}

/// Single-flight coalescing slot for concurrent misses on the same `CachedKey`.
struct InFlightSlot {
    /// `None` while the leader is running, `Some(Some(entry))` on success,
    /// `Some(None)` if the leader failed or was cancelled.
    state: Mutex<Option<Option<CachedEntry>>>,
    notify: Notify,
}

impl InFlightSlot {
    fn new() -> Self {
        Self {
            state: Mutex::new(None),
            notify: Notify::new(),
        }
    }

    fn complete(&self, result: Option<CachedEntry>) {
        *lock_unpoison(&self.state) = Some(result);
        self.notify.notify_waiters();
    }

    async fn wait(&self) -> Option<CachedEntry> {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let guard = lock_unpoison(&self.state);
                if let Some(result) = guard.as_ref() {
                    return result.clone();
                }
            }
            notified.await;
        }
    }
}

struct InFlightGuard<'a> {
    inner: &'a Inner,
    key: &'a CachedKey,
    slot: &'a Arc<InFlightSlot>,
    completed: bool,
}

impl InFlightGuard<'_> {
    fn finish(mut self, result: Option<CachedEntry>) {
        self.completed = true;
        self.inner.remove_inflight(self.key, self.slot);
        self.slot.complete(result);
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if !self.completed {
            self.inner.remove_inflight(self.key, self.slot);
            self.slot.complete(None);
        }
    }
}

/// Decoded contents of `index.bin`.
struct IndexSnapshot {
    next_segment_id: u64,
    segments: BTreeMap<u64, (usize, usize)>,
    entries: Vec<(CachedKey, Slot)>,
}

struct IndexCursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> IndexCursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        if end > self.buf.len() {
            return None;
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Some(slice)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16_le(self.take(2)?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32_le(self.take(4)?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64_le(self.take(8)?))
    }
}

fn read_bounded_index_file(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;

    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_INDEX_FILE_BYTES as u64 {
        return None;
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_INDEX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > MAX_INDEX_FILE_BYTES {
        return None;
    }
    Some(buf)
}

fn decode_index_snapshot(
    raw: &[u8],
    mapped_segments: &BTreeMap<u64, Arc<SegmentMap>>,
) -> Option<IndexSnapshot> {
    if raw.len() < INDEX_HEADER_LEN + INDEX_TRAILER_LEN || raw.len() > MAX_INDEX_FILE_BYTES {
        return None;
    }
    let payload_len = raw.len() - INDEX_TRAILER_LEN;
    let payload = &raw[..payload_len];
    let stored_crc = u32_le(&raw[payload_len..]);
    if crc32c(payload) != stored_crc {
        return None;
    }

    let mut cur = IndexCursor::new(payload);
    if cur.take(4)? != INDEX_MAGIC {
        return None;
    }
    if cur.u16()? != INDEX_VERSION {
        return None;
    }
    if cur.u16()? != 0 {
        return None;
    }
    let next_segment_id = cur.u64()?;
    if next_segment_id == 0 || next_segment_id == u64::MAX {
        return None;
    }
    let segment_count = cur.u32()? as usize;
    let entry_count = usize::try_from(cur.u64()?).ok()?;

    if segment_count > MAX_RECOVERED_SEGMENTS || segment_count != mapped_segments.len() {
        return None;
    }
    let seg_table_bytes = segment_count.checked_mul(INDEX_SEG_ENTRY_LEN)?;
    if cur.remaining() < seg_table_bytes {
        return None;
    }

    let mut segments = BTreeMap::new();
    for _ in 0..segment_count {
        let seg_id = cur.u64()?;
        if seg_id == 0 || seg_id >= next_segment_id {
            return None;
        }
        let written_len = usize::try_from(cur.u64()?).ok()?;
        let file_len = usize::try_from(cur.u64()?).ok()?;
        let mapped = mapped_segments.get(&seg_id)?;
        if mapped.map_len() != file_len
            || written_len < SEGMENT_HEADER_LEN
            || written_len > file_len
        {
            return None;
        }
        if segments.insert(seg_id, (written_len, file_len)).is_some() {
            return None;
        }
    }

    // Bound pre-allocation strictly by remaining payload size.
    if entry_count > cur.remaining() / INDEX_MIN_ENTRY_LEN {
        return None;
    }
    let mut entries = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        let key_len = cur.u16()? as usize;
        if key_len == 0 || key_len > MAX_KEY_BYTES {
            return None;
        }
        let key_bytes = cur.take(key_len)?;
        let segment_id = cur.u64()?;
        let offset = cur.u32()?;
        let record_len = cur.u32()?;
        let &(written_len, _) = segments.get(&segment_id)?;
        let start = offset as usize;
        let len = record_len as usize;
        let end = start.checked_add(len)?;
        if start < SEGMENT_HEADER_LEN || len < RECORD_HEADER_LEN + 2 || end > written_len {
            return None;
        }
        let key: CachedKey = bincode::deserialize(key_bytes).ok()?;
        entries.push((
            key,
            Slot {
                segment_id,
                offset,
                record_len,
            },
        ));
    }

    if cur.remaining() != 0 {
        return None;
    }
    Some(IndexSnapshot {
        next_segment_id,
        segments,
        entries,
    })
}

fn encode_record(key: &CachedKey, entry: &CachedEntry) -> Option<Vec<u8>> {
    // Serialize directly into one contiguous record buffer (1 allocation,
    // zero intermediate payload copies, single SIMD CRC32C pass over body).
    let est_cap = RECORD_HEADER_LEN
        .saturating_add(48)
        .saturating_add(entry.size())
        .saturating_add(32);
    let mut buf = Vec::with_capacity(est_cap);
    buf.resize(RECORD_HEADER_LEN, 0);
    bincode::serialize_into(&mut buf, key).ok()?;
    let key_end = buf.len();
    let key_len_usize = key_end - RECORD_HEADER_LEN;
    if key_len_usize == 0 || key_len_usize > MAX_KEY_BYTES {
        return None;
    }
    bincode::serialize_into(&mut buf, entry).ok()?;
    let payload_len_usize = buf.len() - key_end;
    if payload_len_usize == 0 {
        return None;
    }
    let key_len = u32::try_from(key_len_usize).ok()?;
    let payload_len = u32::try_from(payload_len_usize).ok()?;
    let crc = crc32c(&buf[RECORD_HEADER_LEN..]);
    buf[0..4].copy_from_slice(&RECORD_MAGIC);
    buf[4..8].copy_from_slice(&key_len.to_le_bytes());
    buf[8..12].copy_from_slice(&payload_len.to_le_bytes());
    buf[12..16].copy_from_slice(&crc.to_le_bytes());
    Some(buf)
}

fn decode_record(key: &CachedKey, seg: &SegmentMap, slot: Slot) -> Option<(CachedEntry, usize)> {
    let published = seg.written_len.load(Ordering::Acquire);
    let start = slot.offset as usize;
    let len = slot.record_len as usize;
    let end = start.checked_add(len)?;
    if start < SEGMENT_HEADER_LEN
        || len < RECORD_HEADER_LEN + 2
        || end > published
        || end > seg.map_len()
    {
        return None;
    }
    let record = &seg.bytes()[start..end];
    if record[0..4] != RECORD_MAGIC {
        return None;
    }
    let key_len = u32_le(&record[4..8]) as usize;
    let payload_len = u32_le(&record[8..12]) as usize;
    let stored_crc = u32_le(&record[12..16]);
    if key_len == 0
        || key_len > MAX_KEY_BYTES
        || payload_len == 0
        || RECORD_HEADER_LEN
            .checked_add(key_len)
            .and_then(|n| n.checked_add(payload_len))
            != Some(len)
    {
        return None;
    }
    let body = &record[RECORD_HEADER_LEN..];
    if crc32c(body) != stored_crc {
        return None;
    }
    let key_bytes = &body[..key_len];
    let payload_bytes = &body[key_len..];
    let decoded_key: CachedKey = bincode::deserialize(key_bytes).ok()?;
    if &decoded_key != key {
        return None;
    }
    let entry: CachedEntry = bincode::deserialize(payload_bytes).ok()?;
    Some((entry, len))
}

struct Inner {
    dir: PathBuf,
    capacity_bytes: u64,
    segment_bytes: usize,
    flush_on_close: bool,
    closed: AtomicBool,
    recovered_from_index: bool,
    shards: [RwLock<FxHashMap<CachedKey, Slot>>; NUM_SHARDS],
    segments: RwLock<SegmentTable>,
    writer: Mutex<WriterState>,
    fill: Arc<tokio::sync::Semaphore>,
    inflight: Mutex<FxHashMap<CachedKey, Arc<InFlightSlot>>>,
    entry_count: AtomicU64,
    index_memory_bytes: AtomicU64,
    live_disk_bytes: AtomicU64,
    disk_write_bytes: AtomicU64,
    disk_write_ios: AtomicU64,
    disk_read_bytes: AtomicU64,
    disk_read_ios: AtomicU64,
    /// Exclusive advisory OS lock guard on `<dir>/.mmap-cache.lock`.
    /// Declared last so that even if dropped without calling `close()`, all
    /// segment mappings and writable file handles drop before `flock` releases.
    dir_lock: Mutex<Option<File>>,
}

impl Inner {
    #[inline]
    fn shard_for(&self, key: &CachedKey) -> &RwLock<FxHashMap<CachedKey, Slot>> {
        &self.shards[shard_index(key)]
    }

    #[inline]
    fn update_shard_memory(&self, old_cap: usize, new_cap: usize) {
        if new_cap > old_cap {
            let delta = (new_cap - old_cap) as u64 * INDEX_BUCKET_BYTES;
            self.index_memory_bytes.fetch_add(delta, Ordering::Relaxed);
        } else if old_cap > new_cap {
            let delta = (old_cap - new_cap) as u64 * INDEX_BUCKET_BYTES;
            sub_saturating(&self.index_memory_bytes, delta);
        }
    }

    fn remove_if_matching_slot(&self, key: &CachedKey, expected: Slot) {
        let shard = self.shard_for(key);
        let mut map = lock_write_unpoison(shard);
        if map.get(key) == Some(&expected) {
            let old_cap = map.capacity();
            map.remove(key);
            sub_saturating(&self.entry_count, 1);
            if map.capacity() > 64 && map.len() * 4 < map.capacity() {
                map.shrink_to_fit();
            }
            self.update_shard_memory(old_cap, map.capacity());
        }
    }

    fn remove_inflight(&self, key: &CachedKey, slot: &Arc<InFlightSlot>) {
        let mut inflight = lock_unpoison(&self.inflight);
        if inflight.get(key).is_some_and(|cur| Arc::ptr_eq(cur, slot)) {
            inflight.remove(key);
        }
    }

    async fn get_cached(self: &Arc<Self>, key: &CachedKey) -> Option<CachedEntry> {
        if self.closed.load(Ordering::Acquire) {
            return None;
        }
        let slot = {
            let map = lock_read_unpoison(self.shard_for(key));
            *map.get(key)?
        };
        let seg = {
            let table = lock_read_unpoison(&self.segments);
            table.ordered.get(&slot.segment_id).cloned()
        };
        let Some(seg) = seg else {
            self.remove_if_matching_slot(key, slot);
            return None;
        };
        // mincore is a hint, not a pin. Avoid an executor hop on hot
        // reads, but never deliberately fault a cold record on a reactor.
        // No index or segment table lock is held across this await.
        let record = if seg.resident(slot) {
            decode_record(key, &seg, slot)
        } else {
            let key = key.clone();
            let mapped = Arc::clone(&seg);
            tokio::task::spawn_blocking(move || decode_record(&key, &mapped, slot))
                .await
                .ok()?
        };
        match record {
            Some((entry, record_len)) => {
                self.disk_read_ios.fetch_add(1, Ordering::Relaxed);
                self.disk_read_bytes
                    .fetch_add(record_len as u64, Ordering::Relaxed);
                Some(entry)
            }
            None => {
                tracing::warn!(
                    segment_id = seg.id,
                    offset = slot.offset,
                    record_len = slot.record_len,
                    "mmap block cache record failed integrity check; evicting slot"
                );
                self.remove_if_matching_slot(key, slot);
                None
            }
        }
    }

    fn sweep_evicted_segments(&self, evicted_ids: &[u64]) {
        if evicted_ids.is_empty() {
            return;
        }
        let mut total_removed = 0u64;
        for shard in &self.shards {
            let mut map = lock_write_unpoison(shard);
            if map.is_empty() {
                continue;
            }
            let old_cap = map.capacity();
            let before = map.len();
            map.retain(|_, slot| !evicted_ids.contains(&slot.segment_id));
            let removed = before - map.len();
            if removed > 0 {
                total_removed += removed as u64;
                if map.capacity() > 64 && map.len() * 4 < map.capacity() {
                    map.shrink_to_fit();
                }
                self.update_shard_memory(old_cap, map.capacity());
            }
        }
        if total_removed > 0 {
            sub_saturating(&self.entry_count, total_removed);
        }
    }

    fn rotate_active_segment_locked(&self, writer: &mut WriterState) -> io::Result<()> {
        // Choose the next segment ID without saturating at `u64::MAX`. If the
        // counter has reached `u64::MAX`, pick the smallest unused ID and
        // reset the segment epoch once creation succeeds so monotonic FIFO and
        // recovery scan order are preserved without ever wedging writes.
        let candidate_id = writer.next_segment_id.max(1);
        let (seg_id, next_id, reset_epoch) = match candidate_id.checked_add(1) {
            Some(next_id) => (candidate_id, next_id, false),
            None => {
                let table = lock_read_unpoison(&self.segments);
                let fresh_id = (1u64..u64::MAX)
                    .find(|id| !table.ordered.contains_key(id))
                    .ok_or_else(|| io::Error::other("mmap block cache segment IDs exhausted"))?;
                (fresh_id, fresh_id + 1, true)
            }
        };

        // Create, initialize, and map the replacement segment BEFORE sealing
        // the current active segment or evicting any existing segments so a
        // creation/I/O failure never destroys valid cached segments.
        let path = self.dir.join(segment_filename(seg_id));
        let file = create_segment_file(&path, self.segment_bytes)?;
        let header = encode_segment_header(seg_id);
        if let Err(err) = write_all_at(&file, &header, 0) {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(err);
        }
        // SAFETY: `self.dir_lock` exclusively guards `self.dir`. The file has
        // already been sized to `self.segment_bytes` and is never shrunk while
        // mapped. Writers only append past `written_len` via `pwrite` before
        // publishing with `Release`, and readers only slice below `written_len`
        // after an `Acquire` load.
        let mmap = match unsafe { memmap2::Mmap::map(&file) } {
            Ok(mmap) => mmap,
            Err(err) => {
                drop(file);
                let _ = fs::remove_file(&path);
                return Err(err);
            }
        };
        if mmap.len() != self.segment_bytes {
            let actual_len = mmap.len();
            drop(mmap);
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(io::Error::other(format!(
                "mmap length mismatch for {}: expected {}, got {}",
                path.display(),
                self.segment_bytes,
                actual_len
            )));
        }
        #[cfg(unix)]
        let _ = mmap.advise(memmap2::Advice::Random);

        let map = Arc::new(SegmentMap::new(seg_id, mmap, SEGMENT_HEADER_LEN, path));

        // Seal previous active segment by dropping its writable File handle;
        // its `Arc<SegmentMap>` stays in `self.segments` unless evicted below.
        writer.active = None;
        writer.next_segment_id = next_id;

        // Evict oldest segments (or all segments on an ID-epoch reset) until
        // adding the new segment fits within `capacity_bytes`, then publish it.
        let (evicted_ids, evicted_segs, evicted_written_bytes) = {
            let mut table = lock_write_unpoison(&self.segments);
            let mut ids = Vec::new();
            let mut segs = Vec::new();
            let mut written_bytes = 0u64;
            let needed = map.map_len() as u64;
            while reset_epoch
                || table.total_allocated_bytes.saturating_add(needed) > self.capacity_bytes
            {
                let Some((id, seg)) = table.ordered.pop_first() else {
                    break;
                };
                table.total_allocated_bytes = table
                    .total_allocated_bytes
                    .saturating_sub(seg.map_len() as u64);
                written_bytes =
                    written_bytes.saturating_add(seg.written_len.load(Ordering::Acquire) as u64);
                ids.push(id);
                segs.push(seg);
            }
            table.total_allocated_bytes = table.total_allocated_bytes.saturating_add(needed);
            table.ordered.insert(seg_id, Arc::clone(&map));
            (ids, segs, written_bytes)
        };

        if !evicted_ids.is_empty() {
            sub_saturating(&self.live_disk_bytes, evicted_written_bytes);
            self.sweep_evicted_segments(&evicted_ids);
            for seg in evicted_segs {
                seg.unlink_file();
            }
        }

        self.live_disk_bytes
            .fetch_add(SEGMENT_HEADER_LEN as u64, Ordering::Relaxed);
        writer.active = Some(ActiveSegment {
            id: seg_id,
            file,
            map,
            write_pos: SEGMENT_HEADER_LEN,
            capacity: self.segment_bytes,
        });
        Ok(())
    }

    fn put_entry(&self, key: CachedKey, entry: &CachedEntry) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let max_record_bytes = self.segment_bytes.saturating_sub(SEGMENT_HEADER_LEN);
        let Some(record_buf) = encode_record(&key, entry) else {
            return;
        };
        if record_buf.len() > max_record_bytes {
            tracing::debug!(
                record_bytes = record_buf.len(),
                max_record_bytes,
                "skipping oversized block cache entry"
            );
            return;
        }

        let mut writer = lock_unpoison(&self.writer);
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let needs_rotate = writer.active.as_ref().is_none_or(|active| {
            active.write_pos.saturating_add(record_buf.len()) > active.capacity
        });
        if needs_rotate && let Err(err) = self.rotate_active_segment_locked(&mut writer) {
            tracing::warn!(error = %err, "mmap block cache segment rotation failed");
            return;
        }

        let Some(active) = writer.active.as_mut() else {
            return;
        };
        let offset = active.write_pos;
        let new_pos = offset + record_buf.len();
        if let Err(err) = write_all_at(&active.file, &record_buf, offset as u64) {
            tracing::warn!(
                segment_id = active.id,
                offset,
                error = %err,
                "mmap block cache record write failed"
            );
            return;
        }
        // Publish newly written bytes BEFORE exposing the slot in the index.
        active.map.written_len.store(new_pos, Ordering::Release);
        active.write_pos = new_pos;

        let slot = Slot {
            segment_id: active.id,
            offset: offset as u32,
            record_len: record_buf.len() as u32,
        };
        let written_len = record_buf.len() as u64;
        self.live_disk_bytes
            .fetch_add(written_len, Ordering::Relaxed);
        self.disk_write_bytes
            .fetch_add(written_len, Ordering::Relaxed);
        self.disk_write_ios.fetch_add(1, Ordering::Relaxed);

        {
            let shard = self.shard_for(&key);
            let mut map = lock_write_unpoison(shard);
            let old_cap = map.capacity();
            let prev = map.insert(key, slot);
            if prev.is_none() {
                self.entry_count.fetch_add(1, Ordering::Relaxed);
            }
            self.update_shard_memory(old_cap, map.capacity());
        }
    }

    fn remove_entry(&self, key: &CachedKey) {
        let shard = self.shard_for(key);
        let mut map = lock_write_unpoison(shard);
        let old_cap = map.capacity();
        if map.remove(key).is_some() {
            sub_saturating(&self.entry_count, 1);
            if map.capacity() > 64 && map.len() * 4 < map.capacity() {
                map.shrink_to_fit();
            }
            self.update_shard_memory(old_cap, map.capacity());
        }
    }

    fn remove_scope(&self, db_cache_id: u64) {
        let mut total_removed = 0u64;
        for shard in &self.shards {
            let mut map = lock_write_unpoison(shard);
            if map.is_empty() {
                continue;
            }
            let old_cap = map.capacity();
            let before = map.len();
            map.retain(|key, _| key.db_cache_id() != db_cache_id);
            let removed = before - map.len();
            if removed > 0 {
                total_removed += removed as u64;
                if map.capacity() > 64 && map.len() * 4 < map.capacity() {
                    map.shrink_to_fit();
                }
                self.update_shard_memory(old_cap, map.capacity());
            }
        }
        if total_removed > 0 {
            sub_saturating(&self.entry_count, total_removed);
        }
    }

    fn flush_sync(&self) -> io::Result<()> {
        let writer = lock_unpoison(&self.writer);
        if self.closed.load(Ordering::Acquire) {
            return Ok(());
        }
        if let Some(active) = &writer.active {
            active.file.sync_data()?;
        }
        Ok(())
    }

    fn write_index_snapshot(&self, next_segment_id: u64) -> io::Result<()> {
        let seg_meta: Vec<(u64, u64, u64)> = {
            let table = lock_read_unpoison(&self.segments);
            table
                .ordered
                .values()
                .map(|seg| {
                    (
                        seg.id,
                        seg.written_len.load(Ordering::Acquire) as u64,
                        seg.map_len() as u64,
                    )
                })
                .collect()
        };
        let live_seg_ids: HashSet<u64> = seg_meta.iter().map(|&(id, _, _)| id).collect();
        let est_entries = self.entry_count.load(Ordering::Relaxed) as usize;
        let mut out = Vec::with_capacity(
            INDEX_HEADER_LEN
                + seg_meta.len() * INDEX_SEG_ENTRY_LEN
                + est_entries.saturating_mul(56)
                + INDEX_TRAILER_LEN,
        );
        out.extend_from_slice(&INDEX_MAGIC);
        out.extend_from_slice(&INDEX_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&next_segment_id.to_le_bytes());
        let seg_count = u32::try_from(seg_meta.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&seg_count.to_le_bytes());
        let entry_count_pos = out.len();
        out.extend_from_slice(&0u64.to_le_bytes());

        for &(id, written_len, file_len) in &seg_meta {
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&written_len.to_le_bytes());
            out.extend_from_slice(&file_len.to_le_bytes());
        }

        let mut actual_entries = 0u64;
        for shard in &self.shards {
            let map = lock_read_unpoison(shard);
            for (key, &slot) in map.iter() {
                if !live_seg_ids.contains(&slot.segment_id) {
                    continue;
                }
                let Ok(key_bytes) = bincode::serialize(key) else {
                    continue;
                };
                let Ok(key_len) = u16::try_from(key_bytes.len()) else {
                    continue;
                };
                if key_bytes.is_empty() || key_bytes.len() > MAX_KEY_BYTES {
                    continue;
                }
                out.extend_from_slice(&key_len.to_le_bytes());
                out.extend_from_slice(&key_bytes);
                out.extend_from_slice(&slot.segment_id.to_le_bytes());
                out.extend_from_slice(&slot.offset.to_le_bytes());
                out.extend_from_slice(&slot.record_len.to_le_bytes());
                actual_entries += 1;
            }
        }
        out[entry_count_pos..entry_count_pos + 8].copy_from_slice(&actual_entries.to_le_bytes());
        let crc = crc32c(&out);
        out.extend_from_slice(&crc.to_le_bytes());

        let tmp_path = self.dir.join(INDEX_TMP_FILENAME);
        let final_path = self.dir.join(INDEX_FILENAME);
        let write_res = (|| -> io::Result<()> {
            let mut file = File::create(&tmp_path)?;
            file.write_all(&out)?;
            file.sync_data()?;
            drop(file);
            fs::rename(&tmp_path, &final_path)?;
            Ok(())
        })();
        if write_res.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
        write_res
    }

    fn clear_sync(&self) {
        let mut writer = lock_unpoison(&self.writer);
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        writer.active = None;
        let segs: Vec<Arc<SegmentMap>> = {
            let mut table = lock_write_unpoison(&self.segments);
            table.total_allocated_bytes = 0;
            std::mem::take(&mut table.ordered).into_values().collect()
        };
        for shard in &self.shards {
            let mut map = lock_write_unpoison(shard);
            map.clear();
            map.shrink_to_fit();
        }
        self.entry_count.store(0, Ordering::Relaxed);
        self.index_memory_bytes.store(0, Ordering::Relaxed);
        self.live_disk_bytes.store(0, Ordering::Relaxed);
        for seg in segs {
            seg.unlink_file();
        }
        let _ = fs::remove_file(self.dir.join(INDEX_FILENAME));
        let _ = fs::remove_file(self.dir.join(INDEX_TMP_FILENAME));
    }

    fn close_sync(&self) -> io::Result<()> {
        let mut writer = lock_unpoison(&self.writer);
        if self.closed.load(Ordering::Acquire) {
            return Ok(());
        }
        self.closed.store(true, Ordering::Release);

        let mut flush_err: Option<io::Error> = None;
        let mut index_written = false;
        let entries_at_close = self.entry_count.load(Ordering::Relaxed);
        let live_disk_bytes_at_close = self.live_disk_bytes.load(Ordering::Relaxed);
        if self.flush_on_close {
            if let Some(active) = &writer.active
                && let Err(err) = active.file.sync_data()
            {
                flush_err = Some(err);
            }
            if flush_err.is_none() {
                match self.write_index_snapshot(writer.next_segment_id) {
                    Ok(()) => index_written = true,
                    Err(err) => flush_err = Some(err),
                }
            }
        }
        tracing::info!(
            dir = %self.dir.display(),
            flush_on_close = self.flush_on_close,
            index_written,
            entries = entries_at_close,
            live_disk_bytes = live_disk_bytes_at_close,
            "closed mmap block cache"
        );

        // Release all writable file handles, segment mmaps, and index heap
        // memory strictly BEFORE dropping `.mmap-cache.lock`.
        writer.active = None;
        {
            let mut table = lock_write_unpoison(&self.segments);
            table.ordered.clear();
            table.total_allocated_bytes = 0;
        }
        for shard in &self.shards {
            let mut map = lock_write_unpoison(shard);
            map.clear();
            map.shrink_to_fit();
        }
        self.entry_count.store(0, Ordering::Relaxed);
        self.index_memory_bytes.store(0, Ordering::Relaxed);
        self.live_disk_bytes.store(0, Ordering::Relaxed);

        // Release the exclusive directory lock strictly LAST so an incoming
        // blue/green slot can open immediately with zero race window.
        drop(lock_unpoison(&self.dir_lock).take());

        match flush_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    // Serialize fills before entering the blocking pool. Otherwise many
    // workers can just wait on the writer lock, starving object reads.
    async fn put_async(self: &Arc<Self>, key: CachedKey, entry: CachedEntry) {
        let permit = self
            .fill
            .clone()
            .acquire_owned()
            .await
            .expect("fill semaphore stays open");
        let inner = Arc::clone(self);
        if let Err(err) = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            inner.put_entry(key, &entry);
        })
        .await
        {
            tracing::warn!(error = %err, "mmap block cache insert task failed");
        }
    }

    async fn fetch_cached(
        self: &Arc<Self>,
        key: CachedKey,
        loader: CacheLoader,
    ) -> Result<CacheFetch, slatedb_fork::Error> {
        let mut loader = Some(loader);
        loop {
            if let Some(entry) = self.get_cached(&key).await {
                return Ok(CacheFetch {
                    entry,
                    lookup: CacheLookup::Hit,
                });
            }
            if self.closed.load(Ordering::Acquire) {
                let load_fn = loader.take().expect("loader consumed once");
                let entry = load_fn().await?;
                return Ok(CacheFetch {
                    entry,
                    lookup: CacheLookup::Miss,
                });
            }

            enum Role {
                Leader(Arc<InFlightSlot>),
                Waiter(Arc<InFlightSlot>),
            }
            let role = {
                let mut inflight = lock_unpoison(&self.inflight);
                if let Some(slot) = inflight.get(&key) {
                    Role::Waiter(Arc::clone(slot))
                } else {
                    let slot = Arc::new(InFlightSlot::new());
                    inflight.insert(key.clone(), Arc::clone(&slot));
                    Role::Leader(slot)
                }
            };

            match role {
                Role::Leader(slot) => {
                    let guard = InFlightGuard {
                        inner: self,
                        key: &key,
                        slot: &slot,
                        completed: false,
                    };
                    if let Some(entry) = self.get_cached(&key).await {
                        guard.finish(Some(entry.clone()));
                        return Ok(CacheFetch {
                            entry,
                            lookup: CacheLookup::Hit,
                        });
                    }
                    let load_fn = loader.take().expect("loader consumed once");
                    match load_fn().await {
                        Ok(entry) => {
                            self.put_async(key.clone(), entry.clone()).await;
                            guard.finish(Some(entry.clone()));
                            return Ok(CacheFetch {
                                entry,
                                lookup: CacheLookup::Miss,
                            });
                        }
                        Err(err) => {
                            guard.finish(None);
                            return Err(err);
                        }
                    }
                }
                Role::Waiter(slot) => {
                    if let Some(entry) = slot.wait().await {
                        return Ok(CacheFetch {
                            entry,
                            lookup: CacheLookup::Hit,
                        });
                    }
                    // Leader failed or was cancelled; loop and retry with our own loader.
                }
            }
        }
    }
}

/// File-backed mmap [`DbCache`] storing immutable SlateDB SST data blocks in
/// bounded append-only `.btbc` segment files under an exclusively locked
/// directory.
#[derive(Clone)]
pub(crate) struct MmapBlockCache {
    inner: Arc<Inner>,
}

impl fmt::Debug for MmapBlockCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MmapBlockCache")
            .field("dir", &self.inner.dir)
            .field("capacity_bytes", &self.capacity_bytes())
            .field(
                "recovered_from_index",
                &self.recovered_from_index_snapshot(),
            )
            .field("read_bytes", &self.disk_read_bytes())
            .field("read_ios", &self.disk_read_ios())
            .field("write_bytes", &self.disk_write_bytes())
            .field("write_ios", &self.disk_write_ios())
            .field("segment_bytes", &self.inner.segment_bytes)
            .field("entries", &self.entry_count())
            .field("index_memory_bytes", &self.index_memory_bytes())
            .field("disk_bytes", &self.disk_bytes())
            .finish_non_exhaustive()
    }
}

impl MmapBlockCache {
    /// Open an mmap block cache in `dir` bounded by `capacity_bytes`,
    /// failing immediately if another process or handle already holds
    /// `<dir>/.mmap-cache.lock`.
    pub(crate) fn open(
        dir: impl Into<PathBuf>,
        capacity_bytes: u64,
        recover: bool,
        flush_on_close: bool,
    ) -> Result<Self, MmapBlockCacheError> {
        Self::open_with_lock_timeout(dir, capacity_bytes, recover, flush_on_close, Duration::ZERO)
    }

    /// Open an mmap block cache in `dir` bounded by `capacity_bytes`, waiting
    /// up to `lock_timeout` for `<dir>/.mmap-cache.lock` before failing closed
    /// with [`MmapBlockCacheError::AlreadyLocked`].
    pub(crate) fn open_with_lock_timeout(
        dir: impl Into<PathBuf>,
        capacity_bytes: u64,
        recover: bool,
        flush_on_close: bool,
        lock_timeout: Duration,
    ) -> Result<Self, MmapBlockCacheError> {
        if capacity_bytes == 0 {
            return Err(MmapBlockCacheError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "mmap block cache capacity must be nonzero",
            )));
        }
        let dir = dir.into();
        fs::create_dir_all(&dir)?;

        // Acquire the exclusive OS file lock BEFORE reading, sweeping, or
        // modifying any file in `dir`.
        let dir_lock = acquire_dir_lock(&dir, lock_timeout)?;
        let segment_bytes = choose_segment_bytes(capacity_bytes);
        // Align effective capacity with the minimum segment size so open,
        // recovery eviction, runtime eviction, and reported capacity agree
        // (preventing `0 < capacity_bytes < 64 KiB` from wiping recovered
        // segments on every reopen).
        let capacity_bytes = capacity_bytes.max(segment_bytes as u64);

        let mut shards: [RwLock<FxHashMap<CachedKey, Slot>>; NUM_SHARDS] =
            std::array::from_fn(|_| RwLock::new(FxHashMap::default()));
        let mut mapped_segments: BTreeMap<u64, Arc<SegmentMap>> = BTreeMap::new();
        let mut next_segment_id = 1u64;
        let mut recovered_from_index = false;

        if !recover {
            // Cold open (e.g. isolated fallback dir): sweep any leftover files
            // inside `dir` except `.mmap-cache.lock`.
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    if entry.file_name().to_str() == Some(LOCK_FILENAME) {
                        continue;
                    }
                    if entry.file_type().is_ok_and(|ft| ft.is_file()) {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        } else {
            let mut candidates: Vec<(u64, PathBuf)> = Vec::new();
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let is_file = entry
                        .file_type()
                        .map(|ft| ft.is_file())
                        .unwrap_or_else(|_| path.is_file());
                    if !is_file {
                        continue;
                    }
                    let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
                        let _ = fs::remove_file(&path);
                        continue;
                    };
                    if name == LOCK_FILENAME || name == INDEX_FILENAME {
                        continue;
                    }
                    if let Some(id) = parse_segment_filename(&name) {
                        candidates.push((id, path));
                    } else {
                        // Clean up stale temp files, garbage files, or legacy
                        // Foyer files left over from a rolling upgrade.
                        let _ = fs::remove_file(&path);
                    }
                }
            }
            candidates.sort_unstable_by_key(|(id, _)| *id);
            if candidates.len() > MAX_RECOVERED_SEGMENTS {
                let drop_count = candidates.len() - MAX_RECOVERED_SEGMENTS;
                for (_, path) in candidates.drain(..drop_count) {
                    let _ = fs::remove_file(&path);
                }
            }

            for (id, path) in candidates {
                let Some(next_after_id) = (id != 0).then(|| id.checked_add(1)).flatten() else {
                    tracing::warn!(
                        segment_id = id,
                        path = %path.display(),
                        "skipping and removing mmap block cache segment with unusable id"
                    );
                    let _ = fs::remove_file(&path);
                    continue;
                };
                let opened = (|| -> Option<Arc<SegmentMap>> {
                    let file = File::open(&path).ok()?;
                    let file_len = file.metadata().ok()?.len();
                    let len_usize = usize::try_from(file_len).ok()?;
                    if len_usize < SEGMENT_HEADER_LEN || file_len > u32::MAX as u64 {
                        return None;
                    }
                    // SAFETY: `dir_lock` exclusively guards `dir`, and recovered
                    // segments are strictly read-only (never modified or truncated).
                    let mmap = unsafe { memmap2::Mmap::map(&file).ok()? };
                    if mmap.len() != len_usize {
                        return None;
                    }
                    if !validate_segment_header(&mmap, id) {
                        return None;
                    }
                    Some(Arc::new(SegmentMap::new(
                        id,
                        mmap,
                        SEGMENT_HEADER_LEN,
                        path.clone(),
                    )))
                })();
                match opened {
                    Some(seg) => {
                        next_segment_id = next_segment_id.max(next_after_id);
                        mapped_segments.insert(id, seg);
                    }
                    None => {
                        tracing::warn!(
                            path = %path.display(),
                            "skipping and removing corrupt mmap block cache segment"
                        );
                        let _ = fs::remove_file(&path);
                    }
                }
            }

            // Consume `index.bin` (single-use) with a strict pre-read size
            // bound so a corrupt/oversized file cannot cause an unbounded
            // allocation before `decode_index_snapshot` checks its size.
            let index_path = dir.join(INDEX_FILENAME);
            let raw_index = read_bounded_index_file(&index_path);
            let _ = fs::remove_file(&index_path);

            let snapshot = raw_index
                .as_deref()
                .and_then(|raw| decode_index_snapshot(raw, &mapped_segments));

            if let Some(snapshot) = snapshot {
                for (&seg_id, &(written_len, _)) in &snapshot.segments {
                    if let Some(seg) = mapped_segments.get(&seg_id) {
                        seg.written_len.store(written_len, Ordering::Release);
                    }
                }
                for (key, slot) in snapshot.entries {
                    let idx = shard_index(&key);
                    shards[idx].get_mut().unwrap().insert(key, slot);
                }
                next_segment_id = next_segment_id.max(snapshot.next_segment_id);
                recovered_from_index = true;
            } else {
                // Sequential CRC-verified recovery scan across valid segments in
                // ascending `segment_id` order (newer overwrites replace older).
                let mut empty_segment_ids = Vec::new();
                for (&seg_id, seg) in &mapped_segments {
                    let bytes = seg.bytes();
                    let mut offset = SEGMENT_HEADER_LEN;
                    while offset + RECORD_HEADER_LEN <= bytes.len() {
                        if bytes[offset..offset + 4] != RECORD_MAGIC {
                            break;
                        }
                        let key_len = u32_le(&bytes[offset + 4..offset + 8]) as usize;
                        let payload_len = u32_le(&bytes[offset + 8..offset + 12]) as usize;
                        let stored_crc = u32_le(&bytes[offset + 12..offset + 16]);
                        let Some(total_len) = RECORD_HEADER_LEN
                            .checked_add(key_len)
                            .and_then(|n| n.checked_add(payload_len))
                        else {
                            break;
                        };
                        let Some(end) = offset.checked_add(total_len) else {
                            break;
                        };
                        if key_len == 0
                            || key_len > MAX_KEY_BYTES
                            || payload_len == 0
                            || end > bytes.len()
                        {
                            break;
                        }
                        let body = &bytes[offset + RECORD_HEADER_LEN..end];
                        if crc32c(body) != stored_crc {
                            break;
                        }
                        let Ok(key) = bincode::deserialize::<CachedKey>(&body[..key_len]) else {
                            break;
                        };
                        let idx = shard_index(&key);
                        shards[idx].get_mut().unwrap().insert(
                            key,
                            Slot {
                                segment_id: seg_id,
                                offset: offset as u32,
                                record_len: total_len as u32,
                            },
                        );
                        offset = end;
                    }
                    seg.written_len.store(offset, Ordering::Release);
                    if offset == SEGMENT_HEADER_LEN {
                        empty_segment_ids.push(seg_id);
                    }
                }
                for seg_id in empty_segment_ids {
                    if let Some(seg) = mapped_segments.remove(&seg_id) {
                        seg.unlink_file();
                    }
                }
            }

            // Enforce `capacity_bytes` if the recovered directory was larger
            // than the current budget (e.g. budget shrunk across restarts).
            let mut total_allocated: u64 = mapped_segments
                .values()
                .map(|seg| seg.map_len() as u64)
                .sum();
            let mut evicted_ids = Vec::new();
            while total_allocated > capacity_bytes {
                let Some((id, seg)) = mapped_segments.pop_first() else {
                    break;
                };
                total_allocated = total_allocated.saturating_sub(seg.map_len() as u64);
                evicted_ids.push(id);
                seg.unlink_file();
            }
            if !evicted_ids.is_empty() {
                for shard in &mut shards {
                    let map = shard.get_mut().unwrap();
                    map.retain(|_, slot| !evicted_ids.contains(&slot.segment_id));
                    if map.capacity() > 64 && map.len() * 4 < map.capacity() {
                        map.shrink_to_fit();
                    }
                }
            }
            #[cfg(unix)]
            for seg in mapped_segments.values() {
                seg.advise_random();
            }
        }

        let total_allocated_bytes: u64 = mapped_segments
            .values()
            .map(|seg| seg.map_len() as u64)
            .sum();
        let live_disk_bytes: u64 = mapped_segments
            .values()
            .map(|seg| seg.written_len.load(Ordering::Acquire) as u64)
            .sum();
        let mut entry_count = 0u64;
        let mut index_memory_bytes = 0u64;
        for shard in &mut shards {
            let map = shard.get_mut().unwrap();
            entry_count += map.len() as u64;
            index_memory_bytes += map.capacity() as u64 * INDEX_BUCKET_BYTES;
        }

        tracing::info!(
            dir = %dir.display(),
            recover,
            recovered_from_index,
            segments = mapped_segments.len(),
            entries = entry_count,
            live_disk_bytes,
            capacity_bytes,
            "opened mmap block cache"
        );

        Ok(Self {
            inner: Arc::new(Inner {
                dir,
                capacity_bytes,
                segment_bytes,
                flush_on_close,
                closed: AtomicBool::new(false),
                recovered_from_index,
                shards,
                segments: RwLock::new(SegmentTable {
                    ordered: mapped_segments,
                    total_allocated_bytes,
                }),
                fill: Arc::new(tokio::sync::Semaphore::new(1)),
                writer: Mutex::new(WriterState {
                    active: None,
                    next_segment_id,
                }),
                inflight: Mutex::new(FxHashMap::default()),
                entry_count: AtomicU64::new(entry_count),
                index_memory_bytes: AtomicU64::new(index_memory_bytes),
                live_disk_bytes: AtomicU64::new(live_disk_bytes),
                disk_write_bytes: AtomicU64::new(0),
                disk_write_ios: AtomicU64::new(0),
                disk_read_bytes: AtomicU64::new(0),
                disk_read_ios: AtomicU64::new(0),
                dir_lock: Mutex::new(dir_lock),
            }),
        })
    }

    /// Configured maximum on-disk capacity in bytes.
    pub(crate) fn capacity_bytes(&self) -> u64 {
        self.inner.capacity_bytes
    }

    /// Approximate heap bytes occupied by the sharded in-memory index.
    pub(crate) fn index_memory_bytes(&self) -> u64 {
        self.inner.index_memory_bytes.load(Ordering::Relaxed)
    }

    /// Live written bytes across active and sealed mmap segments on disk.
    pub(crate) fn disk_bytes(&self) -> u64 {
        self.inner.live_disk_bytes.load(Ordering::Relaxed)
    }

    /// Cumulative record bytes written to mmap segments since open.
    pub(crate) fn disk_write_bytes(&self) -> u64 {
        self.inner.disk_write_bytes.load(Ordering::Relaxed)
    }

    /// Cumulative record writes to mmap segments since open.
    pub(crate) fn disk_write_ios(&self) -> u64 {
        self.inner.disk_write_ios.load(Ordering::Relaxed)
    }

    /// Cumulative record bytes read from mmap segments on cache hits since open.
    pub(crate) fn disk_read_bytes(&self) -> u64 {
        self.inner.disk_read_bytes.load(Ordering::Relaxed)
    }

    /// Cumulative mmap segment reads served on cache hits since open.
    pub(crate) fn disk_read_ios(&self) -> u64 {
        self.inner.disk_read_ios.load(Ordering::Relaxed)
    }

    /// Remove all cached entries and unlink all segment files while keeping
    /// the cache open and exclusively locked.
    #[allow(dead_code)]
    pub(crate) fn clear(&self) {
        self.inner.clear_sync();
    }

    /// Flush active segment data to disk on a blocking thread.
    pub(crate) async fn flush_async(&self) -> io::Result<()> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || inner.flush_sync())
            .await
            .map_err(|err| io::Error::other(format!("mmap block cache flush task failed: {err}")))?
    }

    /// Gracefully flush, persist `index.bin` (when `flush_on_close` is true),
    /// unmap all segment files, drop all file descriptors, and release
    /// `<dir>/.mmap-cache.lock` strictly last. Idempotent.
    pub(crate) async fn close_async(&self) -> io::Result<()> {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || inner.close_sync())
            .await
            .map_err(|err| io::Error::other(format!("mmap block cache close task failed: {err}")))?
    }

    pub(crate) fn recovered_from_index_snapshot(&self) -> bool {
        self.inner.recovered_from_index
    }

    #[cfg(test)]
    fn segment_count(&self) -> usize {
        lock_read_unpoison(&self.inner.segments).ordered.len()
    }

    #[cfg(test)]
    fn allocated_disk_bytes(&self) -> u64 {
        lock_read_unpoison(&self.inner.segments).total_allocated_bytes
    }
}

#[async_trait]
impl DbCache for MmapBlockCache {
    async fn get_block(&self, key: &CachedKey) -> Result<Option<CachedEntry>, slatedb_fork::Error> {
        Ok(self.inner.get_cached(key).await)
    }

    async fn get_index(&self, key: &CachedKey) -> Result<Option<CachedEntry>, slatedb_fork::Error> {
        Ok(self.inner.get_cached(key).await)
    }

    async fn get_filter(
        &self,
        key: &CachedKey,
    ) -> Result<Option<CachedEntry>, slatedb_fork::Error> {
        Ok(self.inner.get_cached(key).await)
    }

    async fn get_stats(&self, key: &CachedKey) -> Result<Option<CachedEntry>, slatedb_fork::Error> {
        Ok(self.inner.get_cached(key).await)
    }

    async fn insert(&self, key: CachedKey, value: CachedEntry) {
        self.inner.put_async(key, value).await;
    }

    async fn remove(&self, key: &CachedKey) {
        self.inner.remove_entry(key);
    }

    fn entry_count(&self) -> u64 {
        self.inner.entry_count.load(Ordering::Relaxed)
    }

    async fn close(&self) -> Result<(), slatedb_fork::Error> {
        if let Err(err) = self.close_async().await {
            tracing::warn!(error = %err, "mmap block cache close failed");
        }
        Ok(())
    }

    async fn flush_scope(&self, db_cache_id: u64) -> Result<(), slatedb_fork::Error> {
        self.inner.remove_scope(db_cache_id);
        Ok(())
    }

    async fn flush_to_disk(&self) -> Result<(), slatedb_fork::Error> {
        if let Err(err) = self.flush_async().await {
            tracing::warn!(error = %err, "mmap block cache flush_to_disk failed");
        }
        Ok(())
    }

    async fn fetch_block(
        &self,
        key: CachedKey,
        loader: CacheLoader,
    ) -> Result<CacheFetch, slatedb_fork::Error> {
        self.inner.fetch_cached(key, loader).await
    }

    async fn fetch_index(
        &self,
        key: CachedKey,
        loader: CacheLoader,
    ) -> Result<CacheFetch, slatedb_fork::Error> {
        self.inner.fetch_cached(key, loader).await
    }

    async fn fetch_filter(
        &self,
        key: CachedKey,
        loader: CacheLoader,
    ) -> Result<CacheFetch, slatedb_fork::Error> {
        self.inner.fetch_cached(key, loader).await
    }

    async fn fetch_stats(
        &self,
        key: CachedKey,
        loader: CacheLoader,
    ) -> Result<CacheFetch, slatedb_fork::Error> {
        self.inner.fetch_cached(key, loader).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use bytes::Bytes;
    use slatedb_fork::{
        BlockCachePolicy, Db, Settings, WriteBatch,
        config::{FlushOptions, FlushType},
        db_cache::SplitCache,
        object_store::path::Path as DbPath,
    };

    use super::*;
    use slatedb_fork::object_store::memory::InMemory;

    /// Captures real SlateDB SST data blocks (`CachedKey`, `CachedEntry`)
    /// emitted by SlateDB during memtable flush and point reads.
    struct CapturingBlockCache {
        entries: Mutex<Vec<(CachedKey, CachedEntry)>>,
        seen: Mutex<HashSet<CachedKey>>,
    }

    impl CapturingBlockCache {
        fn new() -> Self {
            Self {
                entries: Mutex::new(Vec::new()),
                seen: Mutex::new(HashSet::new()),
            }
        }

        fn record(&self, key: CachedKey, entry: CachedEntry) {
            let mut seen = lock_unpoison(&self.seen);
            if seen.insert(key.clone()) {
                lock_unpoison(&self.entries).push((key, entry));
            }
        }

        fn take(&self) -> Vec<(CachedKey, CachedEntry)> {
            std::mem::take(&mut *lock_unpoison(&self.entries))
        }
    }

    #[async_trait]
    impl DbCache for CapturingBlockCache {
        async fn get_block(
            &self,
            _key: &CachedKey,
        ) -> Result<Option<CachedEntry>, slatedb_fork::Error> {
            Ok(None)
        }

        async fn get_index(
            &self,
            _key: &CachedKey,
        ) -> Result<Option<CachedEntry>, slatedb_fork::Error> {
            Ok(None)
        }

        async fn get_filter(
            &self,
            _key: &CachedKey,
        ) -> Result<Option<CachedEntry>, slatedb_fork::Error> {
            Ok(None)
        }

        async fn get_stats(
            &self,
            _key: &CachedKey,
        ) -> Result<Option<CachedEntry>, slatedb_fork::Error> {
            Ok(None)
        }

        async fn insert(&self, key: CachedKey, value: CachedEntry) {
            self.record(key, value);
        }

        async fn remove(&self, _key: &CachedKey) {}

        fn entry_count(&self) -> u64 {
            lock_unpoison(&self.entries).len() as u64
        }

        async fn fetch_block(
            &self,
            key: CachedKey,
            loader: CacheLoader,
        ) -> Result<CacheFetch, slatedb_fork::Error> {
            let entry = loader().await?;
            self.record(key, entry.clone());
            Ok(CacheFetch {
                entry,
                lookup: CacheLookup::Miss,
            })
        }
    }

    async fn capture_real_sst_blocks(
        db_cache_id: u64,
        key_count: usize,
        value_size: usize,
    ) -> Vec<(CachedKey, CachedEntry)> {
        let adapter = Arc::new(InMemory::new());
        let capturing = Arc::new(CapturingBlockCache::new());
        let split: Arc<dyn DbCache> = Arc::new(
            SplitCache::new()
                .with_block_cache(Some(Arc::clone(&capturing) as Arc<dyn DbCache>))
                .build(),
        );
        let settings = Settings {
            compactor_options: None,
            garbage_collector_options: None,
            ..Settings::default()
        };
        let db = Db::builder(DbPath::parse("mmap-cache-fixture").unwrap(), adapter)
            .with_settings(settings)
            .with_block_cache_policy(BlockCachePolicy::default())
            .with_db_cache(split, db_cache_id)
            .build()
            .await
            .unwrap();

        let mut batch = WriteBatch::new();
        for i in 0..key_count {
            let key = format!("k-{db_cache_id:04}-{i:06}").into_bytes();
            let mut val = vec![0u8; value_size];
            for (j, byte) in val.iter_mut().enumerate() {
                *byte = ((i.wrapping_mul(31).wrapping_add(j)) & 0xFF) as u8;
            }
            batch.put_bytes(Bytes::from(key), Bytes::from(val));
        }
        db.write(batch).await.unwrap();
        db.flush_with_options(FlushOptions {
            flush_type: FlushType::MemTable,
        })
        .await
        .unwrap();
        for i in 0..key_count {
            let key = format!("k-{db_cache_id:04}-{i:06}");
            let got = db.get(key.as_bytes()).await.unwrap();
            assert_eq!(got.map(|b| b.len()), Some(value_size));
        }
        db.close().await.unwrap();
        let blocks = capturing.take();
        assert!(
            !blocks.is_empty(),
            "expected SlateDB to emit at least one SST data block"
        );
        blocks
    }

    fn entry_bytes(entry: &CachedEntry) -> Vec<u8> {
        bincode::serialize(entry).expect("serialize CachedEntry")
    }

    fn total_segment_file_bytes(dir: &Path) -> u64 {
        let mut total = 0u64;
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str()
                    && parse_segment_filename(name).is_some()
                    && let Ok(meta) = entry.metadata()
                {
                    total += meta.len();
                }
            }
        }
        total
    }

    #[test]
    fn crc32c_matches_castagnoli_test_vector() {
        assert_eq!(crc32c(b""), 0);
        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
        let mut digest = crc_fast::Digest::new(crc_fast::CrcAlgorithm::Crc32Iscsi);
        digest.update(b"1234");
        digest.update(b"56789");
        assert_eq!(digest.finalize() as u32, 0xE306_9283);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn insert_get_overwrite_remove_flush_scope_and_clear() {
        let blocks_scope_1 = capture_real_sst_blocks(1, 16, 4096).await;
        let blocks_scope_2 = capture_real_sst_blocks(2, 8, 4096).await;
        assert!(blocks_scope_1.len() >= 4);
        assert!(blocks_scope_2.len() >= 2);

        let dir = super::super::tests::Scratch::new();
        let cache = MmapBlockCache::open(dir.path(), 2 * 1024 * 1024, true, true).unwrap();
        assert_eq!(cache.entry_count(), 0);
        assert_eq!(cache.index_memory_bytes(), 0);
        assert_eq!(cache.disk_bytes(), 0);

        for (k, v) in &blocks_scope_1 {
            cache.insert(k.clone(), v.clone()).await;
        }
        for (k, v) in &blocks_scope_2 {
            cache.insert(k.clone(), v.clone()).await;
        }
        let expected_total = (blocks_scope_1.len() + blocks_scope_2.len()) as u64;
        assert_eq!(cache.entry_count(), expected_total);
        assert!(cache.disk_bytes() > 0);
        assert!(cache.disk_write_ios() == expected_total);
        assert!(cache.disk_write_bytes() > 0);

        // Exact read-back for every inserted block.
        for (k, v) in blocks_scope_1.iter().chain(blocks_scope_2.iter()) {
            let got = cache.get_block(k).await.unwrap().expect("cache hit");
            assert_eq!(entry_bytes(&got), entry_bytes(v));
        }
        assert_eq!(cache.disk_read_ios(), expected_total);
        assert!(cache.disk_read_bytes() > 0);

        // Overwrite existing key with a different block's entry: entry_count unchanged.
        let (target_key, _) = &blocks_scope_1[0];
        let (_, replacement_val) = &blocks_scope_1[1];
        cache
            .insert(target_key.clone(), replacement_val.clone())
            .await;
        assert_eq!(cache.entry_count(), expected_total);
        let overwritten = cache.get_block(target_key).await.unwrap().unwrap();
        assert_eq!(entry_bytes(&overwritten), entry_bytes(replacement_val));

        // Remove key -> miss and count decrements.
        cache.remove(target_key).await;
        assert_eq!(cache.entry_count(), expected_total - 1);
        assert!(cache.get_block(target_key).await.unwrap().is_none());

        // `flush_scope(1)` drops all scope-1 entries while preserving scope-2.
        cache.flush_scope(1).await.unwrap();
        assert_eq!(cache.entry_count(), blocks_scope_2.len() as u64);
        for (k, _) in &blocks_scope_1 {
            assert!(cache.get_block(k).await.unwrap().is_none());
        }
        for (k, v) in &blocks_scope_2 {
            let got = cache.get_block(k).await.unwrap().expect("scope 2 survives");
            assert_eq!(entry_bytes(&got), entry_bytes(v));
        }

        // `clear()` empties entries and unlinks segments while keeping the lock intact.
        cache.clear();
        assert_eq!(cache.entry_count(), 0);
        assert_eq!(cache.disk_bytes(), 0);
        assert_eq!(cache.index_memory_bytes(), 0);
        assert_eq!(total_segment_file_bytes(dir.path()), 0);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert!(dir.path().join(LOCK_FILENAME).exists());

        cache.close_async().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn multi_segment_rotation_eviction_and_compact_index_footprint() {
        // Capture ~100 distinct ~4 KiB SST data blocks (~415 KiB total payload).
        let blocks = capture_real_sst_blocks(10, 100, 4096).await;
        assert!(
            blocks.len() >= 80,
            "expected >= 80 distinct blocks, got {}",
            blocks.len()
        );

        let capacity_bytes: u64 = 256 * 1024; // 4 × 64 KiB segments.
        let dir = super::super::tests::Scratch::new();
        let cache = MmapBlockCache::open(dir.path(), capacity_bytes, true, true).unwrap();

        let mut total_payload_bytes = 0u64;
        for (k, v) in &blocks {
            total_payload_bytes += v.size() as u64;
            cache.insert(k.clone(), v.clone()).await;
            assert!(
                cache.allocated_disk_bytes() <= capacity_bytes,
                "allocated {} exceeded capacity {}",
                cache.allocated_disk_bytes(),
                capacity_bytes
            );
            assert!(
                total_segment_file_bytes(dir.path()) <= capacity_bytes,
                "on-disk segment bytes {} exceeded capacity {}",
                total_segment_file_bytes(dir.path()),
                capacity_bytes
            );
        }

        assert!(
            total_payload_bytes > capacity_bytes,
            "test fixture payload ({total_payload_bytes}) must exceed capacity ({capacity_bytes})"
        );
        assert!(
            cache.segment_count() >= 2 && cache.segment_count() <= 4,
            "expected 2..=4 segments under 256 KiB cap, got {}",
            cache.segment_count()
        );
        assert!(
            (cache.entry_count() as usize) < blocks.len(),
            "oldest segments must have been evicted"
        );
        // Oldest block should be evicted; newest blocks must still hit cleanly.
        assert!(cache.get_block(&blocks[0].0).await.unwrap().is_none());
        let newest_check = blocks.len().saturating_sub(10);
        for (k, v) in &blocks[newest_check..] {
            let got = cache
                .get_block(k)
                .await
                .unwrap()
                .expect("newest blocks must remain cached");
            assert_eq!(entry_bytes(&got), entry_bytes(v));
        }

        // Index heap memory must be a tiny fraction of cached payload bytes.
        let index_mem = cache.index_memory_bytes();
        let disk_used = cache.disk_bytes();
        assert!(
            index_mem > 0 && index_mem * 10 < disk_used,
            "expected compact index (index_mem={index_mem}, disk_used={disk_used})"
        );

        cache.close_async().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn warm_handoff_index_fast_path_fallback_scan_and_cold_mode() {
        let blocks = capture_real_sst_blocks(20, 32, 4096).await;
        let dir = super::super::tests::Scratch::new();
        let capacity: u64 = 2 * 1024 * 1024;

        // 1. Primary writer populates cache and closes with `flush_on_close = true`.
        let cache1 = MmapBlockCache::open(dir.path(), capacity, true, true).unwrap();
        for (k, v) in &blocks {
            cache1.insert(k.clone(), v.clone()).await;
        }
        let written_ios = cache1.disk_write_ios();
        let written_bytes = cache1.disk_write_bytes();
        cache1.close_async().await.unwrap();
        // Cumulative write metrics remain observable after close.
        assert_eq!(cache1.disk_write_ios(), written_ios);
        assert_eq!(cache1.disk_write_bytes(), written_bytes);
        assert!(
            dir.path().join(INDEX_FILENAME).exists(),
            "graceful close with flush_on_close=true must persist index.bin"
        );

        // 2. Warm reopen uses O(index) `index.bin` fast path and unlinks `index.bin`.
        let cache2 = MmapBlockCache::open(dir.path(), capacity, true, false).unwrap();
        assert!(
            cache2.recovered_from_index_snapshot(),
            "warm reopen after graceful close must use index.bin fast path"
        );
        assert!(
            !dir.path().join(INDEX_FILENAME).exists(),
            "index.bin must be single-use and unlinked on open"
        );
        assert_eq!(cache2.entry_count(), blocks.len() as u64);
        for (k, v) in &blocks {
            let got = cache2
                .get_block(k)
                .await
                .unwrap()
                .expect("warm handoff hit");
            assert_eq!(entry_bytes(&got), entry_bytes(v));
        }
        assert_eq!(cache2.disk_read_ios(), blocks.len() as u64);

        // Closing with `flush_on_close = false` skips writing `index.bin`.
        cache2.close_async().await.unwrap();
        assert!(
            !dir.path().join(INDEX_FILENAME).exists(),
            "flush_on_close=false must not write index.bin"
        );

        // 3. Reopen without `index.bin` falls back cleanly to sequential CRC segment scan.
        let cache3 = MmapBlockCache::open(dir.path(), capacity, true, true).unwrap();
        assert!(
            !cache3.recovered_from_index_snapshot(),
            "missing index.bin must fall back to sequential segment scan"
        );
        assert_eq!(cache3.entry_count(), blocks.len() as u64);
        for (k, v) in &blocks {
            let got = cache3
                .get_block(k)
                .await
                .unwrap()
                .expect("scan fallback hit");
            assert_eq!(entry_bytes(&got), entry_bytes(v));
        }
        cache3.close_async().await.unwrap();

        // 4. Cold open (`recover = false`, equivalent to `RecoverMode::None`) starts empty.
        let cache4 = MmapBlockCache::open(dir.path(), capacity, false, false).unwrap();
        assert_eq!(cache4.entry_count(), 0);
        assert_eq!(cache4.disk_bytes(), 0);
        assert!(cache4.get_block(&blocks[0].0).await.unwrap().is_none());
        cache4.close_async().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn corrupt_header_bitflip_and_truncated_tail_recover_safely() {
        let blocks = capture_real_sst_blocks(30, 16, 4096).await;
        assert!(blocks.len() >= 6);
        let dir = super::super::tests::Scratch::new();
        let capacity: u64 = 2 * 1024 * 1024;

        // Populate and close cleanly with `index.bin`.
        let cache = MmapBlockCache::open(dir.path(), capacity, true, true).unwrap();
        for (k, v) in &blocks {
            cache.insert(k.clone(), v.clone()).await;
        }
        cache.close_async().await.unwrap();

        // Subtest A: corrupt `index.bin` (bit-flip) -> open falls back to segment scan cleanly.
        let index_path = dir.path().join(INDEX_FILENAME);
        let mut raw_index = fs::read(&index_path).unwrap();
        raw_index[INDEX_HEADER_LEN] ^= 0xFF;
        fs::write(&index_path, &raw_index).unwrap();

        let cache = MmapBlockCache::open(dir.path(), capacity, true, true).unwrap();
        assert!(!cache.recovered_from_index_snapshot());
        assert_eq!(cache.entry_count(), blocks.len() as u64);
        cache.close_async().await.unwrap();

        // Subtest B: bit-flip one byte inside record 0's payload while closed,
        // keeping `index.bin` intact -> read catches CRC mismatch, returns Ok(None),
        // self-heals the corrupt slot, and preserves sibling keys.
        let seg_path = dir.path().join(segment_filename(1));
        let mut seg_bytes = fs::read(&seg_path).unwrap();
        let rec0_key_len =
            u32_le(&seg_bytes[SEGMENT_HEADER_LEN + 4..SEGMENT_HEADER_LEN + 8]) as usize;
        let flip_pos = SEGMENT_HEADER_LEN + RECORD_HEADER_LEN + rec0_key_len + 1;
        seg_bytes[flip_pos] ^= 0x55;
        fs::write(&seg_path, &seg_bytes).unwrap();

        let cache = MmapBlockCache::open(dir.path(), capacity, true, false).unwrap();
        assert!(cache.recovered_from_index_snapshot());
        let before_count = cache.entry_count();
        assert!(
            cache.get_block(&blocks[0].0).await.unwrap().is_none(),
            "bit-flipped record must return clean miss"
        );
        assert_eq!(
            cache.entry_count(),
            before_count - 1,
            "corrupt slot must be self-healed out of index"
        );
        // Sibling keys in the same segment remain intact and readable.
        for (k, v) in &blocks[1..] {
            let got = cache.get_block(k).await.unwrap().expect("sibling key hit");
            assert_eq!(entry_bytes(&got), entry_bytes(v));
        }
        cache.close_async().await.unwrap();

        // Subtest C: unflip record 0, corrupt the LAST record (simulating a torn
        // tail write on crash), plant a corrupt segment header file and stray
        // temp file, delete `index.bin`, and verify crash scan recovery recovers
        // all earlier valid records and cleans corrupt files without failing open.
        seg_bytes[flip_pos] ^= 0x55;
        let mut offset = SEGMENT_HEADER_LEN;
        let mut last_offset = offset;
        while offset + RECORD_HEADER_LEN <= seg_bytes.len()
            && seg_bytes[offset..offset + 4] == RECORD_MAGIC
        {
            let klen = u32_le(&seg_bytes[offset + 4..offset + 8]) as usize;
            let plen = u32_le(&seg_bytes[offset + 8..offset + 12]) as usize;
            last_offset = offset;
            offset += RECORD_HEADER_LEN + klen + plen;
        }
        // Corrupt the final record's payload bytes (torn tail).
        seg_bytes[last_offset + RECORD_HEADER_LEN] ^= 0xFF;
        fs::write(&seg_path, &seg_bytes).unwrap();
        let bad_seg = dir.path().join(segment_filename(999));
        fs::write(&bad_seg, b"not-a-valid-btbc-segment-header-at-all").unwrap();
        let stray_tmp = dir.path().join("stray.tmp");
        fs::write(&stray_tmp, b"partial-junk").unwrap();
        let _ = fs::remove_file(&index_path);

        let cache = MmapBlockCache::open(dir.path(), capacity, true, true).unwrap();
        assert!(!bad_seg.exists(), "corrupt segment file must be cleaned up");
        assert!(!stray_tmp.exists(), "stray temp file must be cleaned up");
        assert_eq!(cache.entry_count(), (blocks.len() - 1) as u64);
        for (k, v) in &blocks[..blocks.len() - 1] {
            let got = cache
                .get_block(k)
                .await
                .unwrap()
                .expect("record before torn tail must recover");
            assert_eq!(entry_bytes(&got), entry_bytes(v));
        }
        assert!(
            cache
                .get_block(&blocks[blocks.len() - 1].0)
                .await
                .unwrap()
                .is_none(),
            "torn tail record must be skipped cleanly"
        );
        cache.close_async().await.unwrap();
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn exclusive_dir_lock_prevents_concurrent_open_and_releases_on_close() {
        let blocks = capture_real_sst_blocks(40, 8, 4096).await;
        let dir = super::super::tests::Scratch::new();
        let capacity: u64 = 2 * 1024 * 1024;

        let cache1 = MmapBlockCache::open(dir.path(), capacity, true, true).unwrap();
        for (k, v) in &blocks {
            cache1.insert(k.clone(), v.clone()).await;
        }
        let seg_bytes_before = total_segment_file_bytes(dir.path());
        assert!(seg_bytes_before > 0);

        // Fail-fast concurrent open on the same directory must fail closed with AlreadyLocked.
        let err = MmapBlockCache::open(dir.path(), capacity, true, true).unwrap_err();
        assert!(
            matches!(err, MmapBlockCacheError::AlreadyLocked { .. }),
            "expected AlreadyLocked, got {err:?}"
        );

        // Bounded-timeout open also fails closed without touching `cache1`'s files.
        let err_wait = MmapBlockCache::open_with_lock_timeout(
            dir.path(),
            capacity,
            false,
            false,
            Duration::from_millis(60),
        )
        .unwrap_err();
        assert!(
            matches!(err_wait, MmapBlockCacheError::AlreadyLocked { .. }),
            "expected AlreadyLocked after timeout, got {err_wait:?}"
        );

        // `cache1`'s files and reads must be completely untouched.
        assert_eq!(total_segment_file_bytes(dir.path()), seg_bytes_before);
        for (k, v) in &blocks {
            let got = cache1
                .get_block(k)
                .await
                .unwrap()
                .expect("cache1 stays intact");
            assert_eq!(entry_bytes(&got), entry_bytes(v));
        }

        // Closing `cache1` flushes, writes `index.bin`, unmaps, and releases `.mmap-cache.lock`.
        cache1.close_async().await.unwrap();

        // Now a second handle opens cleanly and recovers warm blocks immediately.
        let cache2 = MmapBlockCache::open(dir.path(), capacity, true, true).unwrap();
        assert!(cache2.recovered_from_index_snapshot());
        assert_eq!(cache2.entry_count(), blocks.len() as u64);
        for (k, v) in &blocks {
            let got = cache2
                .get_block(k)
                .await
                .unwrap()
                .expect("cache2 recovers warm blocks after cache1 close");
            assert_eq!(entry_bytes(&got), entry_bytes(v));
        }
        cache2.close_async().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_stress_rotation_eviction_and_single_flight_fetch() {
        let blocks = Arc::new(capture_real_sst_blocks(50, 96, 4096).await);
        let expected_map: Arc<FxHashMap<CachedKey, Vec<u8>>> = Arc::new(
            blocks
                .iter()
                .map(|(k, v)| (k.clone(), entry_bytes(v)))
                .collect(),
        );

        let dir = super::super::tests::Scratch::new();
        let capacity_bytes: u64 = 256 * 1024; // Small cap forces frequent rotation + eviction.
        let cache = Arc::new(MmapBlockCache::open(dir.path(), capacity_bytes, true, true).unwrap());

        // 1. Concurrent readers + writers rotating and evicting segments while
        //    holding decoded `CachedEntry` handles across awaits.
        let mut tasks = Vec::new();
        for writer_id in 0..4usize {
            let cache = Arc::clone(&cache);
            let blocks = Arc::clone(&blocks);
            tasks.push(tokio::spawn(async move {
                for round in 0..4usize {
                    for (idx, (k, v)) in blocks.iter().enumerate() {
                        if (idx + writer_id + round) % 4 == 0 {
                            cache.insert(k.clone(), v.clone()).await;
                        }
                        if (idx + writer_id + round) % 19 == 0 {
                            cache.remove(k).await;
                        }
                    }
                    tokio::task::yield_now().await;
                }
            }));
        }
        for reader_id in 0..8usize {
            let cache = Arc::clone(&cache);
            let blocks = Arc::clone(&blocks);
            let expected_map = Arc::clone(&expected_map);
            tasks.push(tokio::spawn(async move {
                let mut held: Vec<(CachedKey, CachedEntry)> = Vec::new();
                for step in 0..200usize {
                    let (k, _) = &blocks[(step * 7 + reader_id * 13) % blocks.len()];
                    if let Some(entry) = cache.get_block(k).await.unwrap() {
                        assert_eq!(entry_bytes(&entry), expected_map[k]);
                        held.push((k.clone(), entry));
                        if held.len() > 16 {
                            let (hk, hv) = held.remove(0);
                            assert_eq!(entry_bytes(&hv), expected_map[&hk]);
                        }
                    }
                    if step % 25 == 0 {
                        tokio::task::yield_now().await;
                    }
                }
                // Verify entries held across rotations/evictions remain valid.
                for (hk, hv) in held {
                    assert_eq!(entry_bytes(&hv), expected_map[&hk]);
                }
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        assert!(cache.allocated_disk_bytes() <= capacity_bytes);

        // 2. Single-flight coalescing on `fetch_block`: 16 concurrent cold callers
        //    for the same key invoke `loader` exactly once (1 Miss, 15 Hits).
        cache.clear();
        let (sf_key, sf_entry) = blocks[0].clone();
        let load_calls = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(tokio::sync::Barrier::new(16));
        let mut waiters = Vec::new();
        for _ in 0..16 {
            let cache = Arc::clone(&cache);
            let key = sf_key.clone();
            let entry = sf_entry.clone();
            let load_calls = Arc::clone(&load_calls);
            let barrier = Arc::clone(&barrier);
            waiters.push(tokio::spawn(async move {
                barrier.wait().await;
                let loader: CacheLoader = Box::new(move || {
                    Box::pin(async move {
                        load_calls.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        Ok(entry)
                    })
                });
                cache.fetch_block(key, loader).await.unwrap()
            }));
        }
        let mut misses = 0usize;
        let mut hits = 0usize;
        for waiter in waiters {
            let fetched = waiter.await.unwrap();
            assert_eq!(entry_bytes(&fetched.entry), entry_bytes(&sf_entry));
            match fetched.lookup {
                CacheLookup::Miss => misses += 1,
                CacheLookup::Hit => hits += 1,
            }
        }
        assert_eq!(
            load_calls.load(Ordering::SeqCst),
            1,
            "single-flight fetch_block must invoke loader exactly once"
        );
        assert_eq!(misses, 1);
        assert_eq!(hits, 15);

        // 3. Leader cancellation safety: aborting an in-flight leader wakes waiters
        //    so they run their own loader instead of deadlocking.
        let (cancel_key, cancel_entry) = blocks[1].clone();
        let leader_started = Arc::new(Notify::new());
        let leader_started_clone = Arc::clone(&leader_started);
        let cache_leader = Arc::clone(&cache);
        let key_leader = cancel_key.clone();
        let leader_task = tokio::spawn(async move {
            let loader: CacheLoader = Box::new(move || {
                Box::pin(async move {
                    leader_started_clone.notify_one();
                    std::future::pending::<Result<CachedEntry, slatedb_fork::Error>>().await
                })
            });
            let _ = cache_leader.fetch_block(key_leader, loader).await;
        });
        leader_started.notified().await;

        let cache_waiter = Arc::clone(&cache);
        let key_waiter = cancel_key.clone();
        let entry_waiter = cancel_entry.clone();
        let waiter_task = tokio::spawn(async move {
            let loader: CacheLoader = Box::new(move || Box::pin(async move { Ok(entry_waiter) }));
            cache_waiter.fetch_block(key_waiter, loader).await.unwrap()
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        leader_task.abort();
        let _ = leader_task.await;

        let recovered = tokio::time::timeout(Duration::from_secs(3), waiter_task)
            .await
            .expect("waiter must not deadlock when leader is cancelled")
            .unwrap();
        assert_eq!(entry_bytes(&recovered.entry), entry_bytes(&cancel_entry));

        cache.close_async().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn oversized_index_bin_is_rejected_without_unbounded_read() {
        let blocks = capture_real_sst_blocks(4, 16, 1024).await;
        let dir = super::super::tests::Scratch::new();
        let capacity: u64 = 256 * 1024;

        let cache = MmapBlockCache::open(dir.path(), capacity, true, true).unwrap();
        for (k, v) in &blocks {
            cache.insert(k.clone(), v.clone()).await;
        }
        cache.close_async().await.unwrap();

        // Replace `index.bin` with a sparse file strictly larger than `MAX_INDEX_FILE_BYTES`.
        let index_path = dir.path().join(INDEX_FILENAME);
        let oversized = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&index_path)
            .unwrap();
        oversized.set_len(MAX_INDEX_FILE_BYTES as u64 + 1).unwrap();
        drop(oversized);

        assert!(read_bounded_index_file(&index_path).is_none());

        // Reopen must reject and unlink the oversized `index.bin` immediately
        // without allocating 256 MiB, and still recover cached blocks via scan.
        let reopened = MmapBlockCache::open(dir.path(), capacity, true, true).unwrap();
        assert!(!reopened.recovered_from_index_snapshot());
        assert!(!index_path.exists());
        assert_eq!(reopened.entry_count(), blocks.len() as u64);
        for (k, v) in &blocks {
            let got = reopened
                .get_block(k)
                .await
                .unwrap()
                .expect("segment scan recovers entry after oversized index.bin rejection");
            assert_eq!(entry_bytes(&got), entry_bytes(v));
        }
        reopened.close_async().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn max_segment_id_and_failed_rotation_preserve_writeability_and_segments() {
        let blocks = capture_real_sst_blocks(16, 48, 4096).await;
        assert!(blocks.len() >= 12);

        // 1. `decode_index_snapshot` must reject `next_segment_id == u64::MAX` and `0`.
        for bad_next in [0u64, u64::MAX] {
            let mut raw = Vec::new();
            raw.extend_from_slice(&INDEX_MAGIC);
            raw.extend_from_slice(&INDEX_VERSION.to_le_bytes());
            raw.extend_from_slice(&0u16.to_le_bytes());
            raw.extend_from_slice(&bad_next.to_le_bytes());
            raw.extend_from_slice(&0u32.to_le_bytes());
            raw.extend_from_slice(&0u64.to_le_bytes());
            let crc = crc32c(&raw);
            raw.extend_from_slice(&crc.to_le_bytes());
            assert!(decode_index_snapshot(&raw, &BTreeMap::new()).is_none());
        }

        // 2. A recovered `seg-fffffffffffffffe.btbc` (`id == u64::MAX - 1`) sets
        //    `next_segment_id = u64::MAX`, and subsequent rotations cleanly reset
        //    the segment ID epoch instead of wedging writes.
        let dir = super::super::tests::Scratch::new();
        let seg_bytes = MIN_TEST_SEGMENT_BYTES;
        let max_minus_one_id = u64::MAX - 1;
        let max_minus_one_path = dir.path().join(segment_filename(max_minus_one_id));
        {
            let file = create_segment_file(&max_minus_one_path, seg_bytes).unwrap();
            let hdr = encode_segment_header(max_minus_one_id);
            write_all_at(&file, &hdr, 0).unwrap();
            let rec = encode_record(&blocks[0].0, &blocks[0].1).unwrap();
            write_all_at(&file, &rec, SEGMENT_HEADER_LEN as u64).unwrap();
        }
        // Also plant an unusable `seg-ffffffffffffffff.btbc` which must be discarded.
        let max_path = dir.path().join(segment_filename(u64::MAX));
        {
            let file = create_segment_file(&max_path, seg_bytes).unwrap();
            write_all_at(&file, &encode_segment_header(u64::MAX), 0).unwrap();
        }

        let cache = MmapBlockCache::open(dir.path(), 256 * 1024, true, true).unwrap();
        assert!(
            !max_path.exists(),
            "seg-ffffffffffffffff.btbc must be removed on open"
        );
        assert!(cache.get_block(&blocks[0].0).await.unwrap().is_some());

        // Inserting enough blocks to trigger multiple rotations must never wedge.
        for (k, v) in &blocks {
            cache.insert(k.clone(), v.clone()).await;
        }
        assert!(cache.disk_write_ios() >= blocks.len() as u64);
        assert!(cache.entry_count() > 0);
        cache.close_async().await.unwrap();

        // 3. A failed segment creation during rotation MUST NOT evict existing
        //    cached segments.
        let dir2 = super::super::tests::Scratch::new();
        let cache2 = MmapBlockCache::open(dir2.path(), 64 * 1024, true, true).unwrap();
        cache2
            .insert(blocks[0].0.clone(), blocks[0].1.clone())
            .await;
        assert!(cache2.get_block(&blocks[0].0).await.unwrap().is_some());
        // Pre-create a colliding filename for the next segment ID so `create_new` fails.
        let next_id = lock_unpoison(&cache2.inner.writer).next_segment_id;
        let colliding = dir2.path().join(segment_filename(next_id));
        fs::write(&colliding, b"blocker").unwrap();
        {
            let mut writer = lock_unpoison(&cache2.inner.writer);
            let err = cache2.inner.rotate_active_segment_locked(&mut writer);
            assert!(err.is_err(), "rotation into pre-existing file must fail");
        }
        // Existing segment and cached entry MUST still be intact!
        assert_eq!(cache2.segment_count(), 1);
        assert!(
            cache2.get_block(&blocks[0].0).await.unwrap().is_some(),
            "failed rotation must not evict existing valid segments"
        );
        let _ = fs::remove_file(&colliding);
        cache2.close_async().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sub_segment_capacity_clamps_consistently_and_acquire_lock_handles_duration_max() {
        let blocks = capture_real_sst_blocks(4, 8, 1024).await;
        let dir = super::super::tests::Scratch::new();
        let cache = MmapBlockCache::open_with_lock_timeout(
            dir.path(),
            16 * 1024,
            true,
            true,
            Duration::MAX,
        )
        .unwrap();
        assert_eq!(cache.capacity_bytes(), MIN_TEST_SEGMENT_BYTES as u64);
        for (k, v) in &blocks {
            cache.insert(k.clone(), v.clone()).await;
        }
        cache.close_async().await.unwrap();

        let reopened = MmapBlockCache::open(dir.path(), 16 * 1024, true, true).unwrap();
        assert_eq!(reopened.capacity_bytes(), MIN_TEST_SEGMENT_BYTES as u64);
        assert!(reopened.recovered_from_index_snapshot());
        assert_eq!(reopened.entry_count(), blocks.len() as u64);
        assert!(reopened.disk_bytes() > 0);
        reopened.close_async().await.unwrap();
    }
}
