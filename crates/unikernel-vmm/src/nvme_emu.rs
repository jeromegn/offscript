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

use anyhow::{Context, Result, bail};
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
const MAX_QUEUES: usize = 5;
const MAX_QUEUE_ENTRIES: u32 = 1024;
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
use crate::nvme_backend::ErasedNvmeBackend;

enum DiskBacking {
    File(File),
    Memory(Vec<u8>),
    Custom {
        backend: Box<dyn ErasedNvmeBackend>,
        unflushed: Vec<(u64, Vec<u8>)>,
        unflushed_bytes: usize,
        config: NvmeOverlayConfig,
    },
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
                backend: Box::new(backend),
                unflushed: Vec::new(),
                unflushed_bytes: 0,
                config,
            },
            size,
            read_only,
        })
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
            DiskBacking::Custom { backend, .. } => backend.durable_token_buf(),
            DiskBacking::File(_) | DiskBacking::Memory(_) => SnapshotTokenBuf::empty(),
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
            DiskBacking::Custom {
                backend, unflushed, ..
            } => {
                if unflushed.is_empty() {
                    return backend.poll_read_at(off, buf);
                }
                // Baseline overlay read (Track ST-1 replaces this Vec with the
                // sector-masked 4 KiB page map in `nvme_overlay.rs`).
                let pending_overlay: Vec<(usize, Vec<u8>)> = unflushed
                    .iter()
                    .filter_map(|(woff, wdata)| {
                        let start = (*woff).max(off);
                        let end = (*woff + wdata.len() as u64).min(off + buf.len() as u64);
                        (start < end).then(|| {
                            let dst_off = (start - off) as usize;
                            let src_off = (start - *woff) as usize;
                            let n = (end - start) as usize;
                            (dst_off, wdata[src_off..src_off + n].to_vec())
                        })
                    })
                    .collect();
                match backend.poll_read_at(off, buf) {
                    StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace)) => {
                        for (dst_off, patch) in pending_overlay {
                            buf[dst_off..dst_off + patch.len()].copy_from_slice(&patch);
                        }
                        StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace))
                    }
                    StoragePoll::Ready(Ok(ReadCompletion::Bytes(mut bytes))) => {
                        for (dst_off, patch) in pending_overlay {
                            bytes[dst_off..dst_off + patch.len()].copy_from_slice(&patch);
                        }
                        buf.copy_from_slice(&bytes);
                        StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace))
                    }
                    StoragePoll::Ready(Err(e)) => StoragePoll::Ready(Err(e)),
                    StoragePoll::Pending(fut) => {
                        if pending_overlay.is_empty() {
                            StoragePoll::Pending(fut)
                        } else {
                            let expected_len = buf.len();
                            StoragePoll::Pending(Box::pin(async move {
                                let mut bytes = match fut.await? {
                                    ReadCompletion::Bytes(b) => b,
                                    ReadCompletion::FilledInPlace => vec![0u8; expected_len],
                                };
                                for (dst_off, patch) in pending_overlay {
                                    bytes[dst_off..dst_off + patch.len()].copy_from_slice(&patch);
                                }
                                Ok(ReadCompletion::Bytes(bytes))
                            }))
                        }
                    }
                }
            }
        }
    }

    fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
        match self.poll_read_at(off, buf) {
            StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace)) => Ok(()),
            StoragePoll::Ready(Ok(ReadCompletion::Bytes(b))) => {
                buf.copy_from_slice(&b);
                Ok(())
            }
            StoragePoll::Ready(Err(e)) => Err(e),
            StoragePoll::Pending(fut) => match block_on_future(fut)? {
                ReadCompletion::FilledInPlace => Ok(()),
                ReadCompletion::Bytes(b) => {
                    buf.copy_from_slice(&b);
                    Ok(())
                }
            },
        }
    }

    fn stage_write(&mut self, off: u64, buf: &[u8]) -> Result<Option<BoxStorageFuture<()>>, std::io::Error> {
        match &mut self.backing {
            DiskBacking::File(f) => {
                f.write_all_at(buf, off)?;
                Ok(None)
            }
            DiskBacking::Memory(m) => {
                m[off as usize..off as usize + buf.len()].copy_from_slice(buf);
                Ok(None)
            }
            DiskBacking::Custom {
                backend,
                unflushed,
                unflushed_bytes,
                config,
            } => {
                unflushed.push((off, buf.to_vec()));
                *unflushed_bytes += buf.len();
                if *unflushed_bytes >= config.max_unflushed_bytes {
                    let drained = std::mem::take(unflushed);
                    *unflushed_bytes = 0;
                    let refs: Vec<(u64, &[u8])> =
                        drained.iter().map(|(o, b)| (*o, b.as_slice())).collect();
                    return match backend.poll_commit_batch(&refs) {
                        StoragePoll::Ready(r) => r.map(|()| None),
                        StoragePoll::Pending(fut) => Ok(Some(fut)),
                    };
                }
                Ok(None)
            }
        }
    }

    fn write_at(&mut self, off: u64, buf: &[u8]) -> std::io::Result<()> {
        if let Some(fut) = self.stage_write(off, buf)? {
            block_on_future(fut)?;
        }
        Ok(())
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

    fn poll_flush(&mut self) -> StoragePoll<()> {
        match &mut self.backing {
            DiskBacking::File(f) => StoragePoll::Ready(f.sync_data()),
            DiskBacking::Memory(_) => StoragePoll::Ready(Ok(())),
            DiskBacking::Custom {
                backend,
                unflushed,
                unflushed_bytes,
                ..
            } => {
                let drained = std::mem::take(unflushed);
                *unflushed_bytes = 0;
                let refs: Vec<(u64, &[u8])> =
                    drained.iter().map(|(o, b)| (*o, b.as_slice())).collect();
                backend.poll_commit_batch(&refs)
            }
        }
    }

    /// `fdatasync` (file backings) or synchronous `commit_batch` (custom backings).
    pub fn flush(&mut self) -> std::io::Result<()> {
        match self.poll_flush() {
            StoragePoll::Ready(r) => r,
            StoragePoll::Pending(fut) => block_on_future(fut),
        }
    }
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
        if self.pending_io.is_some() {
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
            self.csts = 0;
        }
        if (v >> 14) & 3 != 0 {
            let _ = self.disk.flush();
            self.csts = (self.csts & !(3 << 2)) | (2 << 2); // SHST = complete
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
            let Some(sqe) = ram.slice(sq.base + u64::from(sq.head) * 64, 64) else {
                self.csts |= 1 << 1;
                return;
            };
            let mut cmd = [0u32; 16];
            for (i, w) in cmd.iter_mut().enumerate() {
                *w = u32::from_le_bytes(sqe[i * 4..i * 4 + 4].try_into().unwrap());
            }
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
                match self.io_poll(qid, cqid, head as u16, cid, &cmd, ram) {
                    Some(sc) => (sc, 0),
                    None => return, // Yielded into `self.pending_io`!
                }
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
            PendingNvmeCompletion::Read {
                total_bytes,
                segments,
            } => {
                let mut ok = true;
                for (gpa, len, res) in segments {
                    match res {
                        Ok(ReadCompletion::FilledInPlace) => {
                            self.mark_dirty(gpa, len);
                        }
                        Ok(ReadCompletion::Bytes(bytes)) => {
                            if bytes.len() == len
                                && let Some(dst) = ram.slice(gpa, len)
                            {
                                dst.copy_from_slice(&bytes);
                                self.mark_dirty(gpa, len);
                            } else {
                                ok = false;
                            }
                        }
                        Err(_) => ok = false,
                    }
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
                if result.is_err() {
                    SC_INTERNAL_ERROR
                } else if let Some((off, data)) = post_spill_write {
                    if self.disk.write_at(off, &data).is_ok() {
                        SC_SUCCESS
                    } else {
                        SC_INTERNAL_ERROR
                    }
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
            return match self.disk.poll_flush() {
                StoragePoll::Ready(Ok(())) => Some(SC_SUCCESS),
                StoragePoll::Ready(Err(_)) => Some(SC_INTERNAL_ERROR),
                StoragePoll::Pending(future) => {
                    self.pending_io = Some(PendingNvmeIo {
                        qid,
                        cqid,
                        sq_head,
                        cid,
                        kind: PendingNvmeKind::Commit {
                            is_flush_cmd: true,
                            future,
                            post_spill_write: None,
                        },
                    });
                    None
                }
            };
        }
        if !matches!(opc, 0x01 | 0x02 | 0x08 | 0x09) {
            return Some(SC_INVALID_OPCODE);
        }
        if opc == 0x09 {
            return Some(SC_SUCCESS); // Dataset Management (deallocate hint)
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
        if opc == 0x02 {
            let mut pending_segments = Vec::new();
            for (gpa, len) in segs {
                let buf = ram.slice(gpa, len).expect("validated PRP");
                match self.disk.poll_read_at(pos, buf) {
                    StoragePoll::Ready(Ok(ReadCompletion::FilledInPlace)) => {
                        self.mark_dirty(gpa, len);
                    }
                    StoragePoll::Ready(Ok(ReadCompletion::Bytes(b))) => {
                        if b.len() != len {
                            return Some(SC_INTERNAL_ERROR);
                        }
                        buf.copy_from_slice(&b);
                        self.mark_dirty(gpa, len);
                    }
                    StoragePoll::Ready(Err(_)) => return Some(SC_INTERNAL_ERROR),
                    StoragePoll::Pending(fut) => {
                        pending_segments.push((gpa, len, fut));
                    }
                }
                pos += len as u64;
            }
            if !pending_segments.is_empty() {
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
            self.stats.reads += 1;
            self.stats.bytes_read += bytes;
            Some(SC_SUCCESS)
        } else {
            let mut spill_fut: Option<BoxStorageFuture<()>> = None;
            let mut post_spill_tail: Vec<u8> = Vec::new();
            let mut post_spill_off: u64 = 0;
            for (gpa, len) in segs {
                let buf = ram.slice(gpa, len).expect("validated PRP");
                if spill_fut.is_some() {
                    if post_spill_tail.is_empty() {
                        post_spill_off = pos;
                    }
                    post_spill_tail.extend_from_slice(buf);
                } else {
                    match self.disk.stage_write(pos, buf) {
                        Ok(None) => {}
                        Ok(Some(fut)) => spill_fut = Some(fut),
                        Err(_) => return Some(SC_INTERNAL_ERROR),
                    }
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
/// (blocking on any [`StoragePoll::Pending`] futures inline).
pub fn service_exit(
    mut nvme: Option<&mut NvmeEmulator>,
    exit: kvm_ioctls::VcpuExit<'_>,
    ram: &GuestRam,
) -> Result<()> {
    let mut pending = service_exit_async(nvme.as_deref_mut(), exit, ram)?;
    while let Some(p) = pending {
        let (meta, comp) = p.block_on();
        let n = nvme.as_deref_mut().expect("NVMe attached");
        n.complete_pending_io(meta, comp, ram);
        pending = n.take_pending_io();
    }
    Ok(())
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
}
