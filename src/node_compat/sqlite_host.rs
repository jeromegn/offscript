//! Sandboxed `node:sqlite` host backend over an in-process SQLite VFS.
//!
//! Security and storage invariants:
//! - SQLite NEVER touches the host OS filesystem. Every connection opens
//!   through the custom `"offscript"` VFS (`sqlite3_open_v2` without
//!   `SQLITE_OPEN_URI`, `xDlOpen = None`, `PRAGMA temp_store = MEMORY`,
//!   `PRAGMA journal_mode = MEMORY`, `SQLITE_LIMIT_ATTACHED = 0`,
//!   `SQLITE_DBCONFIG_ENABLE_LOAD_EXTENSION = 0`).
//! - Two embedder storage paths work transparently:
//!   1. **Page/byte-range hook (`Host::sqlite_open`):** returning
//!      `Some(Ok(Box<dyn SqliteStorage>))` binds SQLite's `xRead`/`xWrite`/
//!      `xTruncate`/`xSync`/`xFileSize`/`xClose` directly to the embedder's
//!      storage (for example, object storage paired with a local page cache).
//!   2. **Zero-setup fallback (`Host::sqlite_open` returns `None`):**
//!      automatically piggybacks on `Host::fs_read_file` /
//!      `Host::fs_write_file`, inheriting the host's deny-by-default virtual FS
//!      policy (`EACCES` when virtual FS is not implemented) and flushing
//!      committed snapshots on transaction commit and close.
//! - `:memory:` databases run purely in bounded host RAM (`MAX_SQLITE_DB_BYTES`).
//! - Infinite queries (e.g. unbounded recursive CTEs) are interrupted via
//!   `sqlite3_progress_handler` after `MAX_VM_STEPS_PER_CALL` VM steps.
#[cfg(not(feature = "node-sqlite"))]
use crate::embedding::Host;
use crate::node_compat::io_host::FsError;
#[cfg(not(feature = "node-sqlite"))]
use wasmtime::{AnyRef, Caller, Rooted};

/// Random-access / page-level storage backend for `node:sqlite`.
///
/// Returned from [`Host::sqlite_open`] when an embedder wants to back SQLite
/// databases with custom storage (such as object storage with a local page
/// cache) instead of the default whole-file fallback over
/// [`Host::fs_read_file`] / [`Host::fs_write_file`].
///
/// SQLite issues reads and writes aligned to its page size (typically 4 KiB).
/// Rollback journals and temporary tables stay in bounded host RAM inside
/// Offscript's virtual VFS and are never routed to `SqliteStorage`.
pub trait SqliteStorage: Send {
    /// Current logical size of the database file in bytes.
    fn file_size(&mut self) -> Result<u64, FsError>;
    /// Read bytes starting at `offset` into `buf`, returning how many bytes
    /// were read (`0..=buf.len()`). Short reads at EOF are zero-filled by the
    /// VFS with `SQLITE_IOERR_SHORT_READ` as required by SQLite.
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, FsError>;
    /// Write `data` starting at `offset`, extending the file if needed.
    fn write_at(&mut self, offset: u64, data: &[u8]) -> Result<(), FsError>;
    /// Resize the database file to `size` bytes.
    fn truncate(&mut self, size: u64) -> Result<(), FsError>;
    /// Persist buffered writes (invoked when SQLite commits a transaction).
    fn sync(&mut self) -> Result<(), FsError>;
    /// Close the handle (defaults to [`Self::sync`]).
    fn close(&mut self) -> Result<(), FsError> {
        self.sync()
    }
}

#[cfg(feature = "node-sqlite")]
pub(crate) use enabled::{SqliteState, dispatch};

#[cfg(not(feature = "node-sqlite"))]
#[derive(Default)]
pub(crate) struct SqliteState;

#[cfg(not(feature = "node-sqlite"))]
pub(crate) fn dispatch<T: Host>(
    mut caller: Caller<'_, T>,
    _op: i32,
    _meta: Option<Rooted<AnyRef>>,
    _meta_off: i32,
    _meta_len: i32,
    _data: Option<Rooted<AnyRef>>,
    _data_off: i32,
    _data_len: i32,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    super::io_host::fail_i31(
        &mut caller,
        "ERR_SQLITE_ERROR",
        "1\nSQL logic error\nnode:sqlite is unavailable (built without the node-sqlite feature)",
    )
}

#[cfg(feature = "node-sqlite")]
mod enabled {
    use super::SqliteStorage;
    use crate::embedding::{Host, RealmId};
    use crate::node_compat::io_host::{
        FsError, alloc_guest_bytes, current_realm, fail_i31, normalize_virtual_path,
        read_guest_bytes,
    };
    use libsqlite3_sys as ffi;
    use rand::RngCore;
    use serde::{Deserialize, Serialize};
    use serde_json::Value;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::ptr;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, Once};
    use std::time::{SystemTime, UNIX_EPOCH};
    use wasmtime::{AnyRef, Caller, I31, Rooted};

    // Host ops dispatched from `io_host::fs_call` when `op >= 100`.
    const OP_OPEN: i32 = 100;
    const OP_CLOSE: i32 = 101;
    const OP_EXEC: i32 = 102;
    const OP_PREPARE: i32 = 103;
    const OP_STMT_CLOSE: i32 = 104;
    const OP_STMT_RUN: i32 = 105;
    const OP_STMT_GET: i32 = 106;
    const OP_STMT_ALL: i32 = 107;
    const OP_STMT_ITER_START: i32 = 108;
    const OP_STMT_ITER_NEXT: i32 = 109;
    const OP_STMT_RESET: i32 = 110;
    const OP_STMT_COLUMNS: i32 = 111;
    const OP_STMT_EXPANDED_SQL: i32 = 112;
    const OP_DB_INFO: i32 = 113;
    const OP_ENABLE_DEFENSIVE: i32 = 114;
    const OP_SERIALIZE: i32 = 115;
    const OP_DESERIALIZE: i32 = 116;

    /// Maximum open databases per Store.
    const MAX_SQLITE_DBS: usize = 64;
    /// Maximum prepared statements per Store.
    const MAX_SQLITE_STMTS: usize = 512;
    /// Maximum logical database file size (64 MiB).
    const MAX_SQLITE_DB_BYTES: usize = 64 << 20;
    /// Maximum SQL / metadata payload per host call (16 MiB).
    const MAX_SQLITE_META_BYTES: usize = 16 << 20;
    /// Maximum binary data payload per host call (64 MiB).
    const MAX_SQLITE_DATA_BYTES: usize = 64 << 20;
    /// Maximum encoded result size returned to guest (64 MiB).
    const MAX_RESULT_BYTES: usize = 64 << 20;
    /// Maximum rows collected in a single `all()` call.
    const MAX_ALL_ROWS: usize = 1_000_000;
    /// SQLite progress callback interval (VM instructions).
    const PROGRESS_STEP_INTERVAL: c_int = 10_000;
    /// Maximum progress ticks per host call (~50M SQLite VM instructions).
    const MAX_PROGRESS_TICKS: u64 = 5_000;
    /// JavaScript exact safe integer bounds (`2^53 - 1`).
    const MAX_SAFE_INT: i64 = 9_007_199_254_740_991;
    const MIN_SAFE_INT: i64 = -9_007_199_254_740_991;

    static VFS_NAME: &[u8] = b"offscript\0";
    static VFS_ONCE: Once = Once::new();

    struct PendingOpen {
        storage: Box<dyn SqliteStorage>,
        read_only: bool,
        max_bytes: usize,
    }

    thread_local! {
        static PENDING_OPEN: RefCell<Option<PendingOpen>> = const { RefCell::new(None) };
    }

    struct PendingOpenGuard;
    impl Drop for PendingOpenGuard {
        fn drop(&mut self) {
            PENDING_OPEN.with(|cell| {
                cell.borrow_mut().take();
            });
        }
    }

    /// Bounded in-memory storage used for SQLite temp/journal files.
    struct MemStorage {
        buf: Vec<u8>,
        max_bytes: usize,
    }

    impl MemStorage {
        fn new(max_bytes: usize) -> Self {
            Self {
                buf: Vec::new(),
                max_bytes,
            }
        }
    }

    impl SqliteStorage for MemStorage {
        fn file_size(&mut self) -> Result<u64, FsError> {
            Ok(self.buf.len() as u64)
        }

        fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, FsError> {
            let Ok(off) = usize::try_from(offset) else {
                return Ok(0);
            };
            if off >= self.buf.len() {
                return Ok(0);
            }
            let avail = self.buf.len() - off;
            let n = avail.min(buf.len());
            buf[..n].copy_from_slice(&self.buf[off..off + n]);
            Ok(n)
        }

        fn write_at(&mut self, offset: u64, data: &[u8]) -> Result<(), FsError> {
            let end = offset
                .checked_add(data.len() as u64)
                .ok_or_else(|| FsError::new("EFBIG", "SQLite write offset overflow"))?;
            if end > self.max_bytes as u64 {
                return Err(FsError::new("ENOSPC", "SQLite database exceeds size limit"));
            }
            let off = offset as usize;
            let end = end as usize;
            if end > self.buf.len() {
                self.buf.resize(end, 0);
            }
            self.buf[off..end].copy_from_slice(data);
            Ok(())
        }

        fn truncate(&mut self, size: u64) -> Result<(), FsError> {
            if size > self.max_bytes as u64 {
                return Err(FsError::new("ENOSPC", "SQLite database exceeds size limit"));
            }
            let new_len = size as usize;
            self.buf.resize(new_len, 0);
            if self.buf.capacity() > new_len.saturating_mul(2).saturating_add(1 << 20) {
                self.buf.shrink_to(new_len);
            }
            Ok(())
        }

        fn sync(&mut self) -> Result<(), FsError> {
            Ok(())
        }
    }

    /// Shared buffer backing `VirtualFsStorage`, synced back to
    /// `Host::fs_write_file` on SQLite commit and close.
    struct SharedMemBuf {
        data: Vec<u8>,
        dirty: bool,
        needs_flush: bool,
    }

    struct VirtualFsStorage {
        shared: Arc<Mutex<SharedMemBuf>>,
        max_bytes: usize,
    }

    impl SqliteStorage for VirtualFsStorage {
        fn file_size(&mut self) -> Result<u64, FsError> {
            let guard = self.shared.lock().map_err(|_| FsError::new("EIO", "VFS lock poisoned"))?;
            Ok(guard.data.len() as u64)
        }

        fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, FsError> {
            let guard = self.shared.lock().map_err(|_| FsError::new("EIO", "VFS lock poisoned"))?;
            let Ok(off) = usize::try_from(offset) else {
                return Ok(0);
            };
            if off >= guard.data.len() {
                return Ok(0);
            }
            let n = (guard.data.len() - off).min(buf.len());
            buf[..n].copy_from_slice(&guard.data[off..off + n]);
            Ok(n)
        }

        fn write_at(&mut self, offset: u64, data: &[u8]) -> Result<(), FsError> {
            let end = offset
                .checked_add(data.len() as u64)
                .ok_or_else(|| FsError::new("EFBIG", "SQLite write offset overflow"))?;
            if end > self.max_bytes as u64 {
                return Err(FsError::new("ENOSPC", "SQLite database exceeds size limit"));
            }
            let mut guard = self.shared.lock().map_err(|_| FsError::new("EIO", "VFS lock poisoned"))?;
            let off = offset as usize;
            let end = end as usize;
            if end > guard.data.len() {
                guard.data.resize(end, 0);
            }
            guard.data[off..end].copy_from_slice(data);
            guard.dirty = true;
            Ok(())
        }

        fn truncate(&mut self, size: u64) -> Result<(), FsError> {
            if size > self.max_bytes as u64 {
                return Err(FsError::new("ENOSPC", "SQLite database exceeds size limit"));
            }
            let mut guard = self.shared.lock().map_err(|_| FsError::new("EIO", "VFS lock poisoned"))?;
            let new_len = size as usize;
            guard.data.resize(new_len, 0);
            if guard.data.capacity() > new_len.saturating_mul(2).saturating_add(1 << 20) {
                guard.data.shrink_to(new_len);
            }
            guard.dirty = true;
            Ok(())
        }

        fn sync(&mut self) -> Result<(), FsError> {
            let mut guard = self.shared.lock().map_err(|_| FsError::new("EIO", "VFS lock poisoned"))?;
            if guard.dirty {
                guard.needs_flush = true;
            }
            Ok(())
        }
    }

    struct FileInner {
        storage: Box<dyn SqliteStorage>,
        read_only: bool,
        max_bytes: usize,
    }

    #[repr(C)]
    struct OffscriptFile {
        base: ffi::sqlite3_file,
        inner: *mut FileInner,
    }

    static IO_METHODS: ffi::sqlite3_io_methods = ffi::sqlite3_io_methods {
        iVersion: 1,
        xClose: Some(vfs_close),
        xRead: Some(vfs_read),
        xWrite: Some(vfs_write),
        xTruncate: Some(vfs_truncate),
        xSync: Some(vfs_sync),
        xFileSize: Some(vfs_file_size),
        xLock: Some(vfs_lock),
        xUnlock: Some(vfs_unlock),
        xCheckReservedLock: Some(vfs_check_reserved_lock),
        xFileControl: Some(vfs_file_control),
        xSectorSize: Some(vfs_sector_size),
        xDeviceCharacteristics: Some(vfs_device_characteristics),
        xShmMap: None,
        xShmLock: None,
        xShmBarrier: None,
        xShmUnmap: None,
        xFetch: None,
        xUnfetch: None,
    };

    unsafe extern "C" fn vfs_close(file: *mut ffi::sqlite3_file) -> c_int {
        std::panic::catch_unwind(|| unsafe {
            let f = file as *mut OffscriptFile;
            if f.is_null() || (*f).inner.is_null() {
                return ffi::SQLITE_OK;
            }
            let mut inner = Box::from_raw((*f).inner);
            (*f).inner = ptr::null_mut();
            if !inner.read_only {
                let _ = inner.storage.close();
            }
            ffi::SQLITE_OK
        })
        .unwrap_or(ffi::SQLITE_IOERR_CLOSE)
    }

    unsafe extern "C" fn vfs_read(
        file: *mut ffi::sqlite3_file,
        buf: *mut c_void,
        amt: c_int,
        offset: ffi::sqlite3_int64,
    ) -> c_int {
        std::panic::catch_unwind(|| unsafe {
            if amt < 0 || offset < 0 || (amt > 0 && buf.is_null()) {
                return ffi::SQLITE_IOERR_READ;
            }
            let f = file as *mut OffscriptFile;
            if f.is_null() || (*f).inner.is_null() {
                return ffi::SQLITE_IOERR_READ;
            }
            let inner = &mut *(*f).inner;
            let len = amt as usize;
            let slice = if len == 0 {
                &mut []
            } else {
                std::slice::from_raw_parts_mut(buf as *mut u8, len)
            };
            match inner.storage.read_at(offset as u64, slice) {
                Ok(n) if n >= len => ffi::SQLITE_OK,
                Ok(n) => {
                    slice[n..].fill(0);
                    ffi::SQLITE_IOERR_SHORT_READ
                }
                Err(_) => ffi::SQLITE_IOERR_READ,
            }
        })
        .unwrap_or(ffi::SQLITE_IOERR_READ)
    }

    unsafe extern "C" fn vfs_write(
        file: *mut ffi::sqlite3_file,
        buf: *const c_void,
        amt: c_int,
        offset: ffi::sqlite3_int64,
    ) -> c_int {
        std::panic::catch_unwind(|| unsafe {
            if amt < 0 || offset < 0 || (amt > 0 && buf.is_null()) {
                return ffi::SQLITE_IOERR_WRITE;
            }
            let f = file as *mut OffscriptFile;
            if f.is_null() || (*f).inner.is_null() {
                return ffi::SQLITE_IOERR_WRITE;
            }
            let inner = &mut *(*f).inner;
            if inner.read_only {
                return ffi::SQLITE_READONLY;
            }
            let len = amt as usize;
            let Some(end) = (offset as u64).checked_add(len as u64) else {
                return ffi::SQLITE_FULL;
            };
            if end > inner.max_bytes as u64 {
                return ffi::SQLITE_FULL;
            }
            let slice = if len == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(buf as *const u8, len)
            };
            match inner.storage.write_at(offset as u64, slice) {
                Ok(()) => ffi::SQLITE_OK,
                Err(e) if e.code == "ENOSPC" || e.code == "EFBIG" => ffi::SQLITE_FULL,
                Err(e) if e.code == "EACCES" || e.code == "EROFS" => ffi::SQLITE_READONLY,
                Err(_) => ffi::SQLITE_IOERR_WRITE,
            }
        })
        .unwrap_or(ffi::SQLITE_IOERR_WRITE)
    }

    unsafe extern "C" fn vfs_truncate(
        file: *mut ffi::sqlite3_file,
        size: ffi::sqlite3_int64,
    ) -> c_int {
        std::panic::catch_unwind(|| unsafe {
            if size < 0 {
                return ffi::SQLITE_IOERR_TRUNCATE;
            }
            let f = file as *mut OffscriptFile;
            if f.is_null() || (*f).inner.is_null() {
                return ffi::SQLITE_IOERR_TRUNCATE;
            }
            let inner = &mut *(*f).inner;
            if inner.read_only {
                return ffi::SQLITE_READONLY;
            }
            if (size as u64) > inner.max_bytes as u64 {
                return ffi::SQLITE_FULL;
            }
            match inner.storage.truncate(size as u64) {
                Ok(()) => ffi::SQLITE_OK,
                Err(_) => ffi::SQLITE_IOERR_TRUNCATE,
            }
        })
        .unwrap_or(ffi::SQLITE_IOERR_TRUNCATE)
    }

    unsafe extern "C" fn vfs_sync(file: *mut ffi::sqlite3_file, _flags: c_int) -> c_int {
        std::panic::catch_unwind(|| unsafe {
            let f = file as *mut OffscriptFile;
            if f.is_null() || (*f).inner.is_null() {
                return ffi::SQLITE_IOERR_FSYNC;
            }
            let inner = &mut *(*f).inner;
            if inner.read_only {
                return ffi::SQLITE_OK;
            }
            match inner.storage.sync() {
                Ok(()) => ffi::SQLITE_OK,
                Err(_) => ffi::SQLITE_IOERR_FSYNC,
            }
        })
        .unwrap_or(ffi::SQLITE_IOERR_FSYNC)
    }

    unsafe extern "C" fn vfs_file_size(
        file: *mut ffi::sqlite3_file,
        p_size: *mut ffi::sqlite3_int64,
    ) -> c_int {
        std::panic::catch_unwind(|| unsafe {
            let f = file as *mut OffscriptFile;
            if f.is_null() || (*f).inner.is_null() || p_size.is_null() {
                return ffi::SQLITE_IOERR_FSTAT;
            }
            let inner = &mut *(*f).inner;
            match inner.storage.file_size() {
                Ok(sz) => {
                    *p_size = i64::try_from(sz).unwrap_or(i64::MAX);
                    ffi::SQLITE_OK
                }
                Err(_) => ffi::SQLITE_IOERR_FSTAT,
            }
        })
        .unwrap_or(ffi::SQLITE_IOERR_FSTAT)
    }

    unsafe extern "C" fn vfs_lock(_file: *mut ffi::sqlite3_file, _level: c_int) -> c_int {
        ffi::SQLITE_OK
    }

    unsafe extern "C" fn vfs_unlock(_file: *mut ffi::sqlite3_file, _level: c_int) -> c_int {
        ffi::SQLITE_OK
    }

    unsafe extern "C" fn vfs_check_reserved_lock(
        _file: *mut ffi::sqlite3_file,
        p_res_out: *mut c_int,
    ) -> c_int {
        unsafe {
            if !p_res_out.is_null() {
                *p_res_out = 0;
            }
        }
        ffi::SQLITE_OK
    }

    unsafe extern "C" fn vfs_file_control(
        _file: *mut ffi::sqlite3_file,
        _op: c_int,
        _arg: *mut c_void,
    ) -> c_int {
        ffi::SQLITE_NOTFOUND
    }

    unsafe extern "C" fn vfs_sector_size(_file: *mut ffi::sqlite3_file) -> c_int {
        4096
    }

    unsafe extern "C" fn vfs_device_characteristics(_file: *mut ffi::sqlite3_file) -> c_int {
        0
    }

    unsafe extern "C" fn vfs_open(
        _vfs: *mut ffi::sqlite3_vfs,
        _z_name: ffi::sqlite3_filename,
        file: *mut ffi::sqlite3_file,
        flags: c_int,
        p_out_flags: *mut c_int,
    ) -> c_int {
        std::panic::catch_unwind(|| unsafe {
            let f = file as *mut OffscriptFile;
            (*f).base.pMethods = ptr::null();
            (*f).inner = ptr::null_mut();

            // Disallow WAL sidecar files so all durable state stays on the main
            // database storage backend.
            if (flags & ffi::SQLITE_OPEN_WAL) != 0 {
                return ffi::SQLITE_CANTOPEN;
            }

            let inner = if (flags & ffi::SQLITE_OPEN_MAIN_DB) != 0 {
                let pending = PENDING_OPEN.with(|cell| cell.borrow_mut().take());
                let Some(p) = pending else {
                    // Reject unexpected MAIN_DB opens (e.g. ATTACH DATABASE).
                    return ffi::SQLITE_CANTOPEN;
                };
                FileInner {
                    storage: p.storage,
                    read_only: p.read_only,
                    max_bytes: p.max_bytes,
                }
            } else {
                // Journals, temp tables, transient DBs stay in bounded host RAM.
                FileInner {
                    storage: Box::new(MemStorage::new(MAX_SQLITE_DB_BYTES)),
                    read_only: false,
                    max_bytes: MAX_SQLITE_DB_BYTES,
                }
            };

            let read_only = inner.read_only;
            (*f).inner = Box::into_raw(Box::new(inner));
            (*f).base.pMethods = &IO_METHODS;
            if !p_out_flags.is_null() {
                *p_out_flags = if read_only {
                    (flags & !ffi::SQLITE_OPEN_READWRITE) | ffi::SQLITE_OPEN_READONLY
                } else {
                    flags
                };
            }
            ffi::SQLITE_OK
        })
        .unwrap_or(ffi::SQLITE_CANTOPEN)
    }

    unsafe extern "C" fn vfs_delete(
        _vfs: *mut ffi::sqlite3_vfs,
        _z_name: *const c_char,
        _sync_dir: c_int,
    ) -> c_int {
        ffi::SQLITE_OK
    }

    unsafe extern "C" fn vfs_access(
        _vfs: *mut ffi::sqlite3_vfs,
        _z_name: *const c_char,
        _flags: c_int,
        p_res_out: *mut c_int,
    ) -> c_int {
        unsafe {
            if !p_res_out.is_null() {
                *p_res_out = 0;
            }
        }
        ffi::SQLITE_OK
    }

    unsafe extern "C" fn vfs_full_pathname(
        _vfs: *mut ffi::sqlite3_vfs,
        z_name: *const c_char,
        n_out: c_int,
        z_out: *mut c_char,
    ) -> c_int {
        unsafe {
            if z_name.is_null() || z_out.is_null() || n_out <= 0 {
                return ffi::SQLITE_CANTOPEN;
            }
            let bytes = CStr::from_ptr(z_name).to_bytes();
            if bytes.len() + 1 > n_out as usize {
                return ffi::SQLITE_CANTOPEN;
            }
            ptr::copy_nonoverlapping(bytes.as_ptr(), z_out as *mut u8, bytes.len());
            *z_out.add(bytes.len()) = 0;
            ffi::SQLITE_OK
        }
    }

    unsafe extern "C" fn vfs_randomness(
        _vfs: *mut ffi::sqlite3_vfs,
        n_byte: c_int,
        z_out: *mut c_char,
    ) -> c_int {
        if n_byte <= 0 || z_out.is_null() {
            return 0;
        }
        let slice = unsafe { std::slice::from_raw_parts_mut(z_out as *mut u8, n_byte as usize) };
        rand::thread_rng().fill_bytes(slice);
        n_byte
    }

    unsafe extern "C" fn vfs_sleep(_vfs: *mut ffi::sqlite3_vfs, _microseconds: c_int) -> c_int {
        0
    }

    unsafe extern "C" fn vfs_current_time_int64(
        _vfs: *mut ffi::sqlite3_vfs,
        pi_now: *mut ffi::sqlite3_int64,
    ) -> c_int {
        unsafe {
            if !pi_now.is_null() {
                let unix_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                // Julian day epoch offset in milliseconds (SQLite convention).
                *pi_now = unix_ms + 210_866_760_000_000;
            }
        }
        ffi::SQLITE_OK
    }

    unsafe extern "C" fn vfs_current_time(
        vfs: *mut ffi::sqlite3_vfs,
        pr_now: *mut f64,
    ) -> c_int {
        unsafe {
            let mut ms: ffi::sqlite3_int64 = 0;
            vfs_current_time_int64(vfs, &mut ms);
            if !pr_now.is_null() {
                *pr_now = (ms as f64) / 86_400_000.0;
            }
        }
        ffi::SQLITE_OK
    }

    unsafe extern "C" fn vfs_get_last_error(
        _vfs: *mut ffi::sqlite3_vfs,
        _n_buf: c_int,
        _z_buf: *mut c_char,
    ) -> c_int {
        0
    }

    fn ensure_vfs_registered() {
        VFS_ONCE.call_once(|| {
            let vfs = Box::new(ffi::sqlite3_vfs {
                iVersion: 2,
                szOsFile: std::mem::size_of::<OffscriptFile>() as c_int,
                mxPathname: 4096,
                pNext: ptr::null_mut(),
                zName: VFS_NAME.as_ptr() as *const c_char,
                pAppData: ptr::null_mut(),
                xOpen: Some(vfs_open),
                xDelete: Some(vfs_delete),
                xAccess: Some(vfs_access),
                xFullPathname: Some(vfs_full_pathname),
                xDlOpen: None,
                xDlError: None,
                xDlSym: None,
                xDlClose: None,
                xRandomness: Some(vfs_randomness),
                xSleep: Some(vfs_sleep),
                xCurrentTime: Some(vfs_current_time),
                xGetLastError: Some(vfs_get_last_error),
                xCurrentTimeInt64: Some(vfs_current_time_int64),
                xSetSystemCall: None,
                xGetSystemCall: None,
                xNextSystemCall: None,
            });
            // Register once for the lifetime of the process (`makeDflt = 0` so
            // we never alter SQLite's global default VFS for unrelated code).
            let raw = Box::into_raw(vfs);
            unsafe {
                ffi::sqlite3_vfs_register(raw, 0);
            }
        });
    }

    /// Progress callback budget owned by each `DbEntry`.
    struct ProgressBudget {
        ticks: AtomicU64,
    }

    impl ProgressBudget {
        fn reset(&self) {
            self.ticks.store(0, Ordering::Relaxed);
        }
    }

    unsafe extern "C" fn progress_handler(ctx: *mut c_void) -> c_int {
        if ctx.is_null() {
            return 0;
        }
        let budget = unsafe { &*(ctx as *const ProgressBudget) };
        let prev = budget.ticks.fetch_add(1, Ordering::Relaxed);
        i32::from(prev >= MAX_PROGRESS_TICKS)
    }

    struct VfsMirror {
        realm: RealmId,
        path: String,
        shared: Arc<Mutex<SharedMemBuf>>,
    }

    struct DbEntry {
        raw: *mut ffi::sqlite3,
        progress: Box<ProgressBudget>,
        location: Option<String>,
        vfs_mirror: Option<VfsMirror>,
    }

    // SAFETY: `SqliteState` lives inside a single `wasmtime::Store` and is only
    // accessed under `&mut Store` (never shared across threads concurrently).
    unsafe impl Send for DbEntry {}

    struct StmtEntry {
        db_id: u32,
        raw: *mut ffi::sqlite3_stmt,
        iter_active: bool,
    }

    unsafe impl Send for StmtEntry {}

    #[derive(Default)]
    pub(crate) struct SqliteState {
        next_db_id: u32,
        next_stmt_id: u32,
        dbs: BTreeMap<u32, DbEntry>,
        stmts: BTreeMap<u32, StmtEntry>,
    }

    impl Drop for SqliteState {
        fn drop(&mut self) {
            // Finalize all prepared statements BEFORE closing their databases.
            for (_, stmt) in std::mem::take(&mut self.stmts) {
                unsafe {
                    ffi::sqlite3_finalize(stmt.raw);
                }
            }
            for (_, db) in std::mem::take(&mut self.dbs) {
                unsafe {
                    ffi::sqlite3_progress_handler(db.raw, 0, None, ptr::null_mut());
                    ffi::sqlite3_close(db.raw);
                }
            }
        }
    }

    fn sqlite_err_str(db: *mut ffi::sqlite3, fallback_rc: c_int) -> (c_int, String, String) {
        unsafe {
            let errcode = if !db.is_null() {
                let ext = ffi::sqlite3_extended_errcode(db);
                if ext != 0 { ext } else { fallback_rc }
            } else {
                fallback_rc
            };
            let errstr = {
                let p = ffi::sqlite3_errstr(errcode);
                if p.is_null() {
                    "SQLite error".to_owned()
                } else {
                    CStr::from_ptr(p).to_string_lossy().into_owned()
                }
            };
            let errmsg = if !db.is_null() {
                let p = ffi::sqlite3_errmsg(db);
                if p.is_null() {
                    errstr.clone()
                } else {
                    CStr::from_ptr(p).to_string_lossy().into_owned()
                }
            } else {
                errstr.clone()
            };
            (errcode, errstr, errmsg)
        }
    }

    fn fail_sqlite<T: Host>(
        caller: &mut Caller<'_, T>,
        errcode: c_int,
        errstr: &str,
        errmsg: &str,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        fail_i31(
            caller,
            "ERR_SQLITE_ERROR",
            &format!("{errcode}\n{errstr}\n{errmsg}"),
        )
    }

    fn fail_sqlite_db<T: Host>(
        caller: &mut Caller<'_, T>,
        db: *mut ffi::sqlite3,
        rc: c_int,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let (code, estr, emsg) = sqlite_err_str(db, rc);
        fail_sqlite(caller, code, &estr, &emsg)
    }

    fn flush_vfs_mirror<T: Host>(
        caller: &mut Caller<'_, T>,
        db_id: u32,
        force: bool,
    ) -> Result<(), FsError> {
        let (realm, path, snapshot, shared) = {
            let state = &caller.data_mut().offscript_mut().node_state_mut().sqlite;
            let Some(entry) = state.dbs.get(&db_id) else {
                return Ok(());
            };
            let Some(mirror) = &entry.vfs_mirror else {
                return Ok(());
            };
            let autocommit = unsafe { ffi::sqlite3_get_autocommit(entry.raw) != 0 };
            let guard = mirror
                .shared
                .lock()
                .map_err(|_| FsError::new("EIO", "VFS lock poisoned"))?;
            let should_flush = if force {
                guard.dirty
            } else {
                guard.needs_flush || (guard.dirty && autocommit)
            };
            if !should_flush {
                return Ok(());
            }
            (
                mirror.realm,
                mirror.path.clone(),
                guard.data.clone(),
                mirror.shared.clone(),
            )
        };
        caller.data_mut().fs_write_file(realm, &path, &snapshot, false)?;
        if let Ok(mut guard) = shared.lock() {
            guard.dirty = false;
            guard.needs_flush = false;
        }
        Ok(())
    }

    fn exec_internal(db: *mut ffi::sqlite3, sql: &str) -> Result<(), (c_int, String, String)> {
        let c_sql = CString::new(sql)
            .map_err(|_| (ffi::SQLITE_MISUSE, "bad parameter or other API misuse".into(), "SQL contains NUL byte".into()))?;
        let mut err_ptr: *mut c_char = ptr::null_mut();
        let rc = unsafe {
            ffi::sqlite3_exec(db, c_sql.as_ptr(), None, ptr::null_mut(), &mut err_ptr)
        };
        if rc != ffi::SQLITE_OK {
            let msg = if !err_ptr.is_null() {
                let s = unsafe { CStr::from_ptr(err_ptr).to_string_lossy().into_owned() };
                unsafe { ffi::sqlite3_free(err_ptr as *mut c_void) };
                s
            } else {
                sqlite_err_str(db, rc).2
            };
            let (code, estr, _) = sqlite_err_str(db, rc);
            return Err((code, estr, msg));
        }
        if !err_ptr.is_null() {
            unsafe { ffi::sqlite3_free(err_ptr as *mut c_void) };
        }
        Ok(())
    }

    fn close_db_entry<T: Host>(
        caller: &mut Caller<'_, T>,
        db_id: u32,
    ) -> Result<(), FsError> {
        let flush_res = flush_vfs_mirror(caller, db_id, true);
        let state = &mut caller.data_mut().offscript_mut().node_state_mut().sqlite;
        let stmt_ids: Vec<u32> = state
            .stmts
            .iter()
            .filter_map(|(&sid, s)| (s.db_id == db_id).then_some(sid))
            .collect();
        for sid in stmt_ids {
            if let Some(stmt) = state.stmts.remove(&sid) {
                unsafe {
                    ffi::sqlite3_finalize(stmt.raw);
                }
            }
        }
        if let Some(entry) = state.dbs.remove(&db_id) {
            unsafe {
                ffi::sqlite3_progress_handler(entry.raw, 0, None, ptr::null_mut());
                ffi::sqlite3_close(entry.raw);
            }
        }
        flush_res
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct OpenReq {
        path: String,
        #[serde(default)]
        is_memory: bool,
        #[serde(default)]
        read_only: bool,
        #[serde(default = "default_true")]
        foreign_keys: bool,
        #[serde(default)]
        double_quoted_strings: bool,
        #[serde(default = "default_true")]
        defensive: bool,
    }

    fn default_true() -> bool {
        true
    }

    #[derive(Deserialize)]
    struct DbIdReq {
        db: u32,
    }

    #[derive(Deserialize)]
    struct ExecReq {
        db: u32,
        sql: String,
    }

    #[derive(Deserialize)]
    struct StmtIdReq {
        stmt: u32,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct BindReq {
        stmt: u32,
        #[serde(default)]
        named: Option<serde_json::Map<String, Value>>,
        #[serde(default)]
        pos: Vec<Value>,
        #[serde(default = "default_true")]
        allow_bare: bool,
        #[serde(default)]
        allow_unknown: bool,
        #[serde(default)]
        read_big_ints: bool,
        #[serde(default)]
        return_arrays: bool,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct IterNextReq {
        stmt: u32,
        #[serde(default)]
        read_big_ints: bool,
        #[serde(default)]
        return_arrays: bool,
    }

    #[derive(Deserialize)]
    struct DefensiveReq {
        db: u32,
        active: bool,
    }

    #[derive(Deserialize)]
    struct SchemaReq {
        db: u32,
        #[serde(default)]
        name: Option<String>,
    }

    #[derive(Serialize)]
    struct ColumnMeta {
        column: Option<String>,
        database: Option<String>,
        name: String,
        table: Option<String>,
        #[serde(rename = "type")]
        col_type: Option<String>,
    }

    enum BindError {
        Sqlite(c_int, String, String),
        InvalidState(String),
        InvalidArg(String),
    }

    fn bind_value(
        stmt: *mut ffi::sqlite3_stmt,
        db: *mut ffi::sqlite3,
        idx: c_int,
        val: &Value,
        blobs: &[u8],
    ) -> Result<(), BindError> {
        let rc = unsafe {
            match val {
                Value::Null => ffi::sqlite3_bind_null(stmt, idx),
                Value::Number(n) => {
                    if let Some(i) = n.as_i64() {
                        ffi::sqlite3_bind_int64(stmt, idx, i)
                    } else if let Some(u) = n.as_u64() {
                        if u <= i64::MAX as u64 {
                            ffi::sqlite3_bind_int64(stmt, idx, u as i64)
                        } else {
                            ffi::sqlite3_bind_double(stmt, idx, u as f64)
                        }
                    } else {
                        ffi::sqlite3_bind_double(stmt, idx, n.as_f64().unwrap_or(0.0))
                    }
                }
                Value::String(s) => {
                    let len = c_int::try_from(s.len()).map_err(|_| {
                        BindError::InvalidArg("SQLite string parameter exceeds length limit".into())
                    })?;
                    ffi::sqlite3_bind_text(
                        stmt,
                        idx,
                        s.as_ptr() as *const c_char,
                        len,
                        ffi::SQLITE_TRANSIENT(),
                    )
                }
                Value::Object(obj) => {
                    if let Some(Value::String(s)) = obj.get("$i") {
                        let i = s.parse::<i64>().map_err(|_| {
                            BindError::InvalidArg(format!(
                                "BigInt value is too large for SQLite 64-bit integer: {s}"
                            ))
                        })?;
                        ffi::sqlite3_bind_int64(stmt, idx, i)
                    } else if let Some(Value::Array(pair)) = obj.get("$b") {
                        let off = pair.first().and_then(Value::as_u64).unwrap_or(0) as usize;
                        let len = pair.get(1).and_then(Value::as_u64).unwrap_or(0) as usize;
                        let slice = blobs
                            .get(off..)
                            .and_then(|s| s.get(..len))
                            .ok_or_else(|| BindError::InvalidArg("Invalid BLOB slice".into()))?;
                        let ptr = if slice.is_empty() {
                            ptr::dangling::<c_void>()
                        } else {
                            slice.as_ptr() as *const c_void
                        };
                        ffi::sqlite3_bind_blob64(
                            stmt,
                            idx,
                            ptr,
                            slice.len() as u64,
                            ffi::SQLITE_TRANSIENT(),
                        )
                    } else if let Some(Value::String(f)) = obj.get("$f") {
                        let num = match f.as_str() {
                            "Infinity" => f64::INFINITY,
                            "-Infinity" => f64::NEG_INFINITY,
                            _ => f64::NAN,
                        };
                        if num.is_nan() {
                            ffi::sqlite3_bind_null(stmt, idx)
                        } else {
                            ffi::sqlite3_bind_double(stmt, idx, num)
                        }
                    } else {
                        return Err(BindError::InvalidArg(format!(
                            "Provided value cannot be bound to SQLite parameter {idx}."
                        )));
                    }
                }
                _ => {
                    return Err(BindError::InvalidArg(format!(
                        "Provided value cannot be bound to SQLite parameter {idx}."
                    )));
                }
            }
        };
        if rc != ffi::SQLITE_OK {
            let (code, estr, emsg) = sqlite_err_str(db, rc);
            return Err(BindError::Sqlite(code, estr, emsg));
        }
        Ok(())
    }

    fn bind_all_params(
        stmt: *mut ffi::sqlite3_stmt,
        db: *mut ffi::sqlite3,
        named: Option<&serde_json::Map<String, Value>>,
        pos: &[Value],
        blobs: &[u8],
        allow_bare: bool,
        allow_unknown: bool,
    ) -> Result<(), BindError> {
        unsafe {
            ffi::sqlite3_reset(stmt);
            ffi::sqlite3_clear_bindings(stmt);
        }
        let param_count = unsafe { ffi::sqlite3_bind_parameter_count(stmt) };
        let mut is_named_slot = vec![false; (param_count.max(0) as usize) + 1];
        for i in 1..=param_count {
            let name_ptr = unsafe { ffi::sqlite3_bind_parameter_name(stmt, i) };
            if !name_ptr.is_null() {
                let bytes = unsafe { CStr::from_ptr(name_ptr).to_bytes() };
                if matches!(bytes.first(), Some(b':' | b'@' | b'$')) {
                    is_named_slot[i as usize] = true;
                }
            }
        }

        if let Some(map) = named {
            for (key, val) in map {
                let first = key.as_bytes().first().copied();
                let mut found_idx: c_int = 0;
                if matches!(first, Some(b':' | b'@' | b'$')) {
                    if let Ok(c_key) = CString::new(key.as_str()) {
                        found_idx = unsafe { ffi::sqlite3_bind_parameter_index(stmt, c_key.as_ptr()) };
                    }
                } else if allow_bare {
                    let mut matches_found = 0;
                    for prefix in [':', '@', '$'] {
                        let mut full = String::with_capacity(key.len() + 1);
                        full.push(prefix);
                        full.push_str(key);
                        if let Ok(c_key) = CString::new(full) {
                            let idx = unsafe { ffi::sqlite3_bind_parameter_index(stmt, c_key.as_ptr()) };
                            if idx > 0 {
                                found_idx = idx;
                                matches_found += 1;
                            }
                        }
                    }
                    if matches_found > 1 {
                        return Err(BindError::InvalidState(format!(
                            "Cannot create bare named parameter '{key}' because of conflicting names."
                        )));
                    }
                }
                if found_idx == 0 {
                    if !allow_unknown {
                        return Err(BindError::InvalidState(format!(
                            "Unknown named parameter '{key}'"
                        )));
                    }
                    continue;
                }
                bind_value(stmt, db, found_idx, val, blobs)?;
            }
        }

        // Bind positional arguments to non-named slots in order.
        let mut pos_iter = pos.iter();
        for slot in 1..=param_count {
            if is_named_slot[slot as usize] {
                continue;
            }
            let Some(val) = pos_iter.next() else {
                break;
            };
            bind_value(stmt, db, slot, val, blobs)?;
        }
        Ok(())
    }

    enum EncodeError {
        OutOfRange(i64),
        LimitExceeded,
    }

    fn encode_row(
        stmt: *mut ffi::sqlite3_stmt,
        col_count: c_int,
        read_big_ints: bool,
        blobs: &mut Vec<u8>,
    ) -> Result<Vec<Value>, EncodeError> {
        let mut row = Vec::with_capacity(col_count as usize);
        for col in 0..col_count {
            let ty = unsafe { ffi::sqlite3_column_type(stmt, col) };
            let cell = match ty {
                ffi::SQLITE_NULL => Value::Null,
                ffi::SQLITE_INTEGER => {
                    let v = unsafe { ffi::sqlite3_column_int64(stmt, col) };
                    if read_big_ints {
                        let mut m = serde_json::Map::with_capacity(1);
                        m.insert("$i".into(), Value::String(v.to_string()));
                        Value::Object(m)
                    } else if !(MIN_SAFE_INT..=MAX_SAFE_INT).contains(&v) {
                        return Err(EncodeError::OutOfRange(v));
                    } else {
                        Value::Number(v.into())
                    }
                }
                ffi::SQLITE_FLOAT => {
                    let v = unsafe { ffi::sqlite3_column_double(stmt, col) };
                    if let Some(num) = serde_json::Number::from_f64(v) {
                        Value::Number(num)
                    } else if v.is_nan() {
                        Value::Null
                    } else {
                        let mut m = serde_json::Map::with_capacity(1);
                        m.insert(
                            "$f".into(),
                            Value::String(
                                if v.is_sign_positive() {
                                    "Infinity"
                                } else {
                                    "-Infinity"
                                }
                                .into(),
                            ),
                        );
                        Value::Object(m)
                    }
                }
                ffi::SQLITE_TEXT => {
                    let n = unsafe { ffi::sqlite3_column_bytes(stmt, col) }.max(0) as usize;
                    let ptr = unsafe { ffi::sqlite3_column_text(stmt, col) };
                    if n == 0 || ptr.is_null() {
                        Value::String(String::new())
                    } else {
                        let bytes = unsafe { std::slice::from_raw_parts(ptr, n) };
                        Value::String(String::from_utf8_lossy(bytes).into_owned())
                    }
                }
                ffi::SQLITE_BLOB => {
                    let n = unsafe { ffi::sqlite3_column_bytes(stmt, col) }.max(0) as usize;
                    let ptr = unsafe { ffi::sqlite3_column_blob(stmt, col) } as *const u8;
                    let off = blobs.len();
                    if off.saturating_add(n) > MAX_RESULT_BYTES {
                        return Err(EncodeError::LimitExceeded);
                    }
                    if n > 0 && !ptr.is_null() {
                        let slice = unsafe { std::slice::from_raw_parts(ptr, n) };
                        blobs.extend_from_slice(slice);
                    }
                    let mut m = serde_json::Map::with_capacity(1);
                    m.insert("$b".into(), Value::Array(vec![off.into(), n.into()]));
                    Value::Object(m)
                }
                _ => Value::Null,
            };
            row.push(cell);
        }
        Ok(row)
    }

    fn column_names(stmt: *mut ffi::sqlite3_stmt, col_count: c_int) -> Vec<String> {
        let mut names = Vec::with_capacity(col_count.max(0) as usize);
        for col in 0..col_count {
            let p = unsafe { ffi::sqlite3_column_name(stmt, col) };
            let name = if p.is_null() {
                String::new()
            } else {
                unsafe { CStr::from_ptr(p).to_string_lossy().into_owned() }
            };
            names.push(name);
        }
        names
    }

    fn pack_frame(json_val: &Value, blobs: &[u8]) -> Result<Vec<u8>, ()> {
        let json = serde_json::to_vec(json_val).map_err(|_| ())?;
        let total = 4usize
            .checked_add(json.len())
            .and_then(|n| n.checked_add(blobs.len()))
            .ok_or(())?;
        if total > MAX_RESULT_BYTES {
            return Err(());
        }
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        out.extend_from_slice(&json);
        out.extend_from_slice(blobs);
        Ok(out)
    }

    fn fail_bind<T: Host>(
        caller: &mut Caller<'_, T>,
        err: BindError,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        match err {
            BindError::Sqlite(c, s, m) => fail_sqlite(caller, c, &s, &m),
            BindError::InvalidState(m) => fail_i31(caller, "ERR_INVALID_STATE", &m),
            BindError::InvalidArg(m) => fail_i31(caller, "ERR_INVALID_ARG_TYPE", &m),
        }
    }

    fn fail_encode<T: Host>(
        caller: &mut Caller<'_, T>,
        err: EncodeError,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        match err {
            EncodeError::OutOfRange(v) => fail_i31(
                caller,
                "ERR_OUT_OF_RANGE",
                &format!("Value is too large to be represented as a JavaScript number: {v}"),
            ),
            EncodeError::LimitExceeded => fail_sqlite(
                caller,
                ffi::SQLITE_TOOBIG,
                "string or blob too big",
                "SQLite query result exceeds maximum size",
            ),
        }
    }

    pub(crate) fn dispatch<T: Host>(
        mut caller: Caller<'_, T>,
        op: i32,
        meta: Option<Rooted<AnyRef>>,
        meta_off: i32,
        meta_len: i32,
        data: Option<Rooted<AnyRef>>,
        data_off: i32,
        data_len: i32,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        ensure_vfs_registered();
        let meta_bytes =
            read_guest_bytes(&mut caller, meta, meta_off, meta_len, MAX_SQLITE_META_BYTES)?;
        let realm = current_realm(&mut caller);

        match op {
            OP_OPEN => op_open(&mut caller, realm, &meta_bytes),
            OP_CLOSE => op_close(&mut caller, &meta_bytes),
            OP_EXEC => op_exec(&mut caller, &meta_bytes),
            OP_PREPARE => op_prepare(&mut caller, &meta_bytes),
            OP_STMT_CLOSE => op_stmt_close(&mut caller, &meta_bytes),
            OP_STMT_RUN => {
                let blobs = read_guest_bytes(
                    &mut caller,
                    data,
                    data_off,
                    data_len,
                    MAX_SQLITE_DATA_BYTES,
                )?;
                op_stmt_run(&mut caller, &meta_bytes, &blobs)
            }
            OP_STMT_GET => {
                let blobs = read_guest_bytes(
                    &mut caller,
                    data,
                    data_off,
                    data_len,
                    MAX_SQLITE_DATA_BYTES,
                )?;
                op_stmt_get(&mut caller, &meta_bytes, &blobs)
            }
            OP_STMT_ALL => {
                let blobs = read_guest_bytes(
                    &mut caller,
                    data,
                    data_off,
                    data_len,
                    MAX_SQLITE_DATA_BYTES,
                )?;
                op_stmt_all(&mut caller, &meta_bytes, &blobs)
            }
            OP_STMT_ITER_START => {
                let blobs = read_guest_bytes(
                    &mut caller,
                    data,
                    data_off,
                    data_len,
                    MAX_SQLITE_DATA_BYTES,
                )?;
                op_stmt_iter_start(&mut caller, &meta_bytes, &blobs)
            }
            OP_STMT_ITER_NEXT => op_stmt_iter_next(&mut caller, &meta_bytes),
            OP_STMT_RESET => op_stmt_reset(&mut caller, &meta_bytes),
            OP_STMT_COLUMNS => op_stmt_columns(&mut caller, &meta_bytes),
            OP_STMT_EXPANDED_SQL => op_stmt_expanded_sql(&mut caller, &meta_bytes),
            OP_DB_INFO => op_db_info(&mut caller, &meta_bytes),
            OP_ENABLE_DEFENSIVE => op_enable_defensive(&mut caller, &meta_bytes),
            OP_SERIALIZE => op_serialize(&mut caller, &meta_bytes),
            OP_DESERIALIZE => {
                let raw = read_guest_bytes(
                    &mut caller,
                    data,
                    data_off,
                    data_len,
                    MAX_SQLITE_DB_BYTES,
                )?;
                op_deserialize(&mut caller, &meta_bytes, &raw)
            }
            _ => fail_i31(&mut caller, "EINVAL", "Unknown sqlite host op"),
        }
    }

    fn op_open<T: Host>(
        caller: &mut Caller<'_, T>,
        realm: RealmId,
        meta_bytes: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: OpenReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite open parameters"),
        };
        if caller.data_mut().offscript_mut().node_state_mut().sqlite.dbs.len() >= MAX_SQLITE_DBS {
            return fail_sqlite(
                caller,
                ffi::SQLITE_CANTOPEN,
                "unable to open database file",
                "Too many open SQLite databases",
            );
        }

        let mut vfs_mirror: Option<VfsMirror> = None;
        let location: Option<String>;
        let open_name: CString;
        let _guard = PendingOpenGuard;

        if req.is_memory || req.path == ":memory:" || req.path.is_empty() {
            location = None;
            open_name = CString::new(":memory:").unwrap();
        } else {
            let norm = match normalize_virtual_path(&req.path) {
                Ok(p) => p,
                Err(e) => {
                    return fail_sqlite(
                        caller,
                        ffi::SQLITE_CANTOPEN,
                        "unable to open database file",
                        &e.message,
                    );
                }
            };
            // Prefer the embedder's custom page/byte-range storage hook if provided.
            let storage: Box<dyn SqliteStorage> =
                match caller.data_mut().sqlite_open(realm, &norm, req.read_only) {
                    Some(Ok(custom)) => custom,
                    Some(Err(e)) => {
                        return fail_sqlite(
                            caller,
                            ffi::SQLITE_CANTOPEN,
                            "unable to open database file",
                            &e.message,
                        );
                    }
                    None => {
                        // Fallback: transparently piggyback on `Host::fs_read_file` /
                        // `Host::fs_write_file` (inherits deny-by-default EACCES).
                        let initial = match caller.data_mut().fs_read_file(realm, &norm) {
                            Ok(bytes) => {
                                if bytes.len() > MAX_SQLITE_DB_BYTES {
                                    return fail_sqlite(
                                        caller,
                                        ffi::SQLITE_TOOBIG,
                                        "string or blob too big",
                                        "Database file exceeds maximum supported size",
                                    );
                                }
                                bytes
                            }
                            Err(e) if e.code == "ENOENT" && !req.read_only => {
                                // Verify write permission & parent directory up-front.
                                if let Err(we) = caller.data_mut().fs_write_file(realm, &norm, &[], false) {
                                    return fail_sqlite(
                                        caller,
                                        ffi::SQLITE_CANTOPEN,
                                        "unable to open database file",
                                        &we.message,
                                    );
                                }
                                Vec::new()
                            }
                            Err(e) => {
                                return fail_sqlite(
                                    caller,
                                    ffi::SQLITE_CANTOPEN,
                                    "unable to open database file",
                                    &e.message,
                                );
                            }
                        };
                        let shared = Arc::new(Mutex::new(SharedMemBuf {
                            data: initial,
                            dirty: false,
                            needs_flush: false,
                        }));
                        vfs_mirror = Some(VfsMirror {
                            realm,
                            path: norm.clone(),
                            shared: shared.clone(),
                        });
                        Box::new(VirtualFsStorage {
                            shared,
                            max_bytes: MAX_SQLITE_DB_BYTES,
                        })
                    }
                };
            location = Some(norm.clone());
            open_name = CString::new(norm).map_err(|_| {
                wasmtime::format_err!("Normalized SQLite path unexpectedly contained NUL")
            })?;
            PENDING_OPEN.with(|cell| {
                *cell.borrow_mut() = Some(PendingOpen {
                    storage,
                    read_only: req.read_only,
                    max_bytes: MAX_SQLITE_DB_BYTES,
                });
            });
        }

        let flags = if req.read_only {
            ffi::SQLITE_OPEN_READONLY | ffi::SQLITE_OPEN_NOMUTEX
        } else {
            ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE | ffi::SQLITE_OPEN_NOMUTEX
        };

        let mut raw_db: *mut ffi::sqlite3 = ptr::null_mut();
        let rc = unsafe {
            ffi::sqlite3_open_v2(
                open_name.as_ptr(),
                &mut raw_db,
                flags,
                VFS_NAME.as_ptr() as *const c_char,
            )
        };
        if rc != ffi::SQLITE_OK || raw_db.is_null() {
            let (code, estr, emsg) = sqlite_err_str(raw_db, rc);
            if !raw_db.is_null() {
                unsafe {
                    ffi::sqlite3_close(raw_db);
                }
            }
            return fail_sqlite(caller, code, &estr, &emsg);
        }

        let progress = Box::new(ProgressBudget {
            ticks: AtomicU64::new(0),
        });

        unsafe {
            // Permanent security hardening: never allow loadable extensions,
            // untrusted schemas, or ATTACH to host files.
            ffi::sqlite3_db_config(raw_db, ffi::SQLITE_DBCONFIG_ENABLE_LOAD_EXTENSION, 0, ptr::null_mut::<c_int>());
            ffi::sqlite3_db_config(raw_db, ffi::SQLITE_DBCONFIG_DEFENSIVE, c_int::from(req.defensive), ptr::null_mut::<c_int>());
            ffi::sqlite3_db_config(raw_db, ffi::SQLITE_DBCONFIG_TRUSTED_SCHEMA, 0, ptr::null_mut::<c_int>());
            ffi::sqlite3_db_config(raw_db, ffi::SQLITE_DBCONFIG_ENABLE_ATTACH_CREATE, 0, ptr::null_mut::<c_int>());
            ffi::sqlite3_db_config(raw_db, ffi::SQLITE_DBCONFIG_ENABLE_ATTACH_WRITE, 0, ptr::null_mut::<c_int>());
            let dqs = c_int::from(req.double_quoted_strings);
            ffi::sqlite3_db_config(raw_db, ffi::SQLITE_DBCONFIG_DQS_DML, dqs, ptr::null_mut::<c_int>());
            ffi::sqlite3_db_config(raw_db, ffi::SQLITE_DBCONFIG_DQS_DDL, dqs, ptr::null_mut::<c_int>());

            ffi::sqlite3_limit(raw_db, ffi::SQLITE_LIMIT_LENGTH, 16 << 20);
            ffi::sqlite3_limit(raw_db, ffi::SQLITE_LIMIT_SQL_LENGTH, 1 << 20);
            ffi::sqlite3_limit(raw_db, ffi::SQLITE_LIMIT_COLUMN, 2000);
            ffi::sqlite3_limit(raw_db, ffi::SQLITE_LIMIT_EXPR_DEPTH, 250);
            ffi::sqlite3_limit(raw_db, ffi::SQLITE_LIMIT_COMPOUND_SELECT, 100);
            ffi::sqlite3_limit(raw_db, ffi::SQLITE_LIMIT_ATTACHED, 0);

            ffi::sqlite3_progress_handler(
                raw_db,
                PROGRESS_STEP_INTERVAL,
                Some(progress_handler),
                (&*progress) as *const ProgressBudget as *mut c_void,
            );
        }

        let fk = if req.foreign_keys { "ON" } else { "OFF" };
        let init_sql = if req.read_only {
            format!("PRAGMA temp_store = MEMORY; PRAGMA foreign_keys = {fk};")
        } else {
            format!(
                "PRAGMA temp_store = MEMORY; PRAGMA journal_mode = MEMORY; PRAGMA max_page_count = 16384; PRAGMA foreign_keys = {fk};"
            )
        };
        if let Err((code, estr, emsg)) = exec_internal(raw_db, &init_sql) {
            unsafe {
                ffi::sqlite3_progress_handler(raw_db, 0, None, ptr::null_mut());
                ffi::sqlite3_close(raw_db);
            }
            return fail_sqlite(caller, code, &estr, &emsg);
        }

        let state = &mut caller.data_mut().offscript_mut().node_state_mut().sqlite;
        state.next_db_id = state.next_db_id.wrapping_add(1).max(1);
        while state.dbs.contains_key(&state.next_db_id) {
            state.next_db_id = state.next_db_id.wrapping_add(1).max(1);
        }
        let db_id = state.next_db_id;
        state.dbs.insert(
            db_id,
            DbEntry {
                raw: raw_db,
                progress,
                location: location.clone(),
                vfs_mirror,
            },
        );
        let json = serde_json::to_vec(&serde_json::json!({
            "db": db_id,
            "location": location,
        }))?;
        alloc_guest_bytes(caller, &json)
    }

    fn op_close<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: DbIdReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite close parameters"),
        };
        if let Err(e) = close_db_entry(caller, req.db) {
            return fail_sqlite(caller, ffi::SQLITE_IOERR_FSYNC, "disk I/O error", &e.message);
        }
        Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(0))))
    }

    fn op_exec<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: ExecReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite exec parameters"),
        };
        let raw_db = {
            let state = &caller.data_mut().offscript_mut().node_state_mut().sqlite;
            let Some(entry) = state.dbs.get(&req.db) else {
                return fail_i31(caller, "ERR_INVALID_STATE", "database is not open");
            };
            entry.progress.reset();
            entry.raw
        };
        if let Err((code, estr, emsg)) = exec_internal(raw_db, &req.sql) {
            return fail_sqlite(caller, code, &estr, &emsg);
        }
        if let Err(e) = flush_vfs_mirror(caller, req.db, false) {
            return fail_sqlite(caller, ffi::SQLITE_IOERR_FSYNC, "disk I/O error", &e.message);
        }
        Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(0))))
    }

    fn op_prepare<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: ExecReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite prepare parameters"),
        };
        let raw_db = {
            let state = &caller.data_mut().offscript_mut().node_state_mut().sqlite;
            if state.stmts.len() >= MAX_SQLITE_STMTS {
                return fail_sqlite(
                    caller,
                    ffi::SQLITE_NOMEM,
                    "out of memory",
                    "Too many prepared SQLite statements",
                );
            }
            let Some(entry) = state.dbs.get(&req.db) else {
                return fail_i31(caller, "ERR_INVALID_STATE", "database is not open");
            };
            entry.progress.reset();
            entry.raw
        };
        let c_sql = match CString::new(req.sql.as_str()) {
            Ok(s) => s,
            Err(_) => {
                return fail_sqlite(
                    caller,
                    ffi::SQLITE_MISUSE,
                    "bad parameter or other API misuse",
                    "SQL contains NUL byte",
                );
            }
        };
        let mut raw_stmt: *mut ffi::sqlite3_stmt = ptr::null_mut();
        let rc = unsafe {
            ffi::sqlite3_prepare_v2(
                raw_db,
                c_sql.as_ptr(),
                -1,
                &mut raw_stmt,
                ptr::null_mut(),
            )
        };
        if rc != ffi::SQLITE_OK {
            return fail_sqlite_db(caller, raw_db, rc);
        }
        if raw_stmt.is_null() {
            return fail_sqlite(
                caller,
                ffi::SQLITE_ERROR,
                "SQL logic error",
                "SQL statement is empty",
            );
        }
        let source_sql = unsafe {
            let p = ffi::sqlite3_sql(raw_stmt);
            if p.is_null() {
                req.sql.clone()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        let state = &mut caller.data_mut().offscript_mut().node_state_mut().sqlite;
        state.next_stmt_id = state.next_stmt_id.wrapping_add(1).max(1);
        while state.stmts.contains_key(&state.next_stmt_id) {
            state.next_stmt_id = state.next_stmt_id.wrapping_add(1).max(1);
        }
        let stmt_id = state.next_stmt_id;
        state.stmts.insert(
            stmt_id,
            StmtEntry {
                db_id: req.db,
                raw: raw_stmt,
                iter_active: false,
            },
        );
        let json = serde_json::to_vec(&serde_json::json!({
            "stmt": stmt_id,
            "sourceSQL": source_sql,
        }))?;
        alloc_guest_bytes(caller, &json)
    }

    fn op_stmt_close<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: StmtIdReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite stmt close parameters"),
        };
        let state = &mut caller.data_mut().offscript_mut().node_state_mut().sqlite;
        if let Some(stmt) = state.stmts.remove(&req.stmt) {
            unsafe {
                ffi::sqlite3_finalize(stmt.raw);
            }
        }
        Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(0))))
    }

    fn resolve_stmt<T: Host>(
        caller: &mut Caller<'_, T>,
        stmt_id: u32,
    ) -> Option<(u32, *mut ffi::sqlite3, *mut ffi::sqlite3_stmt)> {
        let state = &caller.data_mut().offscript_mut().node_state_mut().sqlite;
        let stmt = state.stmts.get(&stmt_id)?;
        let db = state.dbs.get(&stmt.db_id)?;
        db.progress.reset();
        Some((stmt.db_id, db.raw, stmt.raw))
    }

    fn op_stmt_run<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
        blobs: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: BindReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite run parameters"),
        };
        let Some((db_id, raw_db, raw_stmt)) = resolve_stmt(caller, req.stmt) else {
            return fail_i31(caller, "ERR_INVALID_STATE", "statement or database is closed");
        };
        if let Err(err) = bind_all_params(
            raw_stmt,
            raw_db,
            req.named.as_ref(),
            &req.pos,
            blobs,
            req.allow_bare,
            req.allow_unknown,
        ) {
            return fail_bind(caller, err);
        }
        let mut rc = unsafe { ffi::sqlite3_step(raw_stmt) };
        while rc == ffi::SQLITE_ROW {
            rc = unsafe { ffi::sqlite3_step(raw_stmt) };
        }
        if rc != ffi::SQLITE_DONE {
            let (code, estr, emsg) = sqlite_err_str(raw_db, rc);
            unsafe {
                ffi::sqlite3_reset(raw_stmt);
            }
            return fail_sqlite(caller, code, &estr, &emsg);
        }
        let changes = unsafe { ffi::sqlite3_changes64(raw_db) };
        let last_id = unsafe { ffi::sqlite3_last_insert_rowid(raw_db) };
        unsafe {
            ffi::sqlite3_reset(raw_stmt);
        }
        if let Err(e) = flush_vfs_mirror(caller, db_id, false) {
            return fail_sqlite(caller, ffi::SQLITE_IOERR_FSYNC, "disk I/O error", &e.message);
        }
        let json = serde_json::to_vec(&serde_json::json!({
            "changes": changes.to_string(),
            "lastInsertRowid": last_id.to_string(),
        }))?;
        alloc_guest_bytes(caller, &json)
    }

    fn op_stmt_get<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
        blobs: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: BindReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite get parameters"),
        };
        let Some((db_id, raw_db, raw_stmt)) = resolve_stmt(caller, req.stmt) else {
            return fail_i31(caller, "ERR_INVALID_STATE", "statement or database is closed");
        };
        if let Err(err) = bind_all_params(
            raw_stmt,
            raw_db,
            req.named.as_ref(),
            &req.pos,
            blobs,
            req.allow_bare,
            req.allow_unknown,
        ) {
            return fail_bind(caller, err);
        }
        let rc = unsafe { ffi::sqlite3_step(raw_stmt) };
        if rc == ffi::SQLITE_DONE {
            unsafe {
                ffi::sqlite3_reset(raw_stmt);
            }
            if let Err(e) = flush_vfs_mirror(caller, db_id, false) {
                return fail_sqlite(caller, ffi::SQLITE_IOERR_FSYNC, "disk I/O error", &e.message);
            }
            return Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(0))));
        }
        if rc != ffi::SQLITE_ROW {
            let (code, estr, emsg) = sqlite_err_str(raw_db, rc);
            unsafe {
                ffi::sqlite3_reset(raw_stmt);
            }
            return fail_sqlite(caller, code, &estr, &emsg);
        }
        let col_count = unsafe { ffi::sqlite3_column_count(raw_stmt) };
        let cols = if req.return_arrays {
            None
        } else {
            Some(column_names(raw_stmt, col_count))
        };
        let mut out_blobs = Vec::new();
        let row_res = encode_row(raw_stmt, col_count, req.read_big_ints, &mut out_blobs);
        unsafe {
            ffi::sqlite3_reset(raw_stmt);
        }
        if let Err(e) = flush_vfs_mirror(caller, db_id, false) {
            return fail_sqlite(caller, ffi::SQLITE_IOERR_FSYNC, "disk I/O error", &e.message);
        }
        let row = match row_res {
            Ok(r) => r,
            Err(e) => return fail_encode(caller, e),
        };
        let payload = serde_json::json!({ "cols": cols, "row": row });
        let Ok(frame) = pack_frame(&payload, &out_blobs) else {
            return fail_encode(caller, EncodeError::LimitExceeded);
        };
        alloc_guest_bytes(caller, &frame)
    }

    fn op_stmt_all<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
        blobs: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: BindReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite all parameters"),
        };
        let Some((db_id, raw_db, raw_stmt)) = resolve_stmt(caller, req.stmt) else {
            return fail_i31(caller, "ERR_INVALID_STATE", "statement or database is closed");
        };
        if let Err(err) = bind_all_params(
            raw_stmt,
            raw_db,
            req.named.as_ref(),
            &req.pos,
            blobs,
            req.allow_bare,
            req.allow_unknown,
        ) {
            return fail_bind(caller, err);
        }
        let col_count = unsafe { ffi::sqlite3_column_count(raw_stmt) };
        let cols = if req.return_arrays {
            None
        } else {
            Some(column_names(raw_stmt, col_count))
        };
        let mut rows: Vec<Vec<Value>> = Vec::new();
        let mut out_blobs = Vec::new();
        loop {
            let rc = unsafe { ffi::sqlite3_step(raw_stmt) };
            if rc == ffi::SQLITE_DONE {
                break;
            }
            if rc != ffi::SQLITE_ROW {
                let (code, estr, emsg) = sqlite_err_str(raw_db, rc);
                unsafe {
                    ffi::sqlite3_reset(raw_stmt);
                }
                return fail_sqlite(caller, code, &estr, &emsg);
            }
            if rows.len() >= MAX_ALL_ROWS {
                unsafe {
                    ffi::sqlite3_reset(raw_stmt);
                }
                return fail_encode(caller, EncodeError::LimitExceeded);
            }
            match encode_row(raw_stmt, col_count, req.read_big_ints, &mut out_blobs) {
                Ok(r) => {
                    rows.push(r);
                    if rows.len() & 1023 == 0 {
                        if caller.data_mut().runtime_charge(64 * 1024).is_err() {
                            unsafe {
                                ffi::sqlite3_reset(raw_stmt);
                            }
                            return fail_encode(caller, EncodeError::LimitExceeded);
                        }
                    }
                }
                Err(e) => {
                    unsafe {
                        ffi::sqlite3_reset(raw_stmt);
                    }
                    return fail_encode(caller, e);
                }
            }
        }
        unsafe {
            ffi::sqlite3_reset(raw_stmt);
        }
        if let Err(e) = flush_vfs_mirror(caller, db_id, false) {
            return fail_sqlite(caller, ffi::SQLITE_IOERR_FSYNC, "disk I/O error", &e.message);
        }
        let payload = serde_json::json!({ "cols": cols, "rows": rows });
        let Ok(frame) = pack_frame(&payload, &out_blobs) else {
            return fail_encode(caller, EncodeError::LimitExceeded);
        };
        alloc_guest_bytes(caller, &frame)
    }

    fn op_stmt_iter_start<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
        blobs: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: BindReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite iterate parameters"),
        };
        let Some((_, raw_db, raw_stmt)) = resolve_stmt(caller, req.stmt) else {
            return fail_i31(caller, "ERR_INVALID_STATE", "statement or database is closed");
        };
        if let Err(err) = bind_all_params(
            raw_stmt,
            raw_db,
            req.named.as_ref(),
            &req.pos,
            blobs,
            req.allow_bare,
            req.allow_unknown,
        ) {
            return fail_bind(caller, err);
        }
        if let Some(entry) = caller
            .data_mut()
            .offscript_mut()
            .node_state_mut()
            .sqlite
            .stmts
            .get_mut(&req.stmt)
        {
            entry.iter_active = true;
        }
        Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(0))))
    }

    fn op_stmt_iter_next<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: IterNextReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite iter next parameters"),
        };
        let (db_id, raw_db, raw_stmt, active) = {
            let state = &caller.data_mut().offscript_mut().node_state_mut().sqlite;
            let Some(stmt) = state.stmts.get(&req.stmt) else {
                return Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(0))));
            };
            let Some(db) = state.dbs.get(&stmt.db_id) else {
                return Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(0))));
            };
            db.progress.reset();
            (stmt.db_id, db.raw, stmt.raw, stmt.iter_active)
        };
        if !active {
            return Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(0))));
        }
        let rc = unsafe { ffi::sqlite3_step(raw_stmt) };
        if rc == ffi::SQLITE_DONE {
            unsafe {
                ffi::sqlite3_reset(raw_stmt);
            }
            if let Some(entry) = caller
                .data_mut()
                .offscript_mut()
                .node_state_mut()
                .sqlite
                .stmts
                .get_mut(&req.stmt)
            {
                entry.iter_active = false;
            }
            if let Err(e) = flush_vfs_mirror(caller, db_id, false) {
                return fail_sqlite(caller, ffi::SQLITE_IOERR_FSYNC, "disk I/O error", &e.message);
            }
            return Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(0))));
        }
        if rc != ffi::SQLITE_ROW {
            let (code, estr, emsg) = sqlite_err_str(raw_db, rc);
            unsafe {
                ffi::sqlite3_reset(raw_stmt);
            }
            if let Some(entry) = caller
                .data_mut()
                .offscript_mut()
                .node_state_mut()
                .sqlite
                .stmts
                .get_mut(&req.stmt)
            {
                entry.iter_active = false;
            }
            return fail_sqlite(caller, code, &estr, &emsg);
        }
        let col_count = unsafe { ffi::sqlite3_column_count(raw_stmt) };
        let cols = if req.return_arrays {
            None
        } else {
            Some(column_names(raw_stmt, col_count))
        };
        let mut out_blobs = Vec::new();
        let row = match encode_row(raw_stmt, col_count, req.read_big_ints, &mut out_blobs) {
            Ok(r) => r,
            Err(e) => {
                unsafe {
                    ffi::sqlite3_reset(raw_stmt);
                }
                if let Some(entry) = caller
                    .data_mut()
                    .offscript_mut()
                    .node_state_mut()
                    .sqlite
                    .stmts
                    .get_mut(&req.stmt)
                {
                    entry.iter_active = false;
                }
                return fail_encode(caller, e);
            }
        };
        let payload = serde_json::json!({ "cols": cols, "row": row });
        let Ok(frame) = pack_frame(&payload, &out_blobs) else {
            return fail_encode(caller, EncodeError::LimitExceeded);
        };
        alloc_guest_bytes(caller, &frame)
    }

    fn op_stmt_reset<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: StmtIdReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite reset parameters"),
        };
        let db_id = {
            let state = &mut caller.data_mut().offscript_mut().node_state_mut().sqlite;
            if let Some(stmt) = state.stmts.get_mut(&req.stmt) {
                stmt.iter_active = false;
                unsafe {
                    ffi::sqlite3_reset(stmt.raw);
                }
                Some(stmt.db_id)
            } else {
                None
            }
        };
        if let Some(db_id) = db_id {
            let _ = flush_vfs_mirror(caller, db_id, false);
        }
        Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(0))))
    }

    fn op_stmt_columns<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: StmtIdReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite columns parameters"),
        };
        let Some((_, _, raw_stmt)) = resolve_stmt(caller, req.stmt) else {
            return fail_i31(caller, "ERR_INVALID_STATE", "statement or database is closed");
        };
        let col_count = unsafe { ffi::sqlite3_column_count(raw_stmt) };
        let mut out = Vec::with_capacity(col_count.max(0) as usize);
        unsafe {
            let opt_cstr = |p: *const c_char| -> Option<String> {
                if p.is_null() {
                    None
                } else {
                    Some(CStr::from_ptr(p).to_string_lossy().into_owned())
                }
            };
            for col in 0..col_count {
                out.push(ColumnMeta {
                    column: opt_cstr(ffi::sqlite3_column_origin_name(raw_stmt, col)),
                    database: opt_cstr(ffi::sqlite3_column_database_name(raw_stmt, col)),
                    name: opt_cstr(ffi::sqlite3_column_name(raw_stmt, col)).unwrap_or_default(),
                    table: opt_cstr(ffi::sqlite3_column_table_name(raw_stmt, col)),
                    col_type: opt_cstr(ffi::sqlite3_column_decltype(raw_stmt, col)),
                });
            }
        }
        let json = serde_json::to_vec(&out)?;
        alloc_guest_bytes(caller, &json)
    }

    fn op_stmt_expanded_sql<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: StmtIdReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite expandedSQL parameters"),
        };
        let Some((_, _, raw_stmt)) = resolve_stmt(caller, req.stmt) else {
            return fail_i31(caller, "ERR_INVALID_STATE", "statement or database is closed");
        };
        let sql = unsafe {
            let p = ffi::sqlite3_expanded_sql(raw_stmt);
            if p.is_null() {
                None
            } else {
                let s = CStr::from_ptr(p).to_string_lossy().into_owned();
                ffi::sqlite3_free(p as *mut c_void);
                Some(s)
            }
        };
        let json = serde_json::to_vec(&sql)?;
        alloc_guest_bytes(caller, &json)
    }

    fn op_db_info<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: DbIdReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite info parameters"),
        };
        let (is_open, is_tx, location) = {
            let state = &caller.data_mut().offscript_mut().node_state_mut().sqlite;
            if let Some(entry) = state.dbs.get(&req.db) {
                let in_tx = unsafe { ffi::sqlite3_get_autocommit(entry.raw) == 0 };
                (true, in_tx, entry.location.clone())
            } else {
                (false, false, None)
            }
        };
        let json = serde_json::to_vec(&serde_json::json!({
            "isOpen": is_open,
            "isTransaction": is_tx,
            "location": location,
        }))?;
        alloc_guest_bytes(caller, &json)
    }

    fn op_enable_defensive<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: DefensiveReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite defensive parameters"),
        };
        let state = &caller.data_mut().offscript_mut().node_state_mut().sqlite;
        let Some(entry) = state.dbs.get(&req.db) else {
            return fail_i31(caller, "ERR_INVALID_STATE", "database is not open");
        };
        unsafe {
            ffi::sqlite3_db_config(
                entry.raw,
                ffi::SQLITE_DBCONFIG_DEFENSIVE,
                c_int::from(req.active),
                ptr::null_mut::<c_int>(),
            );
        }
        Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(0))))
    }

    fn op_serialize<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: SchemaReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite serialize parameters"),
        };
        let raw_db = {
            let state = &caller.data_mut().offscript_mut().node_state_mut().sqlite;
            let Some(entry) = state.dbs.get(&req.db) else {
                return fail_i31(caller, "ERR_INVALID_STATE", "database is not open");
            };
            entry.raw
        };
        let schema_name = req.name.as_deref().unwrap_or("main");
        let c_schema = match CString::new(schema_name) {
            Ok(s) => s,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid schema name"),
        };
        let mut size: ffi::sqlite3_int64 = 0;
        let ptr = unsafe { ffi::sqlite3_serialize(raw_db, c_schema.as_ptr(), &mut size, 0) };
        if ptr.is_null() {
            return fail_sqlite(
                caller,
                ffi::SQLITE_ERROR,
                "SQL logic error",
                "Failed to serialize SQLite database",
            );
        }
        let len = usize::try_from(size).unwrap_or(usize::MAX);
        if len > MAX_SQLITE_DB_BYTES {
            unsafe {
                ffi::sqlite3_free(ptr as *mut c_void);
            }
            return fail_encode(caller, EncodeError::LimitExceeded);
        }
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len).to_vec() };
        unsafe {
            ffi::sqlite3_free(ptr as *mut c_void);
        }
        alloc_guest_bytes(caller, &bytes)
    }

    fn op_deserialize<T: Host>(
        caller: &mut Caller<'_, T>,
        meta_bytes: &[u8],
        raw: &[u8],
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let req: SchemaReq = match serde_json::from_slice(meta_bytes) {
            Ok(v) => v,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid sqlite deserialize parameters"),
        };
        let raw_db = {
            let state = &caller.data_mut().offscript_mut().node_state_mut().sqlite;
            let Some(entry) = state.dbs.get(&req.db) else {
                return fail_i31(caller, "ERR_INVALID_STATE", "database is not open");
            };
            entry.raw
        };
        let schema_name = req.name.as_deref().unwrap_or("main");
        let c_schema = match CString::new(schema_name) {
            Ok(s) => s,
            Err(_) => return fail_i31(caller, "EINVAL", "Invalid schema name"),
        };
        // SQLite recommends extra trailing slack bytes when deserializing
        // untrusted buffers.
        let alloc_len = raw.len().saturating_add(64);
        let buf = unsafe { ffi::sqlite3_malloc64(alloc_len as u64) as *mut u8 };
        if buf.is_null() {
            return fail_sqlite(caller, ffi::SQLITE_NOMEM, "out of memory", "Out of memory");
        }
        unsafe {
            if !raw.is_empty() {
                ptr::copy_nonoverlapping(raw.as_ptr(), buf, raw.len());
            }
            ptr::write_bytes(buf.add(raw.len()), 0, alloc_len - raw.len());
        }
        // NOTE: SQLite guarantees `sqlite3_free(buf)` is called on BOTH success
        // (at close) AND failure when `SQLITE_DESERIALIZE_FREEONCLOSE` is set.
        let rc = unsafe {
            ffi::sqlite3_deserialize(
                raw_db,
                c_schema.as_ptr(),
                buf,
                raw.len() as i64,
                alloc_len as i64,
                ffi::SQLITE_DESERIALIZE_FREEONCLOSE | ffi::SQLITE_DESERIALIZE_RESIZEABLE,
            )
        };
        if rc != ffi::SQLITE_OK {
            return fail_sqlite_db(caller, raw_db, rc);
        }
        // Detach any old VFS mirror since SQLite switched `main` to memdb.
        if let Some(entry) = caller
            .data_mut()
            .offscript_mut()
            .node_state_mut()
            .sqlite
            .dbs
            .get_mut(&req.db)
        {
            entry.vfs_mirror = None;
        }
        Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(0))))
    }
}
