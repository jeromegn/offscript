//! Guest-mode NVMe 1.4 controller emulation for the Ring-0 NVMe driver
//! (`FLAG_RING0_NVME`, `crates/unikernel-nvme`).
//!
//! The device sits at PCI `00:04.0` (QEMU's `1b36:0010`, class `01:08:02`)
//! with a 16 KiB 64-bit BAR0 at [`NVME_BAR0_GPA`]. Configuration space is
//! served on legacy ports `0xCF8`/`0xCFC` and the register file on BAR0 MMIO
//! exits. Commands run synchronously when the guest writes an SQ tail
//! doorbell: the emulator walks PRP1/PRP2/PRP lists in Slot 3 and `pread64`s /
//! `pwrite64`s straight between guest memory and the backing disk (no bounce
//! copy), then posts the completion with the phase tag. `Flush` is
//! `fdatasync`.
//!
//! Host writes into Slot 3 bypass KVM's dirty log, so every page the device
//! writes (read data, completions, identify data) is recorded in a DMA dirty
//! bitmap that `WarmVm` folds into its Slot 3 dirty log.

use anyhow::{Context, Result, bail, ensure};
use offscript_unikernel_abi::{PAGE_SIZE, SLOT3_GPA};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::Path;

/// Default BAR0 guest-physical address (outside every KVM memslot).
pub const NVME_BAR0_GPA: u64 = 0xfe00_0000;
/// BAR0 size: registers + doorbells (`DSTRD = 0`).
pub const NVME_BAR0_SIZE: u64 = 0x4000;
/// PCI location of the emulated controller.
pub const NVME_PCI_DEVICE: u8 = 4;
pub const NVME_VENDOR_ID: u16 = 0x1b36;
pub const NVME_DEVICE_ID: u16 = 0x0010;
/// Mass storage / NVM / NVMe I/O controller.
pub const NVME_CLASS: u32 = 0x01_08_02;
/// `MDTS = 9`: 2^9 * 4 KiB = 2 MiB per command.
pub const NVME_MDTS: u8 = 9;
const MAX_TRANSFER: u64 = (PAGE_SIZE) << NVME_MDTS;
const MAX_QUEUE_ENTRIES: u32 = 1024;
const FUA: u32 = 1 << 30; // Write / Write Zeroes, CDW12
/// `ioctl(BLKGETSIZE64)` = `_IOR(0x12, 114, u64)`.
const BLKGETSIZE64: libc::c_ulong = 0x8008_1272;

// Status codes (SCT 0 unless noted).
const SC_SUCCESS: u16 = 0x00;
const SC_INVALID_OPCODE: u16 = 0x01;
const SC_INVALID_FIELD: u16 = 0x02;
const SC_DATA_TRANSFER_ERROR: u16 = 0x04;
const SC_INTERNAL_ERROR: u16 = 0x06;
const SC_INVALID_NAMESPACE: u16 = 0x0b;
const SC_LBA_OUT_OF_RANGE: u16 = 0x80;
const SCT_CMD_SPECIFIC: u16 = 1 << 8;
const SC_CQ_INVALID: u16 = SCT_CMD_SPECIFIC;
const SC_INVALID_QID: u16 = SCT_CMD_SPECIFIC | 0x01;
const SC_INVALID_QSIZE: u16 = SCT_CMD_SPECIFIC | 0x02;
const SC_READ_ONLY: u16 = SCT_CMD_SPECIFIC | 0x82;

pub use crate::nvme_backend::{
    BoxStorageFuture, INLINE_TOKEN_CAP, NvmeBlockBackend, NvmeOverlayConfig, PendingNvmeCompletion,
    PendingNvmeIo, PendingNvmeIoMeta, PendingNvmeKind, ReadCompletion, SnapshotTokenBuf,
    StoragePoll, StorageRestoreMode, block_on_future,
};
pub use crate::nvme_overlay::{
    NvmeControllerState, NvmeCqState, NvmeDeviceSnapshot, NvmeOverlaySnapshot, NvmeOverlayStats,
    NvmeSqState,
};
use crate::nvme_backend::ErasedNvmeBackend;
use crate::nvme_overlay::{CommitReason, NVME_MAX_QUEUES as MAX_QUEUES, NvmeWriteOverlay};

#[cfg(feature = "async-storage")]
#[path = "nvme_writeback.rs"]
mod writeback;

enum DiskBacking {
    File(File),
    Memory(Vec<u8>),
    Custom { storage: Storage, config: NvmeOverlayConfig },
}

struct Buffer {
    backend: Box<dyn ErasedNvmeBackend>,
    overlay: NvmeWriteOverlay,
}

impl Buffer {
    fn start_commit(&mut self, reason: CommitReason) -> StoragePoll<()> {
        let (poll, runs) = self.overlay.with_commit_runs(|runs| {
            (self.backend.poll_commit_batch(runs), runs.len())
        });
        self.overlay.note_commit(reason, runs, self.overlay.dirty_bytes());
        poll
    }

    fn restore(&mut self, token: Option<&[u8]>, snap: &NvmeOverlaySnapshot) -> std::io::Result<()> {
        // Rewind first: if the backend refuses, unflushed writes survive.
        if let Some(token) = token && self.backend.durable_token_buf().as_slice() != token {
            self.backend.rewind_to_token(token)?;
        }
        self.overlay.load_snapshot(snap);
        Ok(())
    }
}

enum Storage {
    Inline(Buffer),
    #[cfg(feature = "async-storage")]
    Timed(std::sync::Arc<writeback::Writeback>),
}

impl Storage {
    fn read<R>(&self, f: impl FnOnce(&Buffer) -> R) -> R {
        match self {
            Self::Inline(b) => f(b),
            #[cfg(feature = "async-storage")]
            Self::Timed(disk) => disk.read(f),
        }
    }

    fn stage(
        &mut self,
        f: impl FnOnce(&mut Buffer) -> std::io::Result<Option<StagePoll>>,
    ) -> std::io::Result<Option<StagePoll>> {
        match self {
            Self::Inline(b) => f(b),
            #[cfg(feature = "async-storage")]
            Self::Timed(disk) => disk.stage(f),
        }
    }

    fn poll_commit(&mut self, reason: CommitReason) -> StoragePoll<()> {
        match self {
            Self::Inline(b) => {
                if b.overlay.is_empty() {
                    return StoragePoll::Ready(Ok(()));
                }
                let poll = b.start_commit(reason);
                if let StoragePoll::Ready(Ok(())) = poll {
                    b.overlay.clear();
                }
                poll
            }
            #[cfg(feature = "async-storage")]
            Self::Timed(disk) => disk.poll_commit(reason),
        }
    }

    fn restore(&mut self, token: Option<&[u8]>, snap: &NvmeOverlaySnapshot) -> std::io::Result<()> {
        match self {
            Self::Inline(b) => b.restore(token, snap),
            #[cfg(feature = "async-storage")]
            Self::Timed(disk) => disk.restore(token, snap),
        }
    }
}

/// Outcome of staging one write segment into a [`NvmeDisk`].
enum StagePoll {
    /// Written (file / memory) or staged into the overlay.
    Done,
    /// The overlay is being spilled asynchronously; this segment (and the
    /// rest of its command) must be staged once the commit completes.
    SpillPending(BoxStorageFuture<()>),
    /// The segment exceeds `max_unflushed_bytes` on its own and is being
    /// committed directly; the rest of its command follows.
    WriteThroughPending(BoxStorageFuture<()>),
}

/// Backing store of the emulated namespace.
pub struct NvmeDisk {
    backing: DiskBacking,
    size: u64,
    read_only: bool,
}

impl NvmeDisk {
    /// A regular (sparse) image file. A missing file, or one smaller than
    /// `create_size`, is created/extended to `create_size` bytes.
    pub fn open_file(path: impl AsRef<Path>, create_size: Option<u64>) -> Result<Self> {
        let path = path.as_ref();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(create_size.is_some())
            .truncate(false)
            .open(path)
            .with_context(|| format!("open NVMe image {}", path.display()))?;
        let mut len = file.metadata()?.len();
        if let Some(want) = create_size {
            if len < want {
                file.set_len(want).context("extend NVMe image")?;
                len = want;
            }
        }
        Self::from_file(file, len, false)
    }

    /// A raw block device (`/dev/nvme1n1`, `/dev/loop0`, …) or any file:
    /// size from `BLKGETSIZE64` (block devices) or `fstat`.
    pub fn open_raw_device(path: impl AsRef<Path>, read_only: bool) -> Result<Self> {
        let path = path.as_ref();
        let file = OpenOptions::new()
            .read(true)
            .write(!read_only)
            .open(path)
            .with_context(|| format!("open raw NVMe backing {}", path.display()))?;
        let meta = file.metadata()?;
        let len = if std::os::unix::fs::FileTypeExt::is_block_device(&meta.file_type()) {
            let mut bytes: u64 = 0;
            let rc = unsafe { libc::ioctl(file.as_raw_fd(), BLKGETSIZE64 as _, &mut bytes) };
            if rc != 0 {
                return Err(std::io::Error::last_os_error()).context("BLKGETSIZE64");
            }
            bytes
        } else {
            meta.len()
        };
        Self::from_file(file, len, read_only)
    }

    fn from_file(file: File, len: u64, read_only: bool) -> Result<Self> {
        let size = len & !511;
        if size < 1 << 20 {
            bail!("NVMe backing too small ({len} B, need >= 1 MiB)");
        }
        Ok(Self { backing: DiskBacking::File(file), size, read_only })
    }

    /// Zero-filled in-memory namespace.
    pub fn memory(size: u64) -> Self {
        let size = size.max(1 << 20) & !511;
        Self { backing: DiskBacking::Memory(vec![0; size as usize]), size, read_only: false }
    }

    /// Custom pluggable block/database storage backend ([`NvmeBlockBackend`]).
    pub fn from_backend(backend: impl NvmeBlockBackend) -> Result<Self> {
        Self::from_backend_with_config(backend, NvmeOverlayConfig::default())
    }

    /// Custom pluggable block/database storage backend with explicit overlay thresholds.
    pub fn from_backend_with_config(
        backend: impl NvmeBlockBackend,
        config: NvmeOverlayConfig,
    ) -> Result<Self> {
        let raw_len = backend.size();
        let size = raw_len & !511;
        if size < 1 << 20 {
            bail!("NVMe custom backend too small ({raw_len} B, need >= 1 MiB)");
        }
        let read_only = backend.read_only();
        Ok(Self {
            backing: DiskBacking::Custom {
                storage: Storage::Inline(Buffer {
                    backend: Box::new(backend),
                    overlay: NvmeWriteOverlay::new(),
                }),
                config,
            },
            size,
            read_only,
        })
    }

    /// Opt in to age-based writeback on a shared Tokio runtime. Requires
    /// nonblocking backend polls. By default snapshots drain the overlay.
    /// Backends that can reopen the captured token can opt into inline
    /// snapshots via [`Self::set_overlay_config`].
    #[cfg(feature = "async-storage")]
    pub fn from_backend_with_writeback(
        backend: impl NvmeBlockBackend,
        runtime: tokio::runtime::Handle,
        delay: std::time::Duration,
    ) -> Result<Self> {
        ensure!(!delay.is_zero(), "writeback delay must be positive");
        let mut disk = Self::from_backend(backend)?;
        let DiskBacking::Custom { storage: Storage::Inline(b), mut config } = disk.backing else {
            unreachable!()
        };
        config.max_snapshot_overlay_bytes = 0;
        disk.backing = DiskBacking::Custom {
            storage: Storage::Timed(writeback::Writeback::new(b, runtime, delay)),
            config,
        };
        Ok(disk)
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }

    /// In-memory backing contents (`None` for file or custom backings).
    pub fn memory_bytes(&self) -> Option<&[u8]> {
        match &self.backing {
            DiskBacking::Memory(m) => Some(m),
            DiskBacking::File(_) | DiskBacking::Custom { .. } => None,
        }
    }

    /// Current durable checkpoint token of a custom backend (`empty` for file/memory).
    pub fn durable_token(&self) -> SnapshotTokenBuf {
        match &self.backing {
            DiskBacking::Custom { storage, .. } => storage.read(|b| b.backend.durable_token_buf()),
            DiskBacking::File(_) | DiskBacking::Memory(_) => SnapshotTokenBuf::empty(),
        }
    }

    /// Whether the disk can be rewound to a snapshot's durable token (custom
    /// backends only: file and memory backings write in place).
    pub fn supports_rewind(&self) -> bool {
        matches!(self.backing, DiskBacking::Custom { .. })
    }

    /// Overlay thresholds of a custom backend.
    pub fn overlay_config(&self) -> Option<NvmeOverlayConfig> {
        match &self.backing {
            DiskBacking::Custom { config, .. } => Some(*config),
            DiskBacking::File(_) | DiskBacking::Memory(_) => None,
        }
    }

    /// Change the overlay thresholds of a custom backend (applies from the next write).
    /// A nonzero snapshot threshold requires a backend that can reopen the
    /// captured token even after later commits on the original volume.
    pub fn set_overlay_config(&mut self, new: NvmeOverlayConfig) {
        if let DiskBacking::Custom { config, .. } = &mut self.backing {
            *config = new;
        }
    }

    /// Unique unflushed dirty sector bytes held in the VMM overlay.
    pub fn unflushed_bytes(&self) -> usize {
        match &self.backing {
            DiskBacking::Custom { storage, .. } => storage.read(|b| b.overlay.dirty_bytes()),
            DiskBacking::File(_) | DiskBacking::Memory(_) => 0,
        }
    }

    /// Host memory held by overlay pages (`4 KiB` per dirty frame).
    pub fn overlay_resident_bytes(&self) -> usize {
        match &self.backing {
            DiskBacking::Custom { storage, .. } => storage.read(|b| b.overlay.resident_bytes()),
            DiskBacking::File(_) | DiskBacking::Memory(_) => 0,
        }
    }

    /// Overlay counters (all zero for file / memory backings).
    pub fn overlay_stats(&self) -> NvmeOverlayStats {
        match &self.backing {
            DiskBacking::Custom { storage, .. } => storage.read(|b| b.overlay.stats()),
            DiskBacking::File(_) | DiskBacking::Memory(_) => NvmeOverlayStats::default(),
        }
    }

    fn poll_read_at(&self, off: u64, buf: &mut [u8]) -> StoragePoll<ReadCompletion> {
        match &self.backing {
            DiskBacking::File(f) => {
                StoragePoll::Ready(f.read_exact_at(buf, off).map(|()| ReadCompletion::FilledInPlace))
            }
            DiskBacking::Memory(m) => {
                buf.copy_from_slice(&m[off as usize..off as usize + buf.len()]);
                StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace))
            }
            DiskBacking::Custom { storage, .. } => {
                storage.read(|b| b.overlay.poll_read_through(b.backend.as_ref(), off, buf))
            }
        }
    }

    /// Host-side read of the guest-visible namespace (backend + unflushed
    /// overlay), blocking on async backends.
    pub fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
        if off.checked_add(buf.len() as u64).is_none_or(|end| end > self.size) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "NVMe read beyond namespace"));
        }
        match self.poll_read_at(off, buf) {
            StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace)) => Ok(()),
            StoragePoll::Ready(Ok(ReadCompletion::Bytes(b))) => copy_read(buf, &b),
            StoragePoll::Ready(Err(e)) => Err(e),
            StoragePoll::Pending(fut) => match block_on_future(fut)? {
                ReadCompletion::FilledInPlace => Ok(()),
                ReadCompletion::Bytes(b) => copy_read(buf, &b),
            },
        }
    }

    /// Write one segment: in place for file / memory backings; for custom
    /// backends, stage into the overlay, spilling it first (or committing
    /// this segment directly) so overlay memory never exceeds
    /// `max_unflushed_bytes`.
    fn stage_write(&mut self, off: u64, buf: &[u8]) -> std::io::Result<StagePoll> {
        match &mut self.backing {
            DiskBacking::File(f) => {
                f.write_all_at(buf, off)?;
                Ok(StagePoll::Done)
            }
            DiskBacking::Memory(m) => {
                m[off as usize..off as usize + buf.len()].copy_from_slice(buf);
                Ok(StagePoll::Done)
            }
            DiskBacking::Custom { storage, config } => {
                let cap = config.max_unflushed_bytes;
                let stage = |b: &mut Buffer| {
                    if b.overlay.fits_after_stage(off, buf.len(), cap) {
                        return b.overlay.stage(off, buf).map(|()| Some(StagePoll::Done));
                    }
                    if !b.overlay.is_empty() {
                        return Ok(None);
                    }
                    b.overlay.note_commit(CommitReason::WriteThrough, 1, buf.len());
                    match b.backend.poll_commit_batch(&[(off, buf)]) {
                        StoragePoll::Ready(r) => r.map(|()| Some(StagePoll::Done)),
                        StoragePoll::Pending(fut) => Ok(Some(StagePoll::WriteThroughPending(fut))),
                    }
                };
                if let Some(outcome) = storage.stage(stage)? {
                    return Ok(outcome);
                }
                match storage.poll_commit(CommitReason::Spill) {
                    StoragePoll::Ready(r) => {
                        r?;
                        Ok(storage.stage(stage)?.expect("empty overlay after spill"))
                    }
                    StoragePoll::Pending(fut) => Ok(StagePoll::SpillPending(fut)),
                }
            }
        }
    }

    /// Retire an asynchronous commit issued by [`Self::stage_write`] or a
    /// flush: on success the overlay content it covered is durable and
    /// dropped; on failure it stays staged for the next flush. Timed storage
    /// retires its own sectors under the commit lock.
    fn finish_commit(&mut self, ok: bool) {
        if let DiskBacking::Custom { storage: Storage::Inline(b), .. } = &mut self.backing
            && ok
        {
            b.overlay.clear();
        }
    }

    fn write_at(&mut self, off: u64, buf: &[u8]) -> std::io::Result<()> {
        match self.stage_write(off, buf)? {
            StagePoll::Done => Ok(()),
            StagePoll::SpillPending(fut) => {
                let r = block_on_future(fut);
                self.finish_commit(r.is_ok());
                r?;
                // The overlay is empty now: this stages or writes through.
                self.write_at(off, buf)
            }
            StagePoll::WriteThroughPending(fut) => block_on_future(fut),
        }
    }

    fn zero(&mut self, mut off: u64, mut len: u64) -> std::io::Result<()> {
        static ZEROS: [u8; 64 << 10] = [0; 64 << 10];
        while len > 0 {
            let n = len.min(ZEROS.len() as u64) as usize;
            self.write_at(off, &ZEROS[..n])?;
            off += n as u64;
            len -= n as u64;
        }
        Ok(())
    }

    /// Commit every staged write. With nothing staged a custom backend sees
    /// no call at all (its durable token is already current).
    fn poll_commit_overlay(&mut self, reason: CommitReason) -> StoragePoll<()> {
        match &mut self.backing {
            DiskBacking::File(f) => StoragePoll::Ready(f.sync_data()),
            DiskBacking::Memory(_) => StoragePoll::Ready(Ok(())),
            DiskBacking::Custom { storage, .. } => storage.poll_commit(reason),
        }
    }

    fn poll_flush(&mut self) -> StoragePoll<()> {
        self.poll_commit_overlay(CommitReason::Flush)
    }

    fn commit_overlay_blocking(&mut self, reason: CommitReason) -> std::io::Result<()> {
        match self.poll_commit_overlay(reason) {
            StoragePoll::Ready(r) => r,
            StoragePoll::Pending(fut) => {
                let r = block_on_future(fut);
                self.finish_commit(r.is_ok());
                r
            }
        }
    }

    /// `fdatasync` (file backings) or synchronous `commit_batch` (custom backings).
    pub fn flush(&mut self) -> std::io::Result<()> {
        self.commit_overlay_blocking(CommitReason::Flush)
    }

    /// Start a final flush on a blocking worker (file sync may block). The
    /// returned future owns the disk until a remote commit resolves. Return
    /// the disk on failure too, with every uncommitted sector still staged.
    pub fn begin_final_flush(mut self) -> impl std::future::Future<Output = (Self, std::io::Result<()>)> {
        let poll = self.poll_flush();
        async move {
            let result = match poll {
                StoragePoll::Ready(result) => result,
                StoragePoll::Pending(future) => {
                    let result = future.await;
                    self.finish_commit(result.is_ok());
                    result
                }
            };
            (self, result)
        }
    }

    /// Durable token + unflushed overlay for a snapshot. A custom backend's
    /// overlay larger than `max_snapshot_overlay_bytes` is committed first
    /// (the snapshot then carries only the fresh token); smaller ones ride
    /// inline with `0` backend calls.
    fn capture_state(&mut self) -> std::io::Result<(SnapshotTokenBuf, NvmeOverlaySnapshot)> {
        let DiskBacking::Custom { storage, config } = &mut self.backing else {
            return Ok((SnapshotTokenBuf::empty(), NvmeOverlaySnapshot::default()));
        };
        let limit = config.max_snapshot_overlay_bytes;
        let inline = match storage {
            Storage::Inline(b) => (b.overlay.dirty_bytes() <= limit)
                .then(|| (b.backend.durable_token_buf(), b.overlay.snapshot())),
            #[cfg(feature = "async-storage")]
            Storage::Timed(disk) => disk.try_snapshot(limit)?,
        };
        if let Some(pair) = inline {
            return Ok(pair);
        }
        // Includes a timer that was already committing at capture time.
        self.commit_overlay_blocking(CommitReason::Snapshot)?;
        Ok((self.durable_token(), NvmeOverlaySnapshot::default()))
    }

    /// Stage a snapshot's unflushed sectors: into the overlay of a custom
    /// backend, or written in place for file / memory backings.
    fn load_overlay(&mut self, snap: &NvmeOverlaySnapshot) -> std::io::Result<()> {
        if let DiskBacking::Custom { storage, .. } = &mut self.backing {
            return storage.restore(None, snap);
        }
        snap.for_each_run(|off, bytes| self.write_at(off, bytes))
    }

    /// Discard unflushed writes, rewind the backend to `token` (skipped when
    /// it is already there) and re-stage `overlay_snap`.
    fn rewind(&mut self, token: &[u8], overlay_snap: &NvmeOverlaySnapshot) -> std::io::Result<()> {
        let DiskBacking::Custom { storage, .. } = &mut self.backing else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "NVMe file/memory backings cannot rewind to a snapshot token",
            ));
        };
        storage.restore(Some(token), overlay_snap)
    }
}

fn copy_read(buf: &mut [u8], bytes: &[u8]) -> std::io::Result<()> {
    if bytes.len() != buf.len() {
        return Err(std::io::Error::other(format!(
            "NVMe backend returned {} bytes for a {}-byte read",
            bytes.len(),
            buf.len()
        )));
    }
    buf.copy_from_slice(bytes);
    Ok(())
}

/// Slot 3 (guest RAM) window the device may DMA into.
pub struct GuestRam {
    base: *mut u8,
    len: usize,
}

impl GuestRam {
    /// # Safety
    /// `base..base+len` must be the live host mapping of Slot 3 and the vCPU
    /// must not be running (KVM exits are synchronous).
    pub unsafe fn slot3(base: *mut u8, len: usize) -> Self {
        Self { base, len }
    }

    fn range(&self, gpa: u64, len: usize) -> Option<usize> {
        let off = gpa.checked_sub(SLOT3_GPA)? as usize;
        (off.checked_add(len)? <= self.len).then_some(off)
    }

    fn slice(&self, gpa: u64, len: usize) -> Option<&mut [u8]> {
        let off = self.range(gpa, len)?;
        Some(unsafe { std::slice::from_raw_parts_mut(self.base.add(off), len) })
    }

    fn read_u64(&self, gpa: u64) -> Option<u64> {
        Some(u64::from_le_bytes(self.slice(gpa, 8)?.try_into().unwrap()))
    }
}

/// Emulator counters.
#[derive(Clone, Copy, Debug, Default)]
pub struct NvmeEmuStats {
    pub pio_exits: u64,
    pub mmio_exits: u64,
    pub doorbells: u64,
    pub admin_commands: u64,
    pub io_commands: u64,
    pub reads: u64,
    pub writes: u64,
    pub flushes: u64,
    pub bytes_read: u64,
    pub bytes_written: u64,
    pub errors: u64,
    /// I/O SQ tail doorbells (each one MMIO exit; a pipelined guest rings
    /// one for up to 32 commands).
    pub io_sq_doorbells: u64,
    /// Async cold reads that carried more than one SQE ([`PendingNvmeIo`]
    /// with commands folded in behind the first miss), those extra
    /// commands, and the largest batch.
    pub read_batches: u64,
    pub batched_read_cmds: u64,
    pub max_read_batch: u32,
}

/// Commands folded into one async cold read (the guest driver's `QD`).
pub const MAX_READ_BATCH: usize = 32;

/// One Read SQE retired by a batched [`PendingNvmeIo`]: its pending segments
/// are the next `pending` entries of the combined segment list.
#[derive(Clone, Copy)]
struct BatchedRead {
    qid: usize,
    cqid: usize,
    sq_head: u16,
    cid: u32,
    bytes: u64,
    pending: usize,
    /// Status decided at submission (`SC_SUCCESS` unless validation failed).
    status: u16,
}

#[derive(Clone, Copy, Default)]
struct Sq {
    base: u64,
    size: u32,
    head: u32,
    tail: u32,
    cqid: u16,
}

#[derive(Clone, Copy, Default)]
struct Cq {
    base: u64,
    size: u32,
    head: u32,
    tail: u32,
    phase: bool,
}

/// NVMe 1.4 controller emulation (one namespace, NSID 1).
pub struct NvmeEmulator {
    disk: NvmeDisk,
    lba_shift: u32,
    serial: [u8; 20],
    // PCI configuration space.
    cf8: u32,
    command: u16,
    bar0: u64,
    bar0_sizing: [bool; 2],
    // Controller registers.
    cc: u32,
    csts: u32,
    aqa: u32,
    asq: u64,
    acq: u64,
    intms: u32,
    sqs: [Option<Sq>; MAX_QUEUES],
    cqs: [Option<Cq>; MAX_QUEUES],
    dma_dirty: Vec<u64>,
    dma_dirty_any: bool,
    pending_io: Option<PendingNvmeIo>,
    // A write may yield to spill the old overlay before staging its tail.
    // Wait for a second durability barrier before completing an FUA write.
    fua_after_spill: bool,
    /// Commands retired by the in-flight batched cold read (empty unless
    /// more than one SQE was folded into it; capacity ≤ `MAX_READ_BATCH`).
    read_batch: Vec<BatchedRead>,
    /// Read SQEs one cold read may carry (`1` = one command per pending I/O).
    max_read_batch: usize,
    stats: NvmeEmuStats,
}

impl NvmeEmulator {
    /// 512-byte LBAs.
    pub fn new(disk: NvmeDisk) -> Self {
        Self::with_lba_size(disk, 512)
    }

    /// `lba_size` is 512 or 4096.
    pub fn with_lba_size(disk: NvmeDisk, lba_size: u32) -> Self {
        let lba_shift = if lba_size == 4096 && disk.size % 4096 == 0 { 12 } else { 9 };
        let mut serial = [b' '; 20];
        serial[..8].copy_from_slice(b"OFFSNVME");
        Self {
            disk,
            lba_shift,
            serial,
            cf8: 0,
            command: 0,
            bar0: NVME_BAR0_GPA,
            bar0_sizing: [false; 2],
            cc: 0,
            csts: 0,
            aqa: 0,
            asq: 0,
            acq: 0,
            intms: 0,
            sqs: [None; MAX_QUEUES],
            cqs: [None; MAX_QUEUES],
            dma_dirty: Vec::new(),
            dma_dirty_any: false,
            pending_io: None,
            fua_after_spill: false,
            read_batch: Vec::new(),
            max_read_batch: 1,
            stats: NvmeEmuStats::default(),
        }
    }

    pub fn disk(&self) -> &NvmeDisk {
        &self.disk
    }

    pub fn disk_mut(&mut self) -> &mut NvmeDisk {
        &mut self.disk
    }

    pub fn into_disk(self) -> NvmeDisk {
        self.disk
    }

    /// Let one async cold read carry up to `n` Read SQEs (clamped to
    /// `1..=`[`MAX_READ_BATCH`]). When a Read misses, the Reads queued behind
    /// it on the same SQ are polled too and every miss rides in the same
    /// [`PendingNvmeIo`], so its awaiter (`async_storage::drive_pending_io`,
    /// [`block_on_pending_io`]) fetches them concurrently: one backend round
    /// trip for a whole `QD = 32` batch. CQEs are posted in submission order
    /// once all of them land. The default `1` keeps one command per pending
    /// I/O (later misses chain as separate yields).
    pub fn set_max_read_batch(&mut self, n: usize) {
        self.max_read_batch = n.clamp(1, MAX_READ_BATCH);
    }

    pub fn max_read_batch(&self) -> usize {
        self.max_read_batch
    }

    /// Builder form of [`Self::set_max_read_batch`].
    pub fn with_max_read_batch(mut self, n: usize) -> Self {
        self.set_max_read_batch(n);
        self
    }

    pub fn stats(&self) -> NvmeEmuStats {
        self.stats
    }

    pub fn lba_size(&self) -> u32 {
        1 << self.lba_shift
    }

    /// Current BAR0 base (guest-programmed, default [`NVME_BAR0_GPA`]).
    pub fn bar0(&self) -> u64 {
        self.bar0
    }

    /// The device holds no in-flight work (every submitted command has
    /// completed), so the VM can be snapshotted, migrated or torn down and
    /// the backing disk is consistent with the guest's view up to its last
    /// `Flush`. Commands complete synchronously on the doorbell exit, so this
    /// only fails if the guest left SQ entries behind a full CQ.
    pub fn quiesce_check(&self) -> Result<()> {
        if self.pending_io.is_some() || !self.read_batch.is_empty() {
            bail!("NVMe controller has an async storage operation in flight");
        }
        for (qid, sq) in self.sqs.iter().enumerate() {
            if let Some(sq) = sq {
                if sq.head != sq.tail {
                    bail!("NVMe SQ{qid} has {} pending entries", (sq.tail + sq.size - sq.head) % sq.size);
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Snapshots

    /// PCI config space, controller registers and every queue ring.
    pub fn controller_state(&self) -> NvmeControllerState {
        NvmeControllerState {
            lba_shift: self.lba_shift,
            serial: self.serial,
            cf8: self.cf8,
            command: self.command,
            bar0: self.bar0,
            bar0_sizing: self.bar0_sizing,
            cc: self.cc,
            csts: self.csts,
            aqa: self.aqa,
            asq: self.asq,
            acq: self.acq,
            intms: self.intms,
            sqs: self.sqs.map(|q| {
                q.map(|q| NvmeSqState { base: q.base, size: q.size, head: q.head, tail: q.tail, cqid: q.cqid })
            }),
            cqs: self.cqs.map(|q| {
                q.map(|q| NvmeCqState { base: q.base, size: q.size, head: q.head, tail: q.tail, phase: q.phase })
            }),
        }
    }

    fn apply_controller_state(&mut self, st: &NvmeControllerState) {
        // Queue state is replaced: commands of an abandoned batch are gone.
        self.read_batch.clear();
        self.lba_shift = st.lba_shift;
        self.serial = st.serial;
        self.cf8 = st.cf8;
        self.command = st.command;
        self.bar0 = st.bar0;
        self.bar0_sizing = st.bar0_sizing;
        self.cc = st.cc;
        self.csts = st.csts;
        self.aqa = st.aqa;
        self.asq = st.asq;
        self.acq = st.acq;
        self.intms = st.intms;
        self.sqs = st.sqs.map(|q| {
            q.map(|q| Sq { base: q.base, size: q.size, head: q.head, tail: q.tail, cqid: q.cqid })
        });
        self.cqs = st.cqs.map(|q| {
            q.map(|q| Cq { base: q.base, size: q.size, head: q.head, tail: q.tail, phase: q.phase })
        });
    }

    fn check_snapshot_fits(disk: &NvmeDisk, snap: &NvmeDeviceSnapshot) -> Result<()> {
        snap.controller.validate()?;
        ensure!(
            disk.size == snap.disk_size,
            "NVMe snapshot is for a {} B namespace, disk has {} B",
            snap.disk_size,
            disk.size
        );
        ensure!(
            snap.controller.lba_shift == 9 || disk.size % 4096 == 0,
            "NVMe snapshot uses 4 KiB LBAs on a disk that is not 4 KiB aligned"
        );
        Ok(())
    }

    /// Checkpoint the quiesced controller and its disk for an `L1`/`L2`
    /// layer. A custom backend's unflushed overlay rides inline when it is
    /// at most `max_snapshot_overlay_bytes` (`0` backend calls), and is
    /// committed first otherwise (the snapshot then carries only the token).
    pub fn capture_snapshot(&mut self) -> Result<NvmeDeviceSnapshot> {
        self.quiesce_check()?;
        let (durable_token, unflushed_overlay) =
            self.disk.capture_state().context("committing NVMe overlay for snapshot")?;
        Ok(NvmeDeviceSnapshot {
            controller: self.controller_state(),
            disk_size: self.disk.size,
            durable_token,
            unflushed_overlay,
        })
    }

    /// Rebuild a controller from `snap` on `disk`, which the caller opened at
    /// `snap.durable_token` (resumed or CoW-forked). Queue pointers and phase
    /// tags are restored exactly, so a guest resumed from the same layer keeps
    /// using its queues; the snapshot's unflushed sectors are re-staged.
    pub fn restore_from_snapshot(disk: NvmeDisk, snap: &NvmeDeviceSnapshot) -> Result<Self> {
        Self::check_snapshot_fits(&disk, snap)?;
        let mut emu = Self::with_lba_size(disk, 1 << snap.controller.lba_shift);
        emu.apply_controller_state(&snap.controller);
        emu.disk.load_overlay(&snap.unflushed_overlay).context("staging NVMe snapshot overlay")?;
        Ok(emu)
    }

    /// In-place rollback to `snap` (`WarmVm::reset_to_template`): drop
    /// unflushed writes, rewind the backend to `snap.durable_token` (no call
    /// when it is already there), re-stage the snapshot's overlay and restore
    /// the controller registers. Needs a custom backend.
    pub fn rewind_to_snapshot(&mut self, snap: &NvmeDeviceSnapshot) -> Result<()> {
        ensure!(self.pending_io.is_none(), "cannot rewind NVMe with an async storage operation in flight");
        Self::check_snapshot_fits(&self.disk, snap)?;
        self.disk
            .rewind(snap.durable_token.as_slice(), &snap.unflushed_overlay)
            .context("rewinding NVMe storage backend")?;
        self.apply_controller_state(&snap.controller);
        Ok(())
    }

    /// OR the Slot 3 pages written by device DMA since the last call into a
    /// KVM-format dirty bitmap (bit `n` = Slot 3 page `n`) and clear them.
    pub fn take_dma_dirty_into(&mut self, bitmap: &mut [u64]) {
        if !self.dma_dirty_any {
            return;
        }
        for (dst, src) in bitmap.iter_mut().zip(self.dma_dirty.iter_mut()) {
            *dst |= *src;
            *src = 0;
        }
        self.dma_dirty_any = false;
    }

    fn mark_dirty(&mut self, gpa: u64, len: usize) {
        if len == 0 {
            return;
        }
        let first = ((gpa - SLOT3_GPA) / PAGE_SIZE) as usize;
        let last = ((gpa - SLOT3_GPA + len as u64 - 1) / PAGE_SIZE) as usize;
        if self.dma_dirty.len() <= last / 64 {
            self.dma_dirty.resize(last / 64 + 1, 0);
        }
        for p in first..=last {
            self.dma_dirty[p / 64] |= 1 << (p % 64);
        }
        self.dma_dirty_any = true;
    }

    // ------------------------------------------------------------------
    // Exits

    /// Port I/O write. Returns `false` for ports outside `0xCF8..=0xCFF`.
    pub fn pio_out(&mut self, port: u16, data: &[u8]) -> bool {
        self.stats.pio_exits += 1;
        match port {
            0xcf8 if data.len() == 4 => self.cf8 = u32::from_le_bytes(data.try_into().unwrap()),
            0xcfc..=0xcff => {
                if let Some(reg) = self.selected_reg() {
                    let shift = (port as u32 - 0xcfc) * 8;
                    let mut v = self.cfg_read(reg);
                    for (i, &b) in data.iter().enumerate() {
                        let s = shift + i as u32 * 8;
                        if s < 32 {
                            v = (v & !(0xff << s)) | (u32::from(b) << s);
                        }
                    }
                    let mask = match data.len() {
                        1 => 0xffu32 << shift,
                        2 => 0xffffu32 << shift,
                        _ => !0,
                    };
                    self.cfg_write(reg, v, mask);
                }
            }
            0xcf8..=0xcfb => {}
            _ => return false,
        }
        true
    }

    /// Port I/O read. Returns `false` for ports outside `0xCF8..=0xCFF`.
    pub fn pio_in(&mut self, port: u16, data: &mut [u8]) -> bool {
        self.stats.pio_exits += 1;
        let v = match port {
            0xcf8 => self.cf8,
            0xcfc..=0xcff => {
                let v = self.selected_reg().map_or(!0, |reg| self.cfg_read(reg));
                v >> ((port as u32 - 0xcfc) * 8)
            }
            0xcf9..=0xcfb => !0,
            _ => return false,
        };
        let bytes = v.to_le_bytes();
        let n = data.len().min(4);
        data[..n].copy_from_slice(&bytes[..n]);
        true
    }

    fn selected_reg(&self) -> Option<u32> {
        let a = self.cf8;
        let (bus, dev, func) = ((a >> 16) & 0xff, (a >> 11) & 0x1f, (a >> 8) & 7);
        (a & 0x8000_0000 != 0 && bus == 0 && dev == u32::from(NVME_PCI_DEVICE) && func == 0)
            .then_some(a & 0xfc)
    }

    fn cfg_read(&self, reg: u32) -> u32 {
        match reg {
            0x00 => u32::from(NVME_VENDOR_ID) | (u32::from(NVME_DEVICE_ID) << 16),
            0x04 => u32::from(self.command),
            0x08 => (NVME_CLASS << 8) | 0x02,
            0x0c => 0,
            0x10 if self.bar0_sizing[0] => (!(NVME_BAR0_SIZE as u32 - 1)) | 0x4,
            0x10 => (self.bar0 as u32 & !0xf) | 0x4,
            0x14 if self.bar0_sizing[1] => !0,
            0x14 => (self.bar0 >> 32) as u32,
            0x2c => u32::from(NVME_VENDOR_ID) | (0x1100 << 16),
            0x3c => 0x0100,
            _ => 0,
        }
    }

    fn cfg_write(&mut self, reg: u32, v: u32, mask: u32) {
        match reg {
            0x04 if mask & 0xffff != 0 => self.command = (v & 0x0547) as u16,
            0x10 => {
                self.bar0_sizing[0] = v == !0;
                if !self.bar0_sizing[0] {
                    self.bar0 = (self.bar0 & !0xffff_ffff) | u64::from(v & !(NVME_BAR0_SIZE as u32 - 1));
                }
            }
            0x14 => {
                self.bar0_sizing[1] = v == !0;
                if !self.bar0_sizing[1] {
                    self.bar0 = (self.bar0 & 0xffff_ffff) | (u64::from(v) << 32);
                }
            }
            _ => {}
        }
    }

    /// BAR0 MMIO read. Returns `false` outside BAR0.
    pub fn mmio_read(&mut self, addr: u64, data: &mut [u8]) -> bool {
        let Some(off) = self.bar_offset(addr) else {
            return false;
        };
        self.stats.mmio_exits += 1;
        let lo = self.reg_read32(off);
        let v = if data.len() == 8 { u64::from(lo) | (u64::from(self.reg_read32(off + 4)) << 32) } else { u64::from(lo) };
        let n = data.len().min(8);
        data[..n].copy_from_slice(&v.to_le_bytes()[..n]);
        true
    }

    /// BAR0 MMIO write (doorbells run commands against `ram`). Returns
    /// `false` outside BAR0.
    pub fn mmio_write(&mut self, addr: u64, data: &[u8], ram: &GuestRam) -> bool {
        let Some(off) = self.bar_offset(addr) else {
            return false;
        };
        self.stats.mmio_exits += 1;
        let mut buf = [0u8; 8];
        let n = data.len().min(8);
        buf[..n].copy_from_slice(&data[..n]);
        let v = u64::from_le_bytes(buf);
        if n == 8 {
            self.reg_write32(off, v as u32, ram);
            self.reg_write32(off + 4, (v >> 32) as u32, ram);
        } else {
            self.reg_write32(off, v as u32, ram);
        }
        true
    }

    fn bar_offset(&self, addr: u64) -> Option<u64> {
        let off = addr.checked_sub(self.bar0)?;
        (off < NVME_BAR0_SIZE).then_some(off)
    }

    fn cap(&self) -> u64 {
        // MQES = 1023, CQR, TO = 10 s, DSTRD = 0, CSS = NVM, MPSMIN = MPSMAX = 4 KiB.
        u64::from(MAX_QUEUE_ENTRIES - 1) | (1 << 16) | (20 << 24) | (1 << 37)
    }

    fn reg_read32(&self, off: u64) -> u32 {
        match off {
            0x00 => self.cap() as u32,
            0x04 => (self.cap() >> 32) as u32,
            0x08 => 0x0001_0400,
            0x0c | 0x10 => self.intms,
            0x14 => self.cc,
            0x1c => self.csts,
            0x24 => self.aqa,
            0x28 => self.asq as u32,
            0x2c => (self.asq >> 32) as u32,
            0x30 => self.acq as u32,
            0x34 => (self.acq >> 32) as u32,
            _ => 0,
        }
    }

    fn reg_write32(&mut self, off: u64, v: u32, ram: &GuestRam) {
        match off {
            0x0c => self.intms |= v,
            0x10 => self.intms &= !v,
            0x14 => self.write_cc(v),
            0x24 => self.aqa = v & 0x0fff_0fff,
            0x28 => self.asq = (self.asq & !0xffff_ffff) | u64::from(v & !0xfff),
            0x2c => self.asq = (self.asq & 0xffff_ffff) | (u64::from(v) << 32),
            0x30 => self.acq = (self.acq & !0xffff_ffff) | u64::from(v & !0xfff),
            0x34 => self.acq = (self.acq & 0xffff_ffff) | (u64::from(v) << 32),
            0x1000..0x4000 if off % 4 == 0 => {
                let idx = ((off - 0x1000) / 4) as usize;
                let qid = idx / 2;
                if self.csts & 1 == 0 || qid >= MAX_QUEUES {
                    return;
                }
                self.stats.doorbells += 1;
                if idx % 2 == 0 {
                    self.stats.io_sq_doorbells += u64::from(qid != 0);
                    if let Some(sq) = self.sqs[qid].as_mut() {
                        if v < sq.size {
                            sq.tail = v;
                        }
                    }
                    self.process_sq(qid, ram);
                } else {
                    let Some(cq) = self.cqs[qid].as_mut() else { return };
                    if v < cq.size {
                        cq.head = v;
                    }
                    // A full CQ may have stalled SQs feeding it.
                    for sqid in 0..MAX_QUEUES {
                        if self.sqs[sqid].is_some_and(|s| usize::from(s.cqid) == qid) {
                            self.process_sq(sqid, ram);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // CC.SHN is a register write. Its completion updates CSTS, no CQE.
    const SHUTDOWN_QID: usize = MAX_QUEUES;

    fn finish_shutdown(&mut self, result: std::io::Result<()>) {
        self.csts &= !(3 << 2);
        match result {
            Ok(()) => self.csts |= 2 << 2, // SHST complete
            Err(_) => {
                self.stats.errors += 1;
                self.csts |= 1 << 1; // CFS, never report a successful shutdown
            }
        }
    }

    fn write_cc(&mut self, v: u32) {
        let was = self.cc & 1 != 0;
        self.cc = v;
        if v & 1 != 0 && !was {
            let sqs = (self.aqa & 0xfff) + 1;
            let cqs = ((self.aqa >> 16) & 0xfff) + 1;
            // IOSQES = 6 (64 B), IOCQES = 4 (16 B), MPS = 0, CSS = NVM.
            if sqs < 2 || cqs < 2 || self.asq == 0 || self.acq == 0 || (v >> 7) & 0xf != 0 {
                self.csts = 1 << 1; // CFS
                return;
            }
            self.sqs = [None; MAX_QUEUES];
            self.cqs = [None; MAX_QUEUES];
            self.sqs[0] = Some(Sq { base: self.asq, size: sqs, cqid: 0, ..Sq::default() });
            self.cqs[0] = Some(Cq { base: self.acq, size: cqs, phase: true, ..Cq::default() });
            self.csts = 1;
        } else if v & 1 == 0 && was {
            self.sqs = [None; MAX_QUEUES];
            self.cqs = [None; MAX_QUEUES];
            self.read_batch.clear();
            self.csts = 0;
        }
        if (v >> 14) & 3 != 0 {
            match self.disk.poll_flush() {
                StoragePoll::Ready(result) => self.finish_shutdown(result),
                StoragePoll::Pending(future) => {
                    self.csts = (self.csts & !(3 << 2)) | (1 << 2); // SHST in progress
                    self.pending_io = Some(PendingNvmeIo {
                        qid: Self::SHUTDOWN_QID, cqid: 0, sq_head: 0, cid: 0,
                        kind: PendingNvmeKind::Commit { is_flush_cmd: true, future, post_spill_write: None },
                    });
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Command processing

    fn process_sq(&mut self, qid: usize, ram: &GuestRam) {
        loop {
            if self.pending_io.is_some() {
                return;
            }
            let Some(sq) = self.sqs[qid] else { return };
            if sq.head == sq.tail {
                return;
            }
            let cqid = usize::from(sq.cqid);
            let Some(cq) = self.cqs[cqid] else { return };
            if (cq.tail + 1) % cq.size == cq.head {
                return; // CQ full: resume on the CQ head doorbell.
            }
            let Some(cmd) = fetch_sqe(&sq, ram) else {
                self.csts |= 1 << 1;
                return;
            };
            let head = (sq.head + 1) % sq.size;
            if let Some(s) = self.sqs[qid].as_mut() {
                s.head = head;
            }
            let cid = cmd[0] >> 16;
            let (status, dw0) = if qid == 0 {
                self.stats.admin_commands += 1;
                self.admin(&cmd, ram)
            } else {
                self.stats.io_commands += 1;
                let fua = matches!(cmd[0] as u8, 0x01 | 0x08) && cmd[12] & FUA != 0;
                let Some(mut sc) = self.io_poll(qid, cqid, head as u16, cid, &cmd, ram) else {
                    self.fua_after_spill = fua;
                    return;
                };
                if fua && sc == SC_SUCCESS {
                    let Some(result) = self.poll_barrier(qid, cqid, head as u16, cid) else { return };
                    sc = result;
                }
                (sc, 0)
            };
            if status != SC_SUCCESS {
                self.stats.errors += 1;
            }
            self.post_cqe(cqid, qid as u16, head as u16, cid, status, dw0, ram);
        }
    }

    /// Take an in-flight async storage operation yielded by the last doorbell exit.
    pub fn take_pending_io(&mut self) -> Option<PendingNvmeIo> {
        self.pending_io.take()
    }

    /// Complete an async storage operation previously taken via [`Self::take_pending_io`],
    /// scattering read bytes into `ram` (`Slot 3` PRPs), posting the NVMe CQE,
    /// and draining any subsequent SQ entries queued behind it.
    pub fn complete_pending_io(
        &mut self,
        meta: PendingNvmeIoMeta,
        completion: PendingNvmeCompletion,
        ram: &GuestRam,
    ) {
        let status = match completion {
            PendingNvmeCompletion::Read { segments, .. } if !self.read_batch.is_empty() => {
                self.complete_read_batch(segments, ram);
                self.process_sq(meta.qid, ram);
                return;
            }
            PendingNvmeCompletion::Read {
                total_bytes,
                segments,
            } => {
                let mut ok = true;
                for (gpa, len, res) in segments {
                    ok &= self.retire_read_segment(gpa, len, res, ram);
                }
                if ok {
                    self.stats.reads += 1;
                    self.stats.bytes_read += total_bytes;
                    SC_SUCCESS
                } else {
                    SC_INTERNAL_ERROR
                }
            }
            PendingNvmeCompletion::Commit {
                is_flush_cmd: _,
                result,
                post_spill_write,
            } => {
                self.disk.finish_commit(result.is_ok());
                if meta.qid == Self::SHUTDOWN_QID {
                    self.finish_shutdown(result);
                    return;
                }
                let fua = core::mem::take(&mut self.fua_after_spill);
                if result.is_err()
                    || post_spill_write.is_some_and(|(off, data)| self.disk.write_at(off, &data).is_err())
                {
                    SC_INTERNAL_ERROR
                } else if fua {
                    let Some(sc) = self.poll_barrier(meta.qid, meta.cqid, meta.sq_head, meta.cid) else { return };
                    sc
                } else {
                    SC_SUCCESS
                }
            }
        };
        if status != SC_SUCCESS {
            self.stats.errors += 1;
        }
        self.post_cqe(
            meta.cqid,
            meta.qid as u16,
            meta.sq_head,
            meta.cid,
            status,
            0,
            ram,
        );
        self.process_sq(meta.qid, ram);
    }

    /// Land one completed cold segment in guest RAM (DMA-dirty tracked).
    fn retire_read_segment(
        &mut self,
        gpa: u64,
        len: usize,
        res: std::io::Result<ReadCompletion>,
        ram: &GuestRam,
    ) -> bool {
        match res {
            Ok(ReadCompletion::FilledInPlace) => {
                self.mark_dirty(gpa, len);
                true
            }
            Ok(ReadCompletion::Bytes(bytes)) => match ram.slice(gpa, len) {
                Some(dst) if bytes.len() == len => {
                    dst.copy_from_slice(&bytes);
                    self.mark_dirty(gpa, len);
                    true
                }
                _ => false,
            },
            Err(_) => false,
        }
    }

    /// Retire every SQE of a batched cold read, posting CQEs in submission
    /// order (each command owns the next `pending` combined segments).
    fn complete_read_batch(&mut self, segments: Vec<(u64, usize, std::io::Result<ReadCompletion>)>, ram: &GuestRam) {
        let mut batch = std::mem::take(&mut self.read_batch);
        let mut segs = segments.into_iter();
        for b in &batch {
            let mut ok = b.status == SC_SUCCESS;
            for _ in 0..b.pending {
                ok &= match segs.next() {
                    Some((gpa, len, res)) => self.retire_read_segment(gpa, len, res, ram),
                    None => false,
                };
            }
            let status = if b.status != SC_SUCCESS {
                b.status
            } else if ok {
                self.stats.reads += 1;
                self.stats.bytes_read += b.bytes;
                SC_SUCCESS
            } else {
                SC_INTERNAL_ERROR
            };
            if status != SC_SUCCESS {
                self.stats.errors += 1;
            }
            self.post_cqe(b.cqid, b.qid as u16, b.sq_head, b.cid, status, 0, ram);
        }
        // Keep the (≤ MAX_READ_BATCH) allocation for the next batch.
        batch.clear();
        self.read_batch = batch;
    }

    /// Validate a Read SQE and poll its PRP segments: hits land in guest RAM
    /// now, misses append `(gpa, len, future)` to `pending`. On error the
    /// command's own futures are dropped again. Returns the transfer size.
    fn poll_read_cmd(
        &mut self,
        cmd: &[u32; 16],
        ram: &GuestRam,
        pending: &mut Vec<(u64, usize, BoxStorageFuture<ReadCompletion>)>,
    ) -> Result<u64, u16> {
        if cmd[1] != 1 {
            return Err(SC_INVALID_NAMESPACE);
        }
        let slba = u64::from(cmd[10]) | (u64::from(cmd[11]) << 32);
        let nlb = u64::from(cmd[12] & 0xffff) + 1;
        let blocks = self.disk.size >> self.lba_shift;
        if slba.checked_add(nlb).is_none_or(|end| end > blocks) {
            return Err(SC_LBA_OUT_OF_RANGE);
        }
        let bytes = nlb << self.lba_shift;
        if bytes > MAX_TRANSFER {
            return Err(SC_INVALID_FIELD);
        }
        let mut segs = Vec::with_capacity(4);
        prp_segments(cmd, bytes, ram, &mut segs)?;
        let mark = pending.len();
        let mut pos = slba << self.lba_shift;
        for (gpa, len) in segs {
            let buf = ram.slice(gpa, len).expect("validated PRP");
            // Ok(true) = landed in guest RAM now.
            let res = match self.disk.poll_read_at(pos, buf) {
                StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace)) => Ok(true),
                StoragePoll::Ready(Ok(ReadCompletion::Bytes(b))) if b.len() == len => {
                    buf.copy_from_slice(&b);
                    Ok(true)
                }
                StoragePoll::Ready(_) => Err(SC_INTERNAL_ERROR),
                StoragePoll::Pending(fut) => {
                    pending.push((gpa, len, fut));
                    Ok(false)
                }
            };
            match res {
                Ok(true) => self.mark_dirty(gpa, len),
                Ok(false) => {}
                Err(sc) => {
                    pending.truncate(mark);
                    return Err(sc);
                }
            }
            pos += len as u64;
        }
        Ok(bytes)
    }

    /// After a Read SQE of `qid` missed, fold the Read SQEs queued behind it
    /// (same doorbell) into the same pending I/O so every cold segment is
    /// fetched concurrently: `N` scattered misses cost one backend round trip
    /// instead of `N`. Stops at the first non-Read command, at
    /// [`MAX_READ_BATCH`], or when the CQ could not take every completion.
    /// `first` is the missed command; returns true when anything was folded.
    fn fold_queued_reads(
        &mut self,
        qid: usize,
        first: BatchedRead,
        ram: &GuestRam,
        pending: &mut Vec<(u64, usize, BoxStorageFuture<ReadCompletion>)>,
    ) -> bool {
        let cqid = first.cqid;
        let Some(cq) = self.cqs[cqid] else { return false };
        // CQ slots free after the first command's completion.
        let free = ((cq.head + cq.size - cq.tail - 1) % cq.size).saturating_sub(1) as usize;
        let limit = self.max_read_batch.saturating_sub(1).min(free);
        let mut folded = 0usize;
        while folded < limit {
            let Some(sq) = self.sqs[qid] else { break };
            if sq.head == sq.tail {
                break;
            }
            let Some(cmd) = fetch_sqe(&sq, ram) else { break };
            if cmd[0] as u8 != 0x02 {
                break;
            }
            let head = (sq.head + 1) % sq.size;
            if let Some(s) = self.sqs[qid].as_mut() {
                s.head = head;
            }
            self.stats.io_commands += 1;
            if folded == 0 {
                self.read_batch.clear();
                self.read_batch.push(first);
            }
            let before = pending.len();
            let (status, bytes) = match self.poll_read_cmd(&cmd, ram, pending) {
                Ok(bytes) => (SC_SUCCESS, bytes),
                Err(sc) => (sc, 0),
            };
            self.read_batch.push(BatchedRead {
                qid,
                cqid,
                sq_head: head as u16,
                cid: cmd[0] >> 16,
                bytes,
                pending: pending.len() - before,
                status,
            });
            folded += 1;
        }
        if folded > 0 {
            self.stats.read_batches += 1;
            self.stats.batched_read_cmds += folded as u64;
            self.stats.max_read_batch = self.stats.max_read_batch.max(folded as u32 + 1);
        }
        folded > 0
    }

    #[allow(clippy::too_many_arguments)]
    fn post_cqe(&mut self, cqid: usize, sqid: u16, sq_head: u16, cid: u32, status: u16, dw0: u32, ram: &GuestRam) {
        let Some(cq) = self.cqs[cqid].as_mut() else { return };
        let gpa = cq.base + u64::from(cq.tail) * 16;
        let phase = u32::from(cq.phase);
        cq.tail += 1;
        if cq.tail == cq.size {
            cq.tail = 0;
            cq.phase = !cq.phase;
        }
        let Some(cqe) = ram.slice(gpa, 16) else {
            self.csts |= 1 << 1;
            return;
        };
        cqe[0..4].copy_from_slice(&dw0.to_le_bytes());
        cqe[4..8].fill(0);
        cqe[8..12].copy_from_slice(&(u32::from(sq_head) | (u32::from(sqid) << 16)).to_le_bytes());
        cqe[12..16].copy_from_slice(&((cid & 0xffff) | (phase << 16) | (u32::from(status) << 17)).to_le_bytes());
        self.mark_dirty(gpa, 16);
    }

    fn admin(&mut self, cmd: &[u32; 16], ram: &GuestRam) -> (u16, u32) {
        let opc = cmd[0] as u8;
        let (cdw10, cdw11) = (cmd[10], cmd[11]);
        match opc {
            // Identify
            0x06 => {
                let mut page = [0u8; 4096];
                match cdw10 & 0xff {
                    0 if cmd[1] != 1 => return (SC_INVALID_NAMESPACE, 0),
                    0 => self.identify_ns(&mut page),
                    1 => self.identify_ctrl(&mut page),
                    2 => page[0..4].copy_from_slice(&1u32.to_le_bytes()),
                    _ => return (SC_INVALID_FIELD, 0),
                }
                (self.dma_to_guest(cmd, &page, ram), 0)
            }
            // Create I/O CQ
            0x05 => {
                let qid = (cdw10 & 0xffff) as usize;
                let size = (cdw10 >> 16) + 1;
                if qid == 0 || qid >= MAX_QUEUES || self.cqs[qid].is_some() {
                    return (SC_INVALID_QID, 0);
                }
                if size < 2 || size > MAX_QUEUE_ENTRIES {
                    return (SC_INVALID_QSIZE, 0);
                }
                let base = self.prp1(cmd);
                if cdw11 & 1 == 0 || base & 0xfff != 0 || ram.range(base, size as usize * 16).is_none() {
                    return (SC_INVALID_FIELD, 0);
                }
                self.cqs[qid] = Some(Cq { base, size, phase: true, ..Cq::default() });
                (SC_SUCCESS, 0)
            }
            // Create I/O SQ
            0x01 => {
                let qid = (cdw10 & 0xffff) as usize;
                let size = (cdw10 >> 16) + 1;
                let cqid = (cdw11 >> 16) as u16;
                if qid == 0 || qid >= MAX_QUEUES || self.sqs[qid].is_some() {
                    return (SC_INVALID_QID, 0);
                }
                if size < 2 || size > MAX_QUEUE_ENTRIES {
                    return (SC_INVALID_QSIZE, 0);
                }
                if cqid == 0 || usize::from(cqid) >= MAX_QUEUES || self.cqs[usize::from(cqid)].is_none() {
                    return (SC_CQ_INVALID, 0);
                }
                let base = self.prp1(cmd);
                if cdw11 & 1 == 0 || base & 0xfff != 0 || ram.range(base, size as usize * 64).is_none() {
                    return (SC_INVALID_FIELD, 0);
                }
                self.sqs[qid] = Some(Sq { base, size, cqid, ..Sq::default() });
                (SC_SUCCESS, 0)
            }
            // Delete I/O SQ / CQ
            0x00 | 0x04 => {
                let qid = (cdw10 & 0xffff) as usize;
                if qid == 0 || qid >= MAX_QUEUES {
                    return (SC_INVALID_QID, 0);
                }
                let existed = if opc == 0 { self.sqs[qid].take().is_some() } else { self.cqs[qid].take().is_some() };
                (if existed { SC_SUCCESS } else { SC_INVALID_QID }, 0)
            }
            // Set / Get Features
            0x09 | 0x0a => match cdw10 & 0xff {
                0x07 => {
                    let n = (MAX_QUEUES - 2) as u32;
                    (SC_SUCCESS, n | (n << 16))
                }
                0x06 => (SC_SUCCESS, 1), // volatile write cache enabled
                _ => (SC_SUCCESS, 0),
            },
            _ => (SC_INVALID_OPCODE, 0),
        }
    }

    fn identify_ctrl(&self, p: &mut [u8; 4096]) {
        p[0..2].copy_from_slice(&NVME_VENDOR_ID.to_le_bytes());
        p[2..4].copy_from_slice(&NVME_VENDOR_ID.to_le_bytes());
        p[4..24].copy_from_slice(&self.serial);
        let mut model = [b' '; 40];
        model[..24].copy_from_slice(b"Offscript Emulated NVMe ");
        p[24..64].copy_from_slice(&model);
        p[64..72].copy_from_slice(b"1.0     ");
        p[77] = NVME_MDTS;
        p[78..80].copy_from_slice(&1u16.to_le_bytes()); // CNTLID
        p[80..84].copy_from_slice(&0x0001_0400u32.to_le_bytes());
        p[512] = 0x66; // SQES
        p[513] = 0x44; // CQES
        p[516..520].copy_from_slice(&1u32.to_le_bytes()); // NN
        p[520..522].copy_from_slice(&(1u16 << 3).to_le_bytes()); // ONCS: Write Zeroes
        p[525] = 1; // VWC present
    }

    fn identify_ns(&self, p: &mut [u8; 4096]) {
        let blocks = self.disk.size >> self.lba_shift;
        p[0..8].copy_from_slice(&blocks.to_le_bytes());
        p[8..16].copy_from_slice(&blocks.to_le_bytes());
        p[16..24].copy_from_slice(&blocks.to_le_bytes());
        p[25] = 0; // NLBAF (0-based)
        p[26] = 0; // FLBAS
        p[128..132].copy_from_slice(&(self.lba_shift << 16).to_le_bytes());
    }

    fn prp1(&self, cmd: &[u32; 16]) -> u64 {
        u64::from(cmd[6]) | (u64::from(cmd[7]) << 32)
    }

    fn dma_to_guest(&mut self, cmd: &[u32; 16], data: &[u8], ram: &GuestRam) -> u16 {
        let mut segs = Vec::new();
        if let Err(sc) = prp_segments(cmd, data.len() as u64, ram, &mut segs) {
            return sc;
        }
        let mut off = 0;
        for (gpa, len) in segs {
            let dst = ram.slice(gpa, len).expect("validated PRP");
            dst.copy_from_slice(&data[off..off + len]);
            self.mark_dirty(gpa, len);
            off += len;
        }
        SC_SUCCESS
    }

    // A flush covers the namespace. FUA may persist additional dirty sectors
    // along with the command's own data, but never acknowledges them early.
    fn poll_barrier(&mut self, qid: usize, cqid: usize, sq_head: u16, cid: u32) -> Option<u16> {
        match self.disk.poll_flush() {
            StoragePoll::Ready(Ok(())) => Some(SC_SUCCESS),
            StoragePoll::Ready(Err(_)) => Some(SC_INTERNAL_ERROR),
            StoragePoll::Pending(future) => {
                self.pending_io = Some(PendingNvmeIo {
                    qid, cqid, sq_head, cid,
                    kind: PendingNvmeKind::Commit { is_flush_cmd: true, future, post_spill_write: None },
                });
                None
            }
        }
    }

    fn io_poll(
        &mut self,
        qid: usize,
        cqid: usize,
        sq_head: u16,
        cid: u32,
        cmd: &[u32; 16],
        ram: &GuestRam,
    ) -> Option<u16> {
        let opc = cmd[0] as u8;
        if cmd[1] != 1 {
            return Some(SC_INVALID_NAMESPACE);
        }
        if opc == 0x00 {
            self.stats.flushes += 1;
            return self.poll_barrier(qid, cqid, sq_head, cid);
        }
        if !matches!(opc, 0x01 | 0x02 | 0x08 | 0x09) {
            return Some(SC_INVALID_OPCODE);
        }
        if opc == 0x09 {
            return Some(SC_SUCCESS); // Dataset Management (deallocate hint)
        }
        if opc == 0x02 {
            let mut pending_segments = Vec::new();
            let bytes = match self.poll_read_cmd(cmd, ram, &mut pending_segments) {
                Ok(bytes) => bytes,
                Err(sc) => return Some(sc),
            };
            if pending_segments.is_empty() {
                self.stats.reads += 1;
                self.stats.bytes_read += bytes;
                return Some(SC_SUCCESS);
            }
            let first = BatchedRead { qid, cqid, sq_head, cid, bytes, pending: pending_segments.len(), status: SC_SUCCESS };
            self.fold_queued_reads(qid, first, ram, &mut pending_segments);
            self.pending_io = Some(PendingNvmeIo {
                qid,
                cqid,
                sq_head,
                cid,
                kind: PendingNvmeKind::Read {
                    total_bytes: bytes,
                    pending_segments,
                },
            });
            return None;
        }
        let slba = u64::from(cmd[10]) | (u64::from(cmd[11]) << 32);
        let nlb = u64::from(cmd[12] & 0xffff) + 1;
        let blocks = self.disk.size >> self.lba_shift;
        if slba.checked_add(nlb).is_none_or(|end| end > blocks) {
            return Some(SC_LBA_OUT_OF_RANGE);
        }
        if opc != 0x02 && self.disk.read_only {
            return Some(SC_READ_ONLY);
        }
        let off = slba << self.lba_shift;
        let bytes = nlb << self.lba_shift;
        if opc == 0x08 {
            self.stats.writes += 1;
            return Some(if self.disk.zero(off, bytes).is_ok() {
                SC_SUCCESS
            } else {
                SC_INTERNAL_ERROR
            });
        }
        if bytes > MAX_TRANSFER {
            return Some(SC_INVALID_FIELD);
        }
        let mut segs = Vec::with_capacity(4);
        if let Err(sc) = prp_segments(cmd, bytes, ram, &mut segs) {
            return Some(sc);
        }
        let mut pos = off;
        // Write (0x01): reads returned above.
        {
            let mut spill_fut: Option<BoxStorageFuture<()>> = None;
            let mut post_spill_tail: Vec<u8> = Vec::new();
            let mut post_spill_off: u64 = 0;
            // PRP1 needs only dword alignment. A sector can straddle two
            // non-contiguous pages, but overlay masks cover whole sectors.
            let mut gathered = None;
            if segs.len() > 1 && segs[0].1 % crate::nvme_overlay::OVERLAY_SECTOR_SIZE != 0
                && let DiskBacking::Custom { storage, config } = &mut self.disk.backing
            {
                if storage.read(|b| b.overlay.fits_after_stage(off, bytes as usize, config.max_unflushed_bytes)) {
                    // Copy directly into overlay pages, even across PRP boundaries.
                    let mut parts = segs.into_iter();
                    let mut src: &[u8] = &[];
                    let result = storage.stage(|b| b.overlay.stage_from(off, bytes as usize, |mut dst| {
                        while !dst.is_empty() {
                            if src.is_empty() {
                                let (gpa, len) = parts.next().expect("validated PRP length");
                                src = ram.slice(gpa, len).expect("validated PRP");
                            }
                            let n = dst.len().min(src.len());
                            dst[..n].copy_from_slice(&src[..n]);
                            dst = &mut dst[n..];
                            src = &src[n..];
                        }
                    }).map(|()| Some(StagePoll::Done)));
                    if result.is_err() {
                        return Some(SC_INTERNAL_ERROR);
                    }
                    self.stats.writes += 1;
                    self.stats.bytes_written += bytes;
                    return Some(SC_SUCCESS);
                }
                // A spill or write-through needs one contiguous, sector-aligned
                // command. The controller caps it at MAX_TRANSFER.
                let mut buf = Vec::with_capacity(bytes as usize);
                for (gpa, len) in segs.drain(..) {
                    buf.extend_from_slice(ram.slice(gpa, len).expect("validated PRP"));
                }
                gathered = Some(buf);
            }
            let fragments = segs.into_iter().map(|(gpa, len)| &*ram.slice(gpa, len).expect("validated PRP"));
            for buf in fragments.chain(gathered.as_deref()) {
                let len = buf.len();
                let defer = if spill_fut.is_some() {
                    true
                } else {
                    match self.disk.stage_write(pos, buf) {
                        Ok(StagePoll::Done) => false,
                        // The overlay spill must land first: stage this
                        // segment (and the rest) after it completes.
                        Ok(StagePoll::SpillPending(fut)) => {
                            spill_fut = Some(fut);
                            true
                        }
                        // This segment rides in the commit itself.
                        Ok(StagePoll::WriteThroughPending(fut)) => {
                            spill_fut = Some(fut);
                            false
                        }
                        Err(_) => return Some(SC_INTERNAL_ERROR),
                    }
                };
                if defer {
                    if post_spill_tail.is_empty() {
                        post_spill_off = pos;
                    }
                    post_spill_tail.extend_from_slice(buf);
                }
                pos += len as u64;
            }
            self.stats.writes += 1;
            self.stats.bytes_written += bytes;
            if let Some(future) = spill_fut {
                let post_spill_write =
                    (!post_spill_tail.is_empty()).then_some((post_spill_off, post_spill_tail));
                self.pending_io = Some(PendingNvmeIo {
                    qid,
                    cqid,
                    sq_head,
                    cid,
                    kind: PendingNvmeKind::Commit {
                        is_flush_cmd: false,
                        future,
                        post_spill_write,
                    },
                });
                return None;
            }
            Some(SC_SUCCESS)
        }
    }
}

/// Resolve PRP1/PRP2 (and chained PRP lists) for a `len`-byte transfer into
/// guest-physical `(gpa, len)` runs, merging physically contiguous pages.
fn prp_segments(cmd: &[u32; 16], len: u64, ram: &GuestRam, out: &mut Vec<(u64, usize)>) -> Result<(), u16> {
    let page = PAGE_SIZE;
    let prp1 = u64::from(cmd[6]) | (u64::from(cmd[7]) << 32);
    let prp2 = u64::from(cmd[8]) | (u64::from(cmd[9]) << 32);
    if prp1 & 3 != 0 {
        return Err(SC_INVALID_FIELD);
    }
    let mut push = |gpa: u64, n: u64| -> Result<(), u16> {
        if ram.range(gpa, n as usize).is_none() {
            return Err(SC_DATA_TRANSFER_ERROR);
        }
        match out.last_mut() {
            Some((g, l)) if *g + *l as u64 == gpa => *l += n as usize,
            _ => out.push((gpa, n as usize)),
        }
        Ok(())
    };
    let first = len.min(page - (prp1 & (page - 1)));
    push(prp1, first)?;
    let mut remaining = len - first;
    if remaining == 0 {
        return Ok(());
    }
    if remaining <= page {
        if prp2 & (page - 1) != 0 {
            return Err(SC_INVALID_FIELD);
        }
        return push(prp2, remaining);
    }
    // PRP list: 8-byte entries; the last entry of a full list page chains.
    let mut list = prp2;
    if list & 7 != 0 {
        return Err(SC_INVALID_FIELD);
    }
    while remaining > 0 {
        let slots_in_page = (page - (list & (page - 1))) / 8;
        let pages_left = remaining.div_ceil(page);
        let (data_slots, chain) = if pages_left > slots_in_page { (slots_in_page - 1, true) } else { (pages_left, false) };
        for i in 0..data_slots {
            let entry = ram.read_u64(list + i * 8).ok_or(SC_DATA_TRANSFER_ERROR)?;
            if entry & (page - 1) != 0 {
                return Err(SC_INVALID_FIELD);
            }
            let n = remaining.min(page);
            push(entry, n)?;
            remaining -= n;
        }
        if chain {
            list = ram.read_u64(list + data_slots * 8).ok_or(SC_DATA_TRANSFER_ERROR)?;
            if list & 7 != 0 {
                return Err(SC_INVALID_FIELD);
            }
        }
    }
    Ok(())
}

/// Non-blocking variant of [`service_exit`]: returns `Ok(Some(PendingNvmeIo))`
/// when a doorbell command triggered an async [`StoragePoll::Pending`] storage
/// operation so the multi-tenant scheduler can park the VM off the worker thread.
pub fn service_exit_async(
    nvme: Option<&mut NvmeEmulator>,
    exit: kvm_ioctls::VcpuExit<'_>,
    ram: &GuestRam,
) -> Result<Option<PendingNvmeIo>> {
    use kvm_ioctls::VcpuExit;
    let Some(n) = nvme else {
        bail!("unexpected VcpuExit (no NVMe device attached): {exit:?}");
    };
    let handled = match exit {
        VcpuExit::IoOut(port, data) => n.pio_out(port, data),
        VcpuExit::IoIn(port, data) => n.pio_in(port, data),
        VcpuExit::MmioRead(addr, data) => n.mmio_read(addr, data),
        VcpuExit::MmioWrite(addr, data) => n.mmio_write(addr, data, ram),
        other => bail!("unexpected VcpuExit for NVMe device: {other:?}"),
    };
    if !handled {
        bail!("unexpected PCI/MMIO access outside the NVMe device");
    }
    Ok(n.take_pending_io())
}

/// Route one PCI/MMIO `VcpuExit` to the attached emulator synchronously
/// (blocking on any [`StoragePoll::Pending`] futures inline; the segments of
/// one pending I/O, possibly spanning a whole batch of SQEs, run concurrently).
pub fn service_exit(
    mut nvme: Option<&mut NvmeEmulator>,
    exit: kvm_ioctls::VcpuExit<'_>,
    ram: &GuestRam,
) -> Result<()> {
    let mut pending = service_exit_async(nvme.as_deref_mut(), exit, ram)?;
    while let Some(p) = pending {
        let (meta, comp) = block_on_pending_io(p);
        let n = nvme.as_deref_mut().expect("NVMe attached");
        n.complete_pending_io(meta, comp, ram);
        pending = n.take_pending_io();
    }
    Ok(())
}

/// [`PendingNvmeIo::block_on`] polling every read segment concurrently on
/// the calling thread: the cold reads of a batch cost one backend round trip.
pub fn block_on_pending_io(io: PendingNvmeIo) -> (PendingNvmeIoMeta, PendingNvmeCompletion) {
    use std::task::Poll;
    let PendingNvmeIo { qid, cqid, sq_head, cid, kind } = io;
    let meta = PendingNvmeIoMeta { qid, cqid, sq_head, cid };
    let completion = match kind {
        PendingNvmeKind::Read { total_bytes, pending_segments } if pending_segments.len() > 1 => {
            let segments = block_on_future(Box::pin(async move {
                let mut slots: Vec<_> = pending_segments.into_iter().map(|(g, l, f)| (g, l, Some(f), None)).collect();
                let mut waiting = slots.len();
                std::future::poll_fn(|cx| {
                    for (_, _, fut, out) in slots.iter_mut() {
                        if let Some(f) = fut
                            && let Poll::Ready(r) = f.as_mut().poll(cx)
                        {
                            *out = Some(r);
                            *fut = None;
                            waiting -= 1;
                        }
                    }
                    if waiting == 0 { Poll::Ready(()) } else { Poll::Pending }
                })
                .await;
                slots
                    .into_iter()
                    .map(|(g, l, _, out)| (g, l, out.unwrap_or_else(|| Err(std::io::Error::other("unpolled")))))
                    .collect::<Vec<_>>()
            }));
            PendingNvmeCompletion::Read { total_bytes, segments }
        }
        kind => return PendingNvmeIo { qid, cqid, sq_head, cid, kind }.block_on(),
    };
    (meta, completion)
}

/// The 64-byte submission entry at `sq.head`.
fn fetch_sqe(sq: &Sq, ram: &GuestRam) -> Option<[u32; 16]> {
    let sqe = ram.slice(sq.base + u64::from(sq.head) * 64, 64)?;
    let mut cmd = [0u32; 16];
    for (w, b) in cmd.iter_mut().zip(sqe.chunks_exact(4)) {
        *w = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    }
    Some(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Ram(Vec<u8>);

    impl Ram {
        fn new() -> Self {
            Self(vec![0; 4 << 20])
        }
        fn view(&mut self) -> GuestRam {
            unsafe { GuestRam::slot3(self.0.as_mut_ptr(), self.0.len()) }
        }
        fn at(&mut self, gpa: u64) -> &mut [u8] {
            &mut self.0[(gpa - SLOT3_GPA) as usize..]
        }
    }

    const ASQ: u64 = SLOT3_GPA + 0x10_0000;
    const ACQ: u64 = SLOT3_GPA + 0x10_1000;
    const IOSQ: u64 = SLOT3_GPA + 0x10_2000;
    const IOCQ: u64 = SLOT3_GPA + 0x10_3000;
    const LIST: u64 = SLOT3_GPA + 0x10_4000;
    const DATA: u64 = SLOT3_GPA + 0x20_0000;

    fn w32(e: &mut NvmeEmulator, ram: &mut Ram, off: u64, v: u32) {
        let view = ram.view();
        assert!(e.mmio_write(NVME_BAR0_GPA + off, &v.to_le_bytes(), &view));
    }

    fn submit(e: &mut NvmeEmulator, ram: &mut Ram, qid: usize, slot: u32, cmd: [u32; 16]) -> u16 {
        let (sq, cq) = if qid == 0 { (ASQ, ACQ) } else { (IOSQ, IOCQ) };
        let bytes: Vec<u8> = cmd.iter().flat_map(|w| w.to_le_bytes()).collect();
        ram.at(sq + u64::from(slot) * 64)[..64].copy_from_slice(&bytes);
        w32(e, ram, 0x1000 + qid as u64 * 8, slot + 1);
        let cqe = &ram.at(cq + u64::from(slot) * 16)[..16];
        let dw3 = u32::from_le_bytes(cqe[12..16].try_into().unwrap());
        assert_eq!(dw3 & 0xffff, slot, "cid");
        assert_eq!((dw3 >> 16) & 1, 1, "phase");
        w32(e, ram, 0x1000 + qid as u64 * 8 + 4, slot + 1);
        (dw3 >> 17) as u16
    }

    fn cmd(opc: u8, cid: u32, nsid: u32, prp1: u64, prp2: u64, c10: u32, c11: u32, c12: u32) -> [u32; 16] {
        let mut c = [0u32; 16];
        c[0] = u32::from(opc) | (cid << 16);
        c[1] = nsid;
        c[6] = prp1 as u32;
        c[7] = (prp1 >> 32) as u32;
        c[8] = prp2 as u32;
        c[9] = (prp2 >> 32) as u32;
        c[10] = c10;
        c[11] = c11;
        c[12] = c12;
        c
    }

    #[test]
    fn pci_config_space_and_bar_sizing() {
        let mut e = NvmeEmulator::new(NvmeDisk::memory(8 << 20));
        let addr = |reg: u32| (0x8000_0000u32 | (u32::from(NVME_PCI_DEVICE) << 11) | reg).to_le_bytes();
        let mut d = [0u8; 4];
        assert!(e.pio_out(0xcf8, &addr(0)));
        assert!(e.pio_in(0xcfc, &mut d));
        assert_eq!(u32::from_le_bytes(d), 0x0010_1b36);
        e.pio_out(0xcf8, &addr(0x08));
        e.pio_in(0xcfc, &mut d);
        assert_eq!(u32::from_le_bytes(d) >> 8, NVME_CLASS);
        e.pio_out(0xcf8, &addr(0x10));
        e.pio_out(0xcfc, &(!0u32).to_le_bytes());
        e.pio_in(0xcfc, &mut d);
        assert_eq!(u32::from_le_bytes(d), 0xffff_c004);
        e.pio_out(0xcfc, &0xfe00_0000u32.to_le_bytes());
        e.pio_in(0xcfc, &mut d);
        assert_eq!(u32::from_le_bytes(d), 0xfe00_0004);
        // 16-bit command write at 0xCFC.
        e.pio_out(0xcf8, &addr(0x04));
        e.pio_out(0xcfc, &0x0406u16.to_le_bytes());
        assert_eq!(e.command, 0x0406);
        // Other devices float.
        e.pio_out(0xcf8, &(0x8000_0000u32 | (3 << 11)).to_le_bytes());
        e.pio_in(0xcfc, &mut d);
        assert_eq!(u32::from_le_bytes(d), !0);
        assert!(!e.pio_out(0x0106, &[0; 4]));
    }

    #[test]
    fn admin_io_prp_list_and_dirty_tracking() {
        let mut ram = Ram::new();
        let mut e = NvmeEmulator::new(NvmeDisk::memory(16 << 20));
        w32(&mut e, &mut ram, 0x24, (3 << 16) | 3);
        w32(&mut e, &mut ram, 0x28, ASQ as u32);
        w32(&mut e, &mut ram, 0x30, ACQ as u32);
        w32(&mut e, &mut ram, 0x14, (4 << 20) | (6 << 16) | 1);
        let mut d = [0u8; 4];
        assert!(e.mmio_read(NVME_BAR0_GPA + 0x1c, &mut d));
        assert_eq!(d[0] & 1, 1);
        assert_eq!(submit(&mut e, &mut ram, 0, 0, cmd(0x06, 0, 0, DATA, 0, 1, 0, 0)), 0);
        assert_eq!(ram.at(DATA)[77], NVME_MDTS);
        assert_eq!(submit(&mut e, &mut ram, 0, 1, cmd(0x05, 1, 0, IOCQ, 0, (15 << 16) | 1, 1, 0)), 0);
        assert_eq!(submit(&mut e, &mut ram, 0, 2, cmd(0x01, 2, 0, IOSQ, 0, (15 << 16) | 1, (1 << 16) | 1, 0)), 0);
        let mut bm = vec![0u64; 32];
        e.take_dma_dirty_into(&mut bm);
        assert!(bm.iter().any(|&w| w != 0));
        // 20 KiB write through a PRP list from an offset PRP1, then read back.
        for (i, b) in ram.at(DATA)[..0x8000].iter_mut().enumerate() {
            *b = (i * 7 % 251) as u8;
        }
        let pages = [DATA + 0x1000, DATA + 0x3000, DATA + 0x5000, DATA + 0x7000];
        for (i, p) in pages.iter().enumerate() {
            ram.at(LIST)[i * 8..i * 8 + 8].copy_from_slice(&p.to_le_bytes());
        }
        let prp1 = DATA + 0x800;
        assert_eq!(submit(&mut e, &mut ram, 1, 0, cmd(0x01, 0, 1, prp1, LIST, 8, 0, 31)), 0);
        let disk = e.disk().memory_bytes().unwrap();
        assert_eq!(&disk[8 * 512..8 * 512 + 0x800], &ram.0[0x20_0800..0x20_1000]);
        assert_eq!(&disk[8 * 512 + 0x800..8 * 512 + 0x1800], &ram.0[0x20_1000..0x20_2000]);
        let dst = SLOT3_GPA + 0x30_0000;
        assert_eq!(submit(&mut e, &mut ram, 1, 1, cmd(0x02, 1, 1, dst, dst + 0x1000, 8, 0, 15)), 0);
        assert_eq!(&ram.0[0x30_0000..0x30_0800], &ram.0[0x20_0800..0x20_1000]);
        let mut bm = vec![0u64; 32];
        e.take_dma_dirty_into(&mut bm);
        assert_eq!(bm[0x300 / 64] >> (0x300 % 64) & 3, 3);
        // Errors: bad namespace, out of range.
        assert_eq!(submit(&mut e, &mut ram, 1, 2, cmd(0x02, 2, 2, dst, 0, 0, 0, 0)), SC_INVALID_NAMESPACE);
        assert_eq!(submit(&mut e, &mut ram, 1, 3, cmd(0x02, 3, 1, dst, 0, 32767, 0, 1)), SC_LBA_OUT_OF_RANGE);
        assert_eq!(submit(&mut e, &mut ram, 1, 4, cmd(0x00, 4, 1, 0, 0, 0, 0, 0)), 0);
        e.quiesce_check().unwrap();
        assert_eq!(e.stats().flushes, 1);
    }

    #[test]
    fn file_backing_round_trip() {
        let dir = std::env::temp_dir().join(format!("offscript-nvme-emu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("disk.img");
        let _ = std::fs::remove_file(&path);
        let mut disk = NvmeDisk::open_file(&path, Some(4 << 20)).unwrap();
        assert_eq!(disk.size(), 4 << 20);
        disk.write_at(4096, b"hello").unwrap();
        disk.flush().unwrap();
        drop(disk);
        let disk = NvmeDisk::open_raw_device(&path, true).unwrap();
        let mut b = [0u8; 5];
        disk.read_at(4096, &mut b).unwrap();
        assert_eq!(&b, b"hello");
        assert!(disk.read_only());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ------------------------------------------------------------------
    // Custom backends: sector-masked overlay, spills, snapshots

    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    /// Versioned in-memory backend: every commit is a new LSN with a full
    /// copy (fine for 1 MiB test disks); handles share the version store.
    #[derive(Default)]
    struct Store {
        fail_commit: bool,
        #[cfg(feature = "async-storage")]
        gate: Option<(tokio::sync::oneshot::Sender<()>, tokio::sync::oneshot::Receiver<()>)>,
        versions: HashMap<u64, Arc<Vec<u8>>>,
        next_lsn: u64,
        commits: Vec<Vec<(u64, usize)>>,
        reads: usize,
    }

    struct TestBackend {
        store: Arc<Mutex<Store>>,
        head: u64,
        size: u64,
        async_io: bool,
    }

    impl TestBackend {
        fn new(size: u64, async_io: bool) -> (Self, Arc<Mutex<Store>>) {
            let store = Arc::new(Mutex::new(Store::default()));
            store.lock().unwrap().versions.insert(0, Arc::new(vec![0; size as usize]));
            store.lock().unwrap().next_lsn = 1;
            (Self { store: store.clone(), head: 0, size, async_io }, store)
        }

        fn open(store: &Arc<Mutex<Store>>, token: &[u8], size: u64) -> Self {
            let head = u64::from_le_bytes(token.try_into().unwrap());
            assert!(store.lock().unwrap().versions.contains_key(&head));
            Self { store: store.clone(), head, size, async_io: false }
        }

        fn apply(store: &Mutex<Store>, head: u64, runs: &[(u64, Vec<u8>)]) -> u64 {
            let mut st = store.lock().unwrap();
            for w in runs.windows(2) {
                assert!(w[0].0 + w[0].1.len() as u64 <= w[1].0, "runs sorted + non-overlapping");
            }
            let mut data = (*st.versions[&head]).clone();
            for (off, bytes) in runs {
                data[*off as usize..*off as usize + bytes.len()].copy_from_slice(bytes);
            }
            let lsn = st.next_lsn;
            st.next_lsn += 1;
            st.versions.insert(lsn, Arc::new(data));
            st.commits.push(runs.iter().map(|(o, b)| (*o, b.len())).collect());
            lsn
        }
    }

    impl NvmeBlockBackend for TestBackend {
        type SnapshotToken = [u8; 8];
        fn size(&self) -> u64 {
            self.size
        }
        fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
            let mut st = self.store.lock().unwrap();
            st.reads += 1;
            buf.copy_from_slice(&st.versions[&self.head][off as usize..off as usize + buf.len()]);
            Ok(())
        }
        fn poll_read_at(&self, off: u64, buf: &mut [u8]) -> StoragePoll<ReadCompletion> {
            if !self.async_io {
                return StoragePoll::Ready(NvmeBlockBackend::read_at(self, off, buf).map(|()| ReadCompletion::FilledInPlace));
            }
            let mut out = vec![0u8; buf.len()];
            NvmeBlockBackend::read_at(self, off, &mut out).unwrap();
            StoragePoll::Pending(Box::pin(async move { Ok(ReadCompletion::Bytes(out)) }))
        }
        fn commit_batch(&mut self, runs: &[(u64, &[u8])]) -> std::io::Result<()> {
            if self.store.lock().unwrap().fail_commit {
                return Err(std::io::Error::other("quorum unavailable"));
            }
            let owned: Vec<(u64, Vec<u8>)> = runs.iter().map(|(o, b)| (*o, b.to_vec())).collect();
            self.head = Self::apply(&self.store, self.head, &owned);
            Ok(())
        }
        fn poll_commit_batch(&mut self, runs: &[(u64, &[u8])]) -> StoragePoll<()> {
            if !self.async_io {
                return StoragePoll::Ready(NvmeBlockBackend::commit_batch(self, runs));
            }
            // The LSN is assigned now; the future only models the latency.
            let r = NvmeBlockBackend::commit_batch(self, runs);
            #[cfg(feature = "async-storage")]
            if let Some((start, wait)) = self.store.lock().unwrap().gate.take() {
                return StoragePoll::Pending(Box::pin(async move {
                    start.send(()).unwrap();
                    wait.await.unwrap();
                    r
                }));
            }
            StoragePoll::Pending(Box::pin(async move { r }))
        }
        fn durable_token(&self) -> [u8; 8] {
            self.head.to_le_bytes()
        }
        fn rewind_to_token(&mut self, token: &[u8]) -> std::io::Result<()> {
            let lsn = u64::from_le_bytes(token.try_into().map_err(std::io::Error::other)?);
            if !self.store.lock().unwrap().versions.contains_key(&lsn) {
                return Err(std::io::Error::other("unknown LSN"));
            }
            self.head = lsn;
            Ok(())
        }
    }

    const DISK: u64 = 1 << 20;

    /// Admin + one I/O queue pair (16 entries each) tracking tails and phases
    /// across wrap-arounds, like a guest driver.
    #[derive(Clone, Copy)]
    struct Queues {
        tail: [u32; 2],
        phase: [u32; 2],
    }

    fn bring_up(e: &mut NvmeEmulator, ram: &mut Ram) -> Queues {
        w32(e, ram, 0x24, (15 << 16) | 15);
        w32(e, ram, 0x28, ASQ as u32);
        w32(e, ram, 0x30, ACQ as u32);
        w32(e, ram, 0x14, (4 << 20) | (6 << 16) | 1);
        let mut q = Queues { tail: [0; 2], phase: [1; 2] };
        assert_eq!(q.submit(e, ram, 0, cmd(0x05, 0, 0, IOCQ, 0, (15 << 16) | 1, 1, 0)), 0);
        assert_eq!(q.submit(e, ram, 0, cmd(0x01, 1, 0, IOSQ, 0, (15 << 16) | 1, (1 << 16) | 1, 0)), 0);
        q
    }

    impl Queues {
        /// Ring the SQ doorbell; `None` when the command went async.
        fn ring(&mut self, e: &mut NvmeEmulator, ram: &mut Ram, qid: usize, c: [u32; 16]) -> u32 {
            let (sq, _) = if qid == 0 { (ASQ, ACQ) } else { (IOSQ, IOCQ) };
            let slot = self.tail[qid];
            let bytes: Vec<u8> = c.iter().flat_map(|w| w.to_le_bytes()).collect();
            ram.at(sq + u64::from(slot) * 64)[..64].copy_from_slice(&bytes);
            self.tail[qid] = (slot + 1) % 16;
            w32(e, ram, 0x1000 + qid as u64 * 8, self.tail[qid]);
            slot
        }

        fn reap(&mut self, e: &mut NvmeEmulator, ram: &mut Ram, qid: usize, slot: u32) -> u16 {
            let cq = if qid == 0 { ACQ } else { IOCQ };
            let cqe = &ram.at(cq + u64::from(slot) * 16)[..16];
            let dw3 = u32::from_le_bytes(cqe[12..16].try_into().unwrap());
            assert_eq!((dw3 >> 16) & 1, self.phase[qid], "phase tag");
            if slot == 15 {
                self.phase[qid] ^= 1;
            }
            w32(e, ram, 0x1000 + qid as u64 * 8 + 4, (slot + 1) % 16);
            (dw3 >> 17) as u16
        }

        fn submit(&mut self, e: &mut NvmeEmulator, ram: &mut Ram, qid: usize, c: [u32; 16]) -> u16 {
            let slot = self.ring(e, ram, qid, c);
            assert!(e.pending_io.is_none(), "unexpected async command");
            self.reap(e, ram, qid, slot)
        }

        /// Write `data` (whole 512 B LBAs) at LBA `slba` through PRP1 (+PRP2).
        fn write(&mut self, e: &mut NvmeEmulator, ram: &mut Ram, slba: u64, data: &[u8]) -> u16 {
            ram.at(DATA)[..data.len()].copy_from_slice(data);
            let nlb = (data.len() / 512) as u32 - 1;
            self.submit(e, ram, 1, cmd(0x01, 0, 1, DATA, DATA + 0x1000, slba as u32, 0, nlb))
        }

        fn read(&mut self, e: &mut NvmeEmulator, ram: &mut Ram, slba: u64, len: usize) -> Vec<u8> {
            let dst = DATA + 0x8000;
            let nlb = (len / 512) as u32 - 1;
            assert_eq!(self.submit(e, ram, 1, cmd(0x02, 0, 1, dst, dst + 0x1000, slba as u32, 0, nlb)), 0);
            ram.at(dst)[..len].to_vec()
        }

        fn flush(&mut self, e: &mut NvmeEmulator, ram: &mut Ram) -> u16 {
            self.submit(e, ram, 1, cmd(0x00, 0, 1, 0, 0, 0, 0, 0))
        }
    }

    fn custom_emu(config: NvmeOverlayConfig, async_io: bool) -> (NvmeEmulator, Arc<Mutex<Store>>) {
        let (backend, store) = TestBackend::new(DISK, async_io);
        (NvmeEmulator::new(NvmeDisk::from_backend_with_config(backend, config).unwrap()), store)
    }

    #[cfg(feature = "async-storage")]
    mod timed {
        use super::*;
        use std::time::Duration;
        use tokio::{runtime::Handle, sync::oneshot, time::timeout};

        fn disk(ms: u64) -> (NvmeDisk, Arc<Mutex<Store>>) {
            let (backend, store) = TestBackend::new(DISK, true);
            let disk = NvmeDisk::from_backend_with_writeback(
                backend, Handle::current(), Duration::from_millis(ms),
            ).unwrap();
            (disk, store)
        }

        fn pause(store: &Mutex<Store>) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
            let (start, started) = oneshot::channel();
            let (resume, wait) = oneshot::channel();
            store.lock().unwrap().gate = Some((start, wait));
            (started, resume)
        }

        #[tokio::test]
        async fn idle_split_write_reaches_backend_and_no_empty_flush_follows() {
            let (disk, store) = disk(2);
            let mut e = NvmeEmulator::new(disk);
            let mut ram = Ram::new();
            let mut q = bring_up(&mut e, &mut ram);
            let first = DATA + 4096 - 12;
            let second = DATA + 8192;
            ram.at(first)[..12].fill(1);
            ram.at(second)[..500].fill(2);
            assert_eq!(q.submit(&mut e, &mut ram, 1, cmd(0x01, 0, 1, first, second, 7, 0, 0)), SC_SUCCESS);
            timeout(Duration::from_secs(3), async {
                while e.disk().unflushed_bytes() != 0 {
                    tokio::task::yield_now().await;
                }
            }).await.unwrap();
            assert_eq!(e.disk().overlay_stats().background_commits, 1);
            assert!(matches!(e.disk_mut().poll_flush(), StoragePoll::Ready(Ok(()))));
            let st = store.lock().unwrap();
            assert_eq!(st.commits, [vec![(7 * 512, 512)]]);
            assert_eq!(&st.versions[&1][3584..3596], &[1; 12]);
            assert_eq!(&st.versions[&1][3596..4096], &[2; 500]);
        }

        #[tokio::test]
        async fn continuous_overwrites_do_not_postpone_first_deadline() {
            let (mut d, store) = disk(20);
            let (started, resume) = pause(&store);
            d.write_at(0, &[1; 512]).unwrap();
            timeout(Duration::from_secs(3), async {
                tokio::select! {
                    event = started => event.unwrap(),
                    () = async {
                        loop {
                            d.write_at(0, &[2; 512]).unwrap();
                            tokio::time::sleep(Duration::from_millis(1)).await;
                        }
                    } => unreachable!(),
                }
            }).await.unwrap();
            resume.send(()).unwrap();
            d.begin_final_flush().await.1.unwrap();
            assert_eq!(store.lock().unwrap().commits[0], vec![(0, 512)]);
        }

        #[tokio::test]
        async fn flush_joins_pending_writeback_and_covers_newer_sectors() {
            let (mut d, store) = disk(2);
            let (started, resume) = pause(&store);
            d.write_at(0, &[1; 8192]).unwrap();
            d.write_at(0, &[2; 512]).unwrap();
            timeout(Duration::from_secs(3), started).await.unwrap().unwrap();
            // Overwrite one in-flight sector, add another in a new page.
            d.write_at(512, &[3; 512]).unwrap();
            d.write_at(8192, &[4; 512]).unwrap();
            let mut view = [0; 1536];
            d.read_at(0, &mut view).unwrap();
            assert_eq!(&view[..512], &[2; 512]);
            assert_eq!(&view[512..1024], &[3; 512]);
            assert_eq!(&view[1024..], &[1; 512]);
            let StoragePoll::Pending(mut barrier) = d.poll_flush() else { panic!() };
            assert!(timeout(Duration::from_millis(10), &mut barrier).await.is_err());
            resume.send(()).unwrap();
            timeout(Duration::from_secs(3), barrier).await.unwrap().unwrap();
            assert_eq!(d.unflushed_bytes(), 0);
            let st = store.lock().unwrap();
            assert_eq!(st.commits, [vec![(0, 8192)], vec![(512, 512), (8192, 512)]]);
            assert_eq!(&st.versions[&2][..1536], &view);
            assert_eq!(&st.versions[&2][8192..8704], &[4; 512]);
        }

        #[tokio::test]
        async fn failed_writeback_reports_error_and_retains_old_and_new_writes() {
            let (mut d, store) = disk(2);
            let (started, resume) = pause(&store);
            store.lock().unwrap().fail_commit = true;
            d.write_at(0, &[1; 4096]).unwrap();
            timeout(Duration::from_secs(3), started).await.unwrap().unwrap();
            d.write_at(0, &[2; 512]).unwrap();
            d.write_at(4096, &[3; 512]).unwrap();
            store.lock().unwrap().fail_commit = false;
            resume.send(()).unwrap();
            let (disk, result) = d.begin_final_flush().await;
            assert!(result.unwrap_err().to_string().contains("quorum unavailable"));
            assert_eq!(disk.unflushed_bytes(), 4608);
            let (disk, result) = disk.begin_final_flush().await;
            result.unwrap();
            assert_eq!(disk.unflushed_bytes(), 0);
            let st = store.lock().unwrap();
            assert_eq!(st.commits, [vec![(0, 4608)]]);
            assert_eq!(&st.versions[&1][..512], &[2; 512]);
            assert_eq!(&st.versions[&1][512..4096], &[1; 3584]);
            assert_eq!(&st.versions[&1][4096..4608], &[3; 512]);
        }

        #[tokio::test]
        async fn retry_on_idle_volume_preserves_first_error_until_flush() {
            let (mut d, store) = disk(2);
            let (started, resume) = pause(&store);
            store.lock().unwrap().fail_commit = true;
            d.write_at(0, &[5; 512]).unwrap();
            timeout(Duration::from_secs(3), started).await.unwrap().unwrap();
            store.lock().unwrap().fail_commit = false;
            resume.send(()).unwrap();
            timeout(Duration::from_secs(4), async {
                while d.unflushed_bytes() != 0 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }).await.unwrap();
            assert_eq!(d.overlay_stats().background_commits, 2);
            assert!(d.flush().unwrap_err().to_string().contains("quorum unavailable"));
            d.flush().unwrap();
            assert_eq!(store.lock().unwrap().commits, [vec![(0, 512)]]);
        }

        #[tokio::test]
        async fn snapshot_of_versioned_timed_disk_keeps_dirty_tail_across_recovery() {
            let (mut d, store) = disk(60_000);
            d.set_overlay_config(NvmeOverlayConfig::default());
            d.write_at(0, &[7; 512]).unwrap();
            d.flush().unwrap();
            d.write_at(512, &[9; 512]).unwrap();
            let mut source = NvmeEmulator::new(d);
            let snapshot = source.capture_snapshot().unwrap();
            assert_eq!(snapshot.unflushed_bytes(), 512);
            assert_eq!(store.lock().unwrap().commits.len(), 1);
            let bytes = snapshot.to_bytes();
            source.disk_mut().write_at(0, &[8; 1024]).unwrap();
            source.disk_mut().flush().unwrap();
            drop(source);
            let snapshot = NvmeDeviceSnapshot::decode(&bytes).unwrap();
            let backend = TestBackend::open(&store, snapshot.durable_token(), DISK);
            let d = NvmeDisk::from_backend_with_writeback(
                backend, Handle::current(), Duration::from_millis(5),
            ).unwrap();
            let clone = NvmeEmulator::restore_from_snapshot(d, &snapshot).unwrap();
            let mut recovered = [0; 1024];
            clone.disk().read_at(0, &mut recovered).unwrap();
            assert_eq!(&recovered[..512], &[7; 512]);
            assert_eq!(&recovered[512..], &[9; 512]);
            timeout(Duration::from_secs(3), async {
                while clone.disk().unflushed_bytes() != 0 {
                    tokio::task::yield_now().await;
                }
            }).await.unwrap();
            assert_eq!(&store.lock().unwrap().versions[&3][..1024], &recovered);
        }

        #[tokio::test]
        async fn explicit_barriers_bypass_timer_and_snapshots_drain() {
            let (mut d, store) = disk(60_000);
            d.set_overlay_config(NvmeOverlayConfig { max_unflushed_bytes: 4096, max_snapshot_overlay_bytes: 0 });
            d.write_at(0, &[7; 4096]).unwrap();
            d.write_at(4096, &[8; 512]).unwrap();
            assert_eq!(d.overlay_stats().spill_commits, 1);
            let (token, tail) = d.capture_state().unwrap();
            assert_eq!(tail.dirty_bytes(), 0);
            assert_eq!(d.overlay_stats().snapshot_commits, 1);
            d.write_at(0, &[0; 512]).unwrap();
            d.rewind(token.as_slice(), &tail).unwrap();
            assert_eq!(d.unflushed_bytes(), 0);
            d.write_at(0, &[9; 8192]).unwrap();
            assert_eq!(d.overlay_stats().write_through_commits, 1);
            d.write_at(0, &[8; 512]).unwrap();
            let (disk, result) = d.begin_final_flush().await;
            result.unwrap();
            assert_eq!(disk.overlay_stats().background_commits, 0);
            assert_eq!(disk.overlay_stats().flush_commits, 1);
            assert_eq!(store.lock().unwrap().commits.len(), 4);
        }
    }

    #[test]
    fn force_unit_access_waits_for_spill_and_final_commit() {
        let config = NvmeOverlayConfig { max_unflushed_bytes: 4096, ..Default::default() };
        let (mut e, store) = custom_emu(config, true);
        let mut ram = Ram::new();
        let mut q = bring_up(&mut e, &mut ram);
        assert_eq!(q.write(&mut e, &mut ram, 0, &[1; 4096]), SC_SUCCESS);
        assert!(store.lock().unwrap().commits.is_empty());
        ram.at(DATA)[..512].fill(9);
        let slot = q.ring(&mut e, &mut ram, 1, cmd(0x01, 1, 1, DATA, 0, 8, 0, FUA));
        for _ in 0..2 {
            let (meta, done) = e.take_pending_io().unwrap().block_on();
            e.complete_pending_io(meta, done, &ram.view());
        }
        assert_eq!(q.reap(&mut e, &mut ram, 1, slot), SC_SUCCESS);
        assert_eq!(e.disk().unflushed_bytes(), 0);
        assert_eq!(store.lock().unwrap().commits, [vec![(0, 4096)], vec![(4096, 512)]]);

        store.lock().unwrap().fail_commit = true;
        let slot = q.ring(&mut e, &mut ram, 1, cmd(0x08, 2, 1, 0, 0, 8, 0, FUA));
        let (meta, done) = e.take_pending_io().unwrap().block_on();
        e.complete_pending_io(meta, done, &ram.view());
        assert_eq!(q.reap(&mut e, &mut ram, 1, slot), SC_INTERNAL_ERROR);
        assert_eq!(e.disk().unflushed_bytes(), 512);
        store.lock().unwrap().fail_commit = false;
        e.disk_mut().flush().unwrap();
        assert_eq!(&store.lock().unwrap().versions[&3][4096..4608], &[0; 512]);
    }

    #[test]
    fn custom_backend_stages_split_sector_across_discontiguous_prps() {
        let mut ram = Ram::new();
        for cap in [0, 4096] {
            let (mut e, _) = custom_emu(NvmeOverlayConfig { max_unflushed_bytes: cap, ..Default::default() }, false);
            let mut q = bring_up(&mut e, &mut ram);
            let first = DATA + 4096 - 12;
            let second = DATA + 8192;
            ram.at(first)[..12].fill(1);
            ram.at(second)[..500].fill(2);
            assert_eq!(q.submit(&mut e, &mut ram, 1, cmd(0x01, 0, 1, first, second, 7, 0, 0)), SC_SUCCESS);
            assert_eq!(q.flush(&mut e, &mut ram), SC_SUCCESS);
            let out = q.read(&mut e, &mut ram, 7, 512);
            assert_eq!(&out[..12], &[1; 12]);
            assert_eq!(&out[12..], &[2; 500]);
        }
    }

    #[test]
    fn custom_backend_overlay_absorbs_churn_and_flushes_coalesced_runs() {
        let mut ram = Ram::new();
        let (mut e, store) = custom_emu(NvmeOverlayConfig::default(), false);
        let mut q = bring_up(&mut e, &mut ram);
        for i in 0..50u8 {
            // Hot 512 B sectors (LBA 9, 10) and a hot 4 KiB block (LBAs 16..24).
            assert_eq!(q.write(&mut e, &mut ram, 9, &[i; 1024]), 0);
            assert_eq!(q.write(&mut e, &mut ram, 16, &[i ^ 0x80; 4096]), 0);
        }
        assert_eq!(store.lock().unwrap().commits.len(), 0, "no commits before Flush");
        assert_eq!(e.disk().unflushed_bytes(), 1024 + 4096);
        let reads_before = store.lock().unwrap().reads;
        assert_eq!(q.read(&mut e, &mut ram, 9, 1024), vec![49; 1024]);
        assert_eq!(q.read(&mut e, &mut ram, 16, 4096), vec![49 ^ 0x80; 4096]);
        assert_eq!(store.lock().unwrap().reads, reads_before, "dirty reads never reach the backend");
        // Partly dirty: LBAs 8..24 = clean 8, dirty 9-10, clean 11-15, dirty 16-23.
        let mixed = q.read(&mut e, &mut ram, 8, 8192);
        assert_eq!(store.lock().unwrap().reads, reads_before + 1);
        assert!(mixed[..512].iter().all(|&b| b == 0));
        assert!(mixed[512..1536].iter().all(|&b| b == 49));
        assert!(mixed[1536..4096].iter().all(|&b| b == 0));
        assert!(mixed[4096..].iter().all(|&b| b == 49 ^ 0x80));
        let st = e.disk().overlay_stats();
        assert_eq!((st.read_full_hits, st.read_partial), (2, 1));
        assert_eq!(st.rewritten_sectors, 49 * (2 + 8));

        assert_eq!(q.flush(&mut e, &mut ram), 0);
        assert_eq!(store.lock().unwrap().commits, vec![vec![(9 * 512, 1024), (16 * 512, 4096)]]);
        assert_eq!(e.disk().unflushed_bytes(), 0);
        assert_eq!(e.disk().durable_token().as_slice(), &1u64.to_le_bytes());
        // An idle Flush makes no backend call.
        assert_eq!(q.flush(&mut e, &mut ram), 0);
        assert_eq!(store.lock().unwrap().commits.len(), 1);
        // Adjacent pages coalesce into one run; Write Zeroes goes through the overlay.
        assert_eq!(q.write(&mut e, &mut ram, 64, &[7; 8192]), 0);
        assert_eq!(q.submit(&mut e, &mut ram, 1, cmd(0x08, 0, 1, 0, 0, 80, 0, 7)), 0);
        let back = q.read(&mut e, &mut ram, 72, 8192);
        assert_eq!((&back[..4096], &back[4096..]), (&[7u8; 4096][..], &[0u8; 4096][..]));
        assert_eq!(q.flush(&mut e, &mut ram), 0);
        assert_eq!(store.lock().unwrap().commits[1], vec![(64 * 512, 12288)]);
        e.quiesce_check().unwrap();
    }

    #[test]
    fn custom_backend_spills_at_cap_and_writes_through_oversized_commands() {
        let mut ram = Ram::new();
        let config = NvmeOverlayConfig { max_unflushed_bytes: 16 << 10, max_snapshot_overlay_bytes: 4 << 10 };
        let (mut e, store) = custom_emu(config, false);
        let mut q = bring_up(&mut e, &mut ram);
        for i in 0..10u64 {
            assert_eq!(q.write(&mut e, &mut ram, i * 8, &[i as u8 + 1; 4096]), 0);
            assert!(e.disk().overlay_resident_bytes() <= 16 << 10);
        }
        // 10 x 4 KiB with a 16 KiB cap: spills after writes 4 and 8.
        assert_eq!(store.lock().unwrap().commits, vec![vec![(0, 16384)], vec![(16384, 16384)]]);
        assert_eq!(e.disk().overlay_stats().spill_commits, 2);
        assert_eq!(e.disk().overlay_stats().peak_resident_bytes, 16 << 10);
        // A single 24 KiB command exceeds the cap: spill, then write through.
        let big: Vec<u8> = (0..24576u32).map(|i| (i % 253) as u8).collect();
        ram.at(LIST)[..8].copy_from_slice(&(DATA + 0x2000).to_le_bytes());
        for (i, p) in [DATA + 0x1000, DATA + 0x2000, DATA + 0x3000, DATA + 0x4000, DATA + 0x5000].iter().enumerate() {
            ram.at(LIST)[i * 8..i * 8 + 8].copy_from_slice(&p.to_le_bytes());
        }
        ram.at(DATA)[..24576].copy_from_slice(&big);
        assert_eq!(q.submit(&mut e, &mut ram, 1, cmd(0x01, 0, 1, DATA, LIST, 200, 0, 47)), 0);
        let commits = store.lock().unwrap().commits.clone();
        assert_eq!(&commits[2..], &[vec![(32768, 8192)], vec![(200 * 512, 24576)]]);
        assert_eq!(e.disk().overlay_stats().write_through_commits, 1);
        assert_eq!(e.disk().unflushed_bytes(), 0);
        let mut back = vec![0u8; 24576];
        e.disk().read_at(200 * 512, &mut back).unwrap();
        assert_eq!(back, big);
    }

    #[test]
    fn shutdown_never_reports_a_failed_flush_as_complete() {
        for deferred in [false, true] {
            for fail in [false, true] {
                let mut ram = Ram::new();
                let (mut e, store) = custom_emu(NvmeOverlayConfig::default(), deferred);
                let mut q = bring_up(&mut e, &mut ram);
                assert_eq!(q.write(&mut e, &mut ram, 0, &[7; 4096]), 0);
                store.lock().unwrap().fail_commit = fail;
                e.write_cc(e.cc | (1 << 14));
                if deferred {
                    assert_eq!((e.csts >> 2) & 3, 1);
                    let (meta, done) = e.take_pending_io().unwrap().block_on();
                    e.complete_pending_io(meta, done, &ram.view());
                }
                assert_eq!((e.csts >> 2) & 3, if fail { 0 } else { 2 });
                assert_eq!(e.csts & 2 != 0, fail);
                assert_eq!(e.disk().unflushed_bytes(), if fail { 4096 } else { 0 });
                store.lock().unwrap().fail_commit = false;
                e.disk_mut().flush().unwrap();
                assert_eq!(store.lock().unwrap().commits.len(), 1);
            }
        }
    }

    #[test]
    fn async_backend_spill_defers_the_write_until_the_commit_lands() {
        let mut ram = Ram::new();
        let config = NvmeOverlayConfig { max_unflushed_bytes: 8 << 10, max_snapshot_overlay_bytes: 0 };
        let (mut e, store) = custom_emu(config, true);
        let mut q = bring_up(&mut e, &mut ram);
        assert_eq!(q.write(&mut e, &mut ram, 0, &[1; 8192]), 0);
        // The next write must spill first: it goes async.
        ram.at(DATA)[..4096].copy_from_slice(&[2; 4096]);
        let slot = q.ring(&mut e, &mut ram, 1, cmd(0x01, 0, 1, DATA, 0, 16, 0, 7));
        let pending = e.take_pending_io().expect("spill went async");
        assert!(matches!(pending.kind, PendingNvmeKind::Commit { is_flush_cmd: false, post_spill_write: Some(_), .. }));
        assert_eq!(e.disk().unflushed_bytes(), 8192, "overlay kept until the commit completes");
        let view = ram.view();
        let (meta, done) = pending.block_on();
        e.complete_pending_io(meta, done, &view);
        assert_eq!(q.reap(&mut e, &mut ram, 1, slot), 0);
        assert_eq!(store.lock().unwrap().commits, vec![vec![(0, 8192)]]);
        assert_eq!(e.disk().unflushed_bytes(), 4096);
        // Async reads: partial overlap patches inside the future.
        let dst = DATA + 0x8000;
        let slot = q.ring(&mut e, &mut ram, 1, cmd(0x02, 0, 1, dst, dst + 0x1000, 8, 0, 15));
        let pending = e.take_pending_io().expect("backend read went async");
        let view = ram.view();
        let (meta, done) = pending.block_on();
        e.complete_pending_io(meta, done, &view);
        assert_eq!(q.reap(&mut e, &mut ram, 1, slot), 0);
        assert_eq!(&ram.at(dst)[..4096], &[1; 4096]);
        assert_eq!(&ram.at(dst)[4096..8192], &[2; 4096]);
        // Async Flush.
        let slot = q.ring(&mut e, &mut ram, 1, cmd(0x00, 0, 1, 0, 0, 0, 0, 0));
        let pending = e.take_pending_io().expect("flush went async");
        let view = ram.view();
        let (meta, done) = pending.block_on();
        e.complete_pending_io(meta, done, &view);
        assert_eq!(q.reap(&mut e, &mut ram, 1, slot), 0);
        assert_eq!(e.disk().unflushed_bytes(), 0);
        assert_eq!(store.lock().unwrap().commits.len(), 2);
    }

    #[test]
    fn snapshot_restore_resumes_queues_and_rewind_rolls_back_disk() {
        let mut ram = Ram::new();
        let (mut e, store) = custom_emu(NvmeOverlayConfig::default(), false);
        let mut q = bring_up(&mut e, &mut ram);
        // Wrap the I/O queues once so phase tags matter.
        for i in 0..20u8 {
            assert_eq!(q.write(&mut e, &mut ram, 0, &[i; 512]), 0);
        }
        assert_eq!(q.flush(&mut e, &mut ram), 0); // LSN 1: sector 0 = 19
        assert_eq!(q.write(&mut e, &mut ram, 1, &[0xbb; 512]), 0); // unflushed
        let snap = e.capture_snapshot().unwrap();
        assert_eq!(snap.durable_token(), &1u64.to_le_bytes());
        assert_eq!(snap.unflushed_bytes(), 512);
        assert_eq!(store.lock().unwrap().commits.len(), 1, "small overlay rides inline");
        let snap = NvmeDeviceSnapshot::decode(&snap.to_bytes()).unwrap();
        let (q_at_snap, ram_at_snap) = (q, ram.0.clone());

        // Later work on the original: commit LSN 2, leave more unflushed.
        assert_eq!(q.write(&mut e, &mut ram, 0, &[0xcc; 512]), 0);
        assert_eq!(q.flush(&mut e, &mut ram), 0);
        assert_eq!(q.write(&mut e, &mut ram, 2, &[0xdd; 512]), 0);

        // A CoW clone at LSN 1 resumes on the snapshot's queues.
        let disk = NvmeDisk::from_backend(TestBackend::open(&store, snap.durable_token(), DISK)).unwrap();
        let mut clone = NvmeEmulator::restore_from_snapshot(disk, &snap).unwrap();
        assert_eq!(clone.controller_state(), snap.controller);
        let mut cram = Ram(ram_at_snap.clone());
        let mut cq = q_at_snap;
        let got = cq.read(&mut clone, &mut cram, 0, 1536);
        assert_eq!(&got[..512], &[19; 512]);
        assert_eq!(&got[512..1024], &[0xbb; 512]);
        assert_eq!(&got[1024..], &[0; 512]);
        assert_eq!(clone.stats().admin_commands, 0, "no re-initialization");

        // Rewinding the original drops LSN 2 and the unflushed write.
        e.rewind_to_snapshot(&snap).unwrap();
        assert_eq!(e.disk().durable_token().as_slice(), &1u64.to_le_bytes());
        let mut ram = Ram(ram_at_snap);
        let mut q = q_at_snap;
        assert_eq!(q.read(&mut e, &mut ram, 0, 1536), got);
        // Rewinding needs a token-capable backend and a matching namespace.
        let mut mem = NvmeEmulator::new(NvmeDisk::memory(DISK));
        assert!(mem.rewind_to_snapshot(&snap).is_err());
        assert!(NvmeEmulator::restore_from_snapshot(NvmeDisk::memory(2 * DISK), &snap).is_err());
        // Restoring onto a memory disk applies the overlay in place.
        let mem = NvmeEmulator::restore_from_snapshot(NvmeDisk::memory(DISK), &snap).unwrap();
        assert_eq!(&mem.disk().memory_bytes().unwrap()[512..1024], &[0xbb; 512]);
    }

    #[test]
    fn large_overlay_is_committed_at_snapshot_capture() {
        let mut ram = Ram::new();
        let config = NvmeOverlayConfig { max_unflushed_bytes: 1 << 20, max_snapshot_overlay_bytes: 8 << 10 };
        let (mut e, store) = custom_emu(config, false);
        let mut q = bring_up(&mut e, &mut ram);
        assert_eq!(q.write(&mut e, &mut ram, 0, &[3; 8192]), 0);
        let s1 = e.capture_snapshot().unwrap();
        assert_eq!((s1.unflushed_bytes(), store.lock().unwrap().commits.len()), (8192, 0));
        assert_eq!(q.write(&mut e, &mut ram, 16, &[4; 512]), 0);
        let s2 = e.capture_snapshot().unwrap();
        assert_eq!((s2.unflushed_bytes(), store.lock().unwrap().commits.len()), (0, 1));
        assert_eq!(s2.durable_token(), &1u64.to_le_bytes());
        assert_eq!(e.disk().overlay_stats().snapshot_commits, 1);
    }

    // ------------------------------------------------------------------
    // QD = 32: cold reads queued behind one doorbell share one round trip.

    /// Every read misses and resolves after `delay` on a timer thread.
    struct SlowBackend {
        data: Arc<Vec<u8>>,
        delay: std::time::Duration,
        /// LBA (4 KiB) that fails, if any.
        fail_block: Option<u64>,
    }

    struct Timer {
        delay: std::time::Duration,
        fired: Arc<std::sync::atomic::AtomicBool>,
        started: bool,
    }

    impl std::future::Future for Timer {
        type Output = ();
        fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
            if self.fired.load(std::sync::atomic::Ordering::Acquire) {
                return std::task::Poll::Ready(());
            }
            if !self.started {
                self.started = true;
                let (fired, waker, delay) = (self.fired.clone(), cx.waker().clone(), self.delay);
                std::thread::spawn(move || {
                    std::thread::sleep(delay);
                    fired.store(true, std::sync::atomic::Ordering::Release);
                    waker.wake();
                });
            }
            std::task::Poll::Pending
        }
    }

    impl NvmeBlockBackend for SlowBackend {
        type SnapshotToken = [u8; 8];
        fn size(&self) -> u64 {
            self.data.len() as u64
        }
        fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
            buf.copy_from_slice(&self.data[off as usize..off as usize + buf.len()]);
            Ok(())
        }
        fn poll_read_at(&self, off: u64, buf: &mut [u8]) -> StoragePoll<ReadCompletion> {
            let (data, len, delay) = (self.data.clone(), buf.len(), self.delay);
            let fail = self.fail_block == Some(off / 4096);
            StoragePoll::Pending(Box::pin(async move {
                Timer { delay, fired: Default::default(), started: false }.await;
                if fail {
                    return Err(std::io::Error::other("cold fetch failed"));
                }
                Ok(ReadCompletion::Bytes(data[off as usize..off as usize + len].to_vec()))
            }))
        }
        fn commit_batch(&mut self, _runs: &[(u64, &[u8])]) -> std::io::Result<()> {
            Ok(())
        }
        fn durable_token(&self) -> [u8; 8] {
            [0; 8]
        }
        fn rewind_to_token(&mut self, _token: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// 4 KiB LBAs, 64-entry I/O queue pair.
    fn qd32_controller(fail_block: Option<u64>, batch: usize) -> (NvmeEmulator, Ram, Arc<Vec<u8>>) {
        let data: Arc<Vec<u8>> = Arc::new((0..(4u32 << 20)).map(|i| (i.wrapping_mul(2654435761) >> 11) as u8).collect());
        let backend = SlowBackend { data: data.clone(), delay: std::time::Duration::from_millis(25), fail_block };
        let mut e = NvmeEmulator::with_lba_size(NvmeDisk::from_backend(backend).unwrap(), 4096).with_max_read_batch(batch);
        let mut ram = Ram::new();
        w32(&mut e, &mut ram, 0x24, (3 << 16) | 3);
        w32(&mut e, &mut ram, 0x28, ASQ as u32);
        w32(&mut e, &mut ram, 0x30, ACQ as u32);
        w32(&mut e, &mut ram, 0x14, (4 << 20) | (6 << 16) | 1);
        assert_eq!(submit(&mut e, &mut ram, 0, 0, cmd(0x05, 0, 0, IOCQ, 0, (63 << 16) | 1, 1, 0)), 0);
        assert_eq!(submit(&mut e, &mut ram, 0, 1, cmd(0x01, 1, 0, IOSQ, 0, (63 << 16) | 1, (1 << 16) | 1, 0)), 0);
        (e, ram, data)
    }

    fn io_cqe(ram: &mut Ram, slot: u32) -> (u32, u16, bool) {
        let c = &ram.at(IOCQ + u64::from(slot) * 16)[..16];
        let dw3 = u32::from_le_bytes(c[12..16].try_into().unwrap());
        (dw3 & 0xffff, (dw3 >> 17) as u16, (dw3 >> 16) & 1 == 1)
    }

    #[test]
    fn qd32_cold_reads_behind_one_doorbell_complete_in_one_round_trip() {
        let (mut e, mut ram, data) = qd32_controller(None, MAX_READ_BATCH);
        let blocks: Vec<u64> = (0..32u64).map(|i| (i * 97 + 3) % 1024).collect();
        for (i, b) in blocks.iter().enumerate() {
            let c = cmd(0x02, 100 + i as u32, 1, DATA + i as u64 * 0x1000, 0, *b as u32, 0, 0);
            let bytes: Vec<u8> = c.iter().flat_map(|w| w.to_le_bytes()).collect();
            ram.at(IOSQ + i as u64 * 64)[..64].copy_from_slice(&bytes);
        }
        w32(&mut e, &mut ram, 0x1008, 32);
        assert_eq!(e.stats().io_sq_doorbells, 1);
        let io = e.take_pending_io().expect("cold reads yield");
        match &io.kind {
            PendingNvmeKind::Read { pending_segments, .. } => assert_eq!(pending_segments.len(), 32),
            PendingNvmeKind::Commit { .. } => panic!("expected a read"),
        }
        assert_eq!(io.cid, 100);
        assert!(e.quiesce_check().is_err(), "batch in flight");
        assert_eq!(io_cqe(&mut ram, 0).2, false, "no CQE before the data arrives");
        let t = std::time::Instant::now();
        let (meta, completion) = block_on_pending_io(io);
        let rtt = t.elapsed();
        let view = ram.view();
        e.complete_pending_io(meta, completion, &view);
        assert!(rtt < std::time::Duration::from_millis(70), "32 cold reads took {rtt:?} (serial = 800 ms)");
        for (i, b) in blocks.iter().enumerate() {
            assert_eq!(io_cqe(&mut ram, i as u32), (100 + i as u32, 0, true), "CQE {i} in submission order");
            let off = (*b as usize) << 12;
            assert_eq!(&ram.at(DATA + i as u64 * 0x1000)[..4096], &data[off..off + 4096], "block {b}");
        }
        let s = e.stats();
        assert_eq!((s.reads, s.read_batches, s.batched_read_cmds, s.max_read_batch, s.errors), (32, 1, 31, 32, 0));
        assert!(e.take_pending_io().is_none());
        e.quiesce_check().unwrap();
        // DMA-dirty tracking covers every page the batch landed in.
        let mut bitmap = vec![0u64; (4 << 20) / 4096 / 64];
        e.take_dma_dirty_into(&mut bitmap);
        for i in 0..32u64 {
            let page = ((DATA - SLOT3_GPA) >> 12) + i;
            assert_ne!(bitmap[(page / 64) as usize] & (1 << (page % 64)), 0, "data page {i} DMA-dirty");
        }
    }

    #[test]
    fn qd32_batch_stops_at_writes_and_reports_per_command_errors() {
        let (mut e, mut ram, data) = qd32_controller(Some(7), MAX_READ_BATCH);
        // read(5), read(7: fails), read(LBA out of range), write, read(9)
        let cmds = [
            cmd(0x02, 1, 1, DATA, 0, 5, 0, 0),
            cmd(0x02, 2, 1, DATA + 0x1000, 0, 7, 0, 0),
            cmd(0x02, 3, 1, DATA + 0x2000, 0, 5000, 0, 0),
            cmd(0x01, 4, 1, DATA + 0x8000, 0, 20, 0, 0),
            cmd(0x02, 5, 1, DATA + 0x3000, 0, 9, 0, 0),
        ];
        for (i, c) in cmds.iter().enumerate() {
            let bytes: Vec<u8> = c.iter().flat_map(|w| w.to_le_bytes()).collect();
            ram.at(IOSQ + i as u64 * 64)[..64].copy_from_slice(&bytes);
        }
        w32(&mut e, &mut ram, 0x1008, 5);
        let io = e.take_pending_io().expect("first batch");
        let view = ram.view();
        let (meta, completion) = block_on_pending_io(io);
        e.complete_pending_io(meta, completion, &view);
        assert_eq!(io_cqe(&mut ram, 0), (1, 0, true));
        assert_eq!(io_cqe(&mut ram, 1), (2, SC_INTERNAL_ERROR, true));
        assert_eq!(io_cqe(&mut ram, 2), (3, SC_LBA_OUT_OF_RANGE, true));
        // The write ran synchronously, then read(9) missed: its own pending I/O.
        assert_eq!(io_cqe(&mut ram, 3), (4, 0, true));
        let io = e.take_pending_io().expect("read behind the write");
        assert_eq!(io.cid, 5);
        let (meta, completion) = block_on_pending_io(io);
        e.complete_pending_io(meta, completion, &view);
        assert_eq!(io_cqe(&mut ram, 4), (5, 0, true));
        assert_eq!(&ram.at(DATA)[..4096], &data[5 << 12..6 << 12]);
        assert_eq!(&ram.at(DATA + 0x3000)[..4096], &data[9 << 12..10 << 12]);
        assert_eq!(e.stats().errors, 2);
        e.quiesce_check().unwrap();
    }
}
