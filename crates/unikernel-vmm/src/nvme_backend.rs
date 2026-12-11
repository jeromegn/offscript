//! Shared pluggable NVMe block-storage backend contract, stack-inline
//! [`SnapshotTokenBuf`], non-blocking [`StoragePoll`] I/O primitives, and
//! controller/overlay snapshot types used across `nvme_emu`, `nvme_overlay`,
//! `snapshot`, and `async_storage`.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

/// Inline stack capacity of [`SnapshotTokenBuf`] (`[u8; 8]` `u64` LSNs,
/// `[u8; 16]` UUIDs, and `[u8; 32]` SHA-256 hashes never touch the heap).
pub const INLINE_TOKEN_CAP: usize = 64;

/// Zero-heap-allocation buffer for [`NvmeBlockBackend::SnapshotToken`] values
/// up to [`INLINE_TOKEN_CAP`] bytes, spilling to `Arc<[u8]>` only when larger.
#[derive(Clone)]
pub enum SnapshotTokenBuf {
    Inline {
        len: u8,
        bytes: [u8; INLINE_TOKEN_CAP],
    },
    Heap(Arc<[u8]>),
}

impl Default for SnapshotTokenBuf {
    fn default() -> Self {
        Self::empty()
    }
}

impl SnapshotTokenBuf {
    #[inline]
    pub const fn empty() -> Self {
        Self::Inline {
            len: 0,
            bytes: [0u8; INLINE_TOKEN_CAP],
        }
    }

    #[inline]
    pub fn from_slice(src: &[u8]) -> Self {
        if src.len() <= INLINE_TOKEN_CAP {
            let mut bytes = [0u8; INLINE_TOKEN_CAP];
            bytes[..src.len()].copy_from_slice(src);
            Self::Inline {
                len: src.len() as u8,
                bytes,
            }
        } else {
            Self::Heap(Arc::from(src))
        }
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        match self {
            Self::Inline { len, bytes } => &bytes[..usize::from(*len)],
            Self::Heap(b) => b,
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.as_slice().len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl AsRef<[u8]> for SnapshotTokenBuf {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl PartialEq for SnapshotTokenBuf {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for SnapshotTokenBuf {}

impl fmt::Debug for SnapshotTokenBuf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SnapshotTokenBuf({}B: {:02x?})", self.len(), self.as_slice())
    }
}

/// Boxed `'static` storage future returned when [`NvmeBlockBackend::poll_read_at`]
/// or [`NvmeBlockBackend::poll_commit_batch`] misses local cache and requires
/// non-blocking async I/O (e.g., object storage / remote block fetch).
pub type BoxStorageFuture<T> = Pin<Box<dyn Future<Output = std::io::Result<T>> + Send + 'static>>;

/// Result payload of [`NvmeBlockBackend::poll_read_at`].
pub enum ReadCompletion {
    /// Synchronous fast path: `poll_read_at` already filled the caller's `buf`
    /// slice (pointing directly into guest `Slot 3` PRP memory) in place with
    /// zero extra copies or allocations.
    FilledInPlace,
    /// Async / deferred path: bytes produced by a completed [`BoxStorageFuture`]
    /// to be scattered into the saved guest `Slot 3` PRP segments.
    Bytes(Vec<u8>),
}

/// Immediate-or-async return value for non-blocking storage operations.
pub enum StoragePoll<T> {
    /// Operation finished inline without yielding the vCPU worker thread.
    Ready(std::io::Result<T>),
    /// Operation requires async I/O; the multi-tenant scheduler should park
    /// this VM off the worker thread until the future completes.
    Pending(BoxStorageFuture<T>),
}

/// How a restored [`NvmeBlockBackend`] instance is being attached from a
/// captured [`SnapshotTokenBuf`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageRestoreMode {
    /// Waking an `L2`-hibernated VM that exclusively resumes its own lineage.
    ResumeExclusive,
    /// Spawning an isolated CoW branch / clone off an `L1` or `L2` checkpoint.
    ForkCow,
}

/// Two-threshold memory & snapshot policy for the VMM's unflushed write overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvmeOverlayConfig {
    /// Hard cap on unflushed dirty bytes retained in VMM RAM during execution
    /// (default `4 MiB`). Exceeding this cap automatically spills sorted dirty
    /// runs via [`NvmeBlockBackend::poll_commit_batch`].
    pub max_unflushed_bytes: usize,
    /// Pre-snapshot threshold (default `128 KiB`). When `unflushed_bytes`
    /// exceeds this threshold at `L1`/`L2` snapshot capture time, the VMM
    /// commits the batch first so the snapshot carries `0` disk bytes (only
    /// [`NvmeBlockBackend::SnapshotToken`]); smaller tails ride inline in the
    /// zstd-compressed `SnapshotLayer` with `0` storage commits.
    pub max_snapshot_overlay_bytes: usize,
}

impl Default for NvmeOverlayConfig {
    fn default() -> Self {
        Self {
            max_unflushed_bytes: 4 << 20,
            max_snapshot_overlay_bytes: 128 << 10,
        }
    }
}

/// Pluggable host block/database storage backend for `NvmeDisk`.
///
/// The VMM's sector-masked 4 KiB unflushed write overlay absorbs and coalesces
/// sub-flush guest write churn in RAM, calling [`Self::commit_batch`] (or
/// [`Self::poll_commit_batch`]) with sorted, non-overlapping `(offset, bytes)`
/// runs on `NVMe Flush` or when [`NvmeOverlayConfig::max_unflushed_bytes`] is
/// reached.
pub trait NvmeBlockBackend: Send + 'static {
    /// Zero-heap-allocation checkpoint token (e.g. `[u8; 8]` for a `u64` LSN).
    type SnapshotToken: AsRef<[u8]>;

    /// Total namespace capacity in bytes (`>= 1 MiB`; rounded down to 512 B LBAs).
    fn size(&self) -> u64;

    /// Whether writes and `Flush` should be rejected with `SC_READ_ONLY`.
    fn read_only(&self) -> bool {
        false
    }

    /// Synchronous read into `buf` (points directly into guest `Slot 3` PRP RAM
    /// when uncached in the VMM overlay).
    fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()>;

    /// Non-blocking read: defaults to [`Self::read_at`] returning
    /// `StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace))`. Override to
    /// return `StoragePoll::Pending(fut)` on cold remote/object-storage misses.
    fn poll_read_at(&self, off: u64, buf: &mut [u8]) -> StoragePoll<ReadCompletion> {
        StoragePoll::Ready(self.read_at(off, buf).map(|()| ReadCompletion::FilledInPlace))
    }

    /// Atomic durable commit of sorted, non-overlapping `(byte_offset, data)`
    /// runs triggered on `NVMe Flush` or VMM overlay spill.
    fn commit_batch(&mut self, runs: &[(u64, &[u8])]) -> std::io::Result<()>;

    /// Non-blocking batch commit: defaults to [`Self::commit_batch`]. Override
    /// to return `StoragePoll::Pending(fut)` when flushing segments asynchronously.
    fn poll_commit_batch(&mut self, runs: &[(u64, &[u8])]) -> StoragePoll<()> {
        StoragePoll::Ready(self.commit_batch(runs))
    }

    /// Current durable checkpoint token (`0` I/O, `0` heap allocations).
    fn durable_token(&self) -> Self::SnapshotToken;

    /// Fast in-place rewind to an earlier durable checkpoint token (used by
    /// `WarmVm::reset_to_template` / failed-turn transactional rollback).
    fn rewind_to_token(&mut self, token: &[u8]) -> std::io::Result<()>;
}

/// Object-safe internal wrapper around [`NvmeBlockBackend`] writing tokens into
/// [`SnapshotTokenBuf`] with zero heap allocation for `<= 64`-byte tokens.
pub(crate) trait ErasedNvmeBackend: Send {
    fn size(&self) -> u64;
    fn read_only(&self) -> bool;
    fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()>;
    fn poll_read_at(&self, off: u64, buf: &mut [u8]) -> StoragePoll<ReadCompletion>;
    fn commit_batch(&mut self, runs: &[(u64, &[u8])]) -> std::io::Result<()>;
    fn poll_commit_batch(&mut self, runs: &[(u64, &[u8])]) -> StoragePoll<()>;
    fn durable_token_buf(&self) -> SnapshotTokenBuf;
    fn rewind_to_token(&mut self, token: &[u8]) -> std::io::Result<()>;
}

impl<B: NvmeBlockBackend> ErasedNvmeBackend for B {
    #[inline]
    fn size(&self) -> u64 {
        NvmeBlockBackend::size(self)
    }

    #[inline]
    fn read_only(&self) -> bool {
        NvmeBlockBackend::read_only(self)
    }

    #[inline]
    fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
        NvmeBlockBackend::read_at(self, off, buf)
    }

    #[inline]
    fn poll_read_at(&self, off: u64, buf: &mut [u8]) -> StoragePoll<ReadCompletion> {
        NvmeBlockBackend::poll_read_at(self, off, buf)
    }

    #[inline]
    fn commit_batch(&mut self, runs: &[(u64, &[u8])]) -> std::io::Result<()> {
        NvmeBlockBackend::commit_batch(self, runs)
    }

    #[inline]
    fn poll_commit_batch(&mut self, runs: &[(u64, &[u8])]) -> StoragePoll<()> {
        NvmeBlockBackend::poll_commit_batch(self, runs)
    }

    #[inline]
    fn durable_token_buf(&self) -> SnapshotTokenBuf {
        let tok = NvmeBlockBackend::durable_token(self);
        SnapshotTokenBuf::from_slice(tok.as_ref())
    }

    #[inline]
    fn rewind_to_token(&mut self, token: &[u8]) -> std::io::Result<()> {
        NvmeBlockBackend::rewind_to_token(self, token)
    }
}

/// In-flight async NVMe operation yielded out of `NvmeEmulator` when a backend
/// returns [`StoragePoll::Pending`].
pub struct PendingNvmeIo {
    pub qid: usize,
    pub cqid: usize,
    pub sq_head: u16,
    pub cid: u32,
    pub kind: PendingNvmeKind,
}

pub enum PendingNvmeKind {
    /// One or more cold PRP sub-reads belonging to a single NVMe `Read` SQE.
    /// Each entry is `(guest_prp_gpa, len, future)` for sub-ranges that missed;
    /// any sub-ranges that hit synchronously were already copied into `Slot 3`.
    Read {
        total_bytes: u64,
        pending_segments: Vec<(u64, usize, BoxStorageFuture<ReadCompletion>)>,
    },
    /// Async `commit_batch` triggered by `NVMe Flush` (`0x00`) or an overlay
    /// auto-spill on `NVMe Write` (`0x01`).
    Commit {
        is_flush_cmd: bool,
        future: BoxStorageFuture<()>,
        /// Optional trailing write `(off, bytes)` to stage into the cleared
        /// overlay once the async spill commit completes.
        post_spill_write: Option<(u64, Vec<u8>)>,
    },
}

/// Completed result of a [`PendingNvmeIo`] ready to be retired into guest
/// `Slot 3` PRPs and the NVMe Completion Queue via `complete_pending_io`.
pub enum PendingNvmeCompletion {
    Read {
        total_bytes: u64,
        segments: Vec<(u64, usize, std::io::Result<ReadCompletion>)>,
    },
    Commit {
        is_flush_cmd: bool,
        result: std::io::Result<()>,
        post_spill_write: Option<(u64, Vec<u8>)>,
    },
}

impl PendingNvmeIo {
    /// Drive this pending storage I/O to completion synchronously on the
    /// current thread (used as a transparent fallback by synchronous VMM
    /// entry points like `run_cwasm_once` and sync `serve_request`).
    pub fn block_on(self) -> (PendingNvmeIoMeta, PendingNvmeCompletion) {
        let meta = PendingNvmeIoMeta {
            qid: self.qid,
            cqid: self.cqid,
            sq_head: self.sq_head,
            cid: self.cid,
        };
        let completion = match self.kind {
            PendingNvmeKind::Read {
                total_bytes,
                pending_segments,
            } => {
                let mut out = Vec::with_capacity(pending_segments.len());
                for (gpa, len, fut) in pending_segments {
                    out.push((gpa, len, block_on_future(fut)));
                }
                PendingNvmeCompletion::Read {
                    total_bytes,
                    segments: out,
                }
            }
            PendingNvmeKind::Commit {
                is_flush_cmd,
                future,
                post_spill_write,
            } => PendingNvmeCompletion::Commit {
                is_flush_cmd,
                result: block_on_future(future),
                post_spill_write,
            },
        };
        (meta, completion)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PendingNvmeIoMeta {
    pub qid: usize,
    pub cqid: usize,
    pub sq_head: u16,
    pub cid: u32,
}

/// Minimal zero-dependency `Thread::park`/`unpark` executor for synchronous
/// callers driving a [`BoxStorageFuture`].
pub fn block_on_future<T>(mut fut: Pin<Box<dyn Future<Output = T> + Send + 'static>>) -> T {
    struct ThreadWaker(std::thread::Thread);
    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(val) => return val,
            Poll::Pending => std::thread::park(),
        }
    }
}
