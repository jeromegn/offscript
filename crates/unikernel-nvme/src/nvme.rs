//! NVMe 1.4 poll-mode controller driver: one admin queue pair, one I/O queue
//! pair, phase-tag polling, zero-copy PRP1/PRP2/PRP-list DMA with a 16 KiB
//! bounce buffer for misaligned transfers.
//!
//! A transfer of at most one `MDTS` chunk submits one command and polls it
//! (`QD = 1`). Larger transfers and scatter lists ([`Controller::read_scatter`],
//! [`Controller::write_scatter`]) are pipelined: up to [`MAX_INFLIGHT`]
//! submission entries are written first, published with one fence and one SQ
//! tail doorbell (one MMIO exit for the whole batch), and their completions
//! are reaped in any order by command identifier.

use core::sync::atomic::{Ordering, fence};

use alloc::vec::Vec;

use crate::{BlockDevice, IoError};

// Controller registers (BAR0 offsets).
pub const REG_CAP: usize = 0x00;
pub const REG_VS: usize = 0x08;
pub const REG_INTMS: usize = 0x0c;
pub const REG_CC: usize = 0x14;
pub const REG_CSTS: usize = 0x1c;
pub const REG_AQA: usize = 0x24;
pub const REG_ASQ: usize = 0x28;
pub const REG_ACQ: usize = 0x30;
pub const REG_DOORBELL_BASE: usize = 0x1000;

pub const CSTS_RDY: u32 = 1 << 0;
pub const CSTS_CFS: u32 = 1 << 1;

/// `CC`: `IOCQES = 4` (16 B), `IOSQES = 6` (64 B), `MPS = 0` (4 KiB), `CSS = 0`, `EN = 1`.
pub const CC_ENABLE: u32 = (4 << 20) | (6 << 16) | 1;

// Admin opcodes.
pub const ADMIN_DELETE_IO_SQ: u8 = 0x00;
pub const ADMIN_CREATE_IO_SQ: u8 = 0x01;
pub const ADMIN_DELETE_IO_CQ: u8 = 0x04;
pub const ADMIN_CREATE_IO_CQ: u8 = 0x05;
pub const ADMIN_IDENTIFY: u8 = 0x06;

// NVM command set opcodes.
pub const IO_FLUSH: u8 = 0x00;
pub const IO_WRITE: u8 = 0x01;
pub const IO_READ: u8 = 0x02;

pub const PAGE: usize = 4096;
pub const ADMIN_QUEUE_DEPTH: u16 = 16;
pub const IO_QUEUE_DEPTH: u16 = 64;
/// 4 KiB-aligned bounce pages used for misaligned / non-DMA-able buffers.
pub const BOUNCE_PAGES: usize = 4;
pub const BOUNCE_BYTES: usize = BOUNCE_PAGES * PAGE;
/// One PRP list page (512 entries) bounds a command to 2 MiB.
pub const MAX_PRP_TRANSFER: usize = 512 * PAGE;
/// Commands per pipelined batch (one SQ tail doorbell). With the 64-entry I/O
/// queue pair this also bounds unreleased completions: at most 31 reaped but
/// not yet released plus 32 in flight fit the 63 usable CQ slots.
pub const MAX_INFLIGHT: usize = 32;

/// A physically contiguous, 4 KiB-aligned, zeroed DMA allocation.
#[derive(Copy, Clone, Debug)]
pub struct DmaRegion {
    pub virt: *mut u8,
    pub phys: u64,
    pub len: usize,
}

/// Platform services for the driver: UC MMIO access, DMA memory, and
/// (optionally) zero-copy translation of caller buffers.
pub trait Hal {
    fn mmio_read32(&mut self, off: usize) -> u32;
    fn mmio_write32(&mut self, off: usize, val: u32);
    fn mmio_read64(&mut self, off: usize) -> u64 {
        let lo = self.mmio_read32(off) as u64;
        let hi = self.mmio_read32(off + 4) as u64;
        lo | (hi << 32)
    }
    fn mmio_write64(&mut self, off: usize, val: u64) {
        self.mmio_write32(off, val as u32);
        self.mmio_write32(off + 4, (val >> 32) as u32);
    }
    /// Allocate `pages` zeroed, physically contiguous 4 KiB pages.
    fn dma_alloc(&mut self, pages: usize) -> Option<DmaRegion>;
    /// Release a region from [`Hal::dma_alloc`].
    fn dma_free(&mut self, region: DmaRegion);
    /// Physical address of caller memory at `virt` for direct DMA (`None` =
    /// not DMA-able, use the bounce buffer). `device_writes` = device will
    /// write into this memory (reads from the namespace).
    fn dma_translate(&mut self, virt: usize, device_writes: bool) -> Option<u64>;
    /// Make CPU writes in `[virt, virt+len)` visible to the device (no-op on
    /// cache-coherent x86; copies for `qtest`).
    fn sync_for_device(&mut self, _virt: *const u8, _len: usize) {}
    /// Make device writes in `[virt, virt+len)` visible to the CPU.
    fn sync_for_cpu(&mut self, _virt: *mut u8, _len: usize) {}
    /// Called while polling a register or completion queue.
    fn relax(&mut self) {
        core::hint::spin_loop();
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NvmeError {
    /// `CSTS.RDY` did not reach the requested state in time.
    ReadyTimeout,
    /// A command did not complete in time.
    CommandTimeout,
    /// Controller fatal status (`CSTS.CFS`).
    Fatal,
    /// Completion with non-zero `(SCT << 8) | SC`.
    Status(u16),
    /// DMA allocation or translation failure.
    Dma,
    /// Namespace 1 missing or unusable LBA format.
    Namespace,
    /// LBA range outside the namespace.
    Range,
}

impl NvmeError {
    /// Static console line (no `fmt` machinery in the Ring-0 image).
    pub fn message(&self) -> &'static str {
        match self {
            NvmeError::ReadyTimeout => "nvme: probe failed: CSTS.RDY timeout\n",
            NvmeError::CommandTimeout => "nvme: probe failed: command timeout\n",
            NvmeError::Fatal => "nvme: probe failed: controller fatal status\n",
            NvmeError::Status(_) => "nvme: probe failed: command error status\n",
            NvmeError::Dma => "nvme: probe failed: DMA mapping\n",
            NvmeError::Namespace => "nvme: probe failed: no usable controller/namespace\n",
            NvmeError::Range => "nvme: probe failed: LBA range\n",
        }
    }
}

impl From<NvmeError> for IoError {
    fn from(e: NvmeError) -> Self {
        match e {
            NvmeError::Range => IoError::Range,
            _ => IoError::Device,
        }
    }
}

/// Identify data the driver keeps.
#[derive(Copy, Clone, Debug)]
pub struct ControllerInfo {
    pub vendor_id: u16,
    pub serial: [u8; 20],
    pub model: [u8; 40],
    pub version: u32,
    /// Maximum bytes per command (min(MDTS, 2 MiB)).
    pub max_transfer: usize,
    pub nsze: u64,
    pub lba_shift: u32,
    pub volatile_write_cache: bool,
}

impl Default for ControllerInfo {
    fn default() -> Self {
        Self {
            vendor_id: 0,
            serial: [0; 20],
            model: [0; 40],
            version: 0,
            max_transfer: PAGE,
            nsze: 0,
            lba_shift: 9,
            volatile_write_cache: false,
        }
    }
}

/// Per-driver counters (exposed for benchmarks / docs).
#[derive(Copy, Clone, Debug, Default)]
pub struct Stats {
    pub commands: u64,
    pub zero_copy_bytes: u64,
    pub bounce_bytes: u64,
    pub flushes: u64,
    /// I/O SQ tail doorbell writes (one MMIO exit each in a microVM).
    pub io_doorbells: u64,
    /// Pipelined batches (one doorbell each) and the largest one.
    pub batches: u64,
    pub max_batch: u32,
    /// Completions reaped in a different order than they were submitted.
    pub out_of_order: u64,
}

struct Queue {
    mem: DmaRegion,
    depth: u16,
    /// SQ: tail; CQ: head.
    index: u16,
    phase: bool,
    /// CQ: head value last written to the doorbell.
    rung: u16,
}

impl Queue {
    fn new(mem: DmaRegion, depth: u16) -> Self {
        Self {
            mem,
            depth,
            index: 0,
            phase: true,
            rung: 0,
        }
    }
}

/// Physical region description of one transfer (exposed for unit tests).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PrpPair {
    pub prp1: u64,
    pub prp2: u64,
}

/// Number of PRP entries (memory pages touched) for a transfer of `len` bytes
/// starting at virtual `addr` (`addr` must be dword aligned).
#[inline]
pub fn prp_page_count(addr: usize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let first = addr & !(PAGE - 1);
    let last = (addr + len - 1) & !(PAGE - 1);
    (last - first) / PAGE + 1
}

/// Build PRP1/PRP2 for `[addr, addr+len)` using `translate(page_virt) ->
/// page_phys`, writing any PRP list entries into `list` (≤ 512 entries).
/// Follows NVMe 1.4 §4.3: PRP1 may carry a dword offset, every later entry is
/// page aligned; two pages → PRP2 is the second page; more → PRP2 = list.
pub fn build_prps(
    addr: usize,
    len: usize,
    list: &mut [u64],
    list_phys: u64,
    mut translate: impl FnMut(usize) -> Option<u64>,
) -> Option<PrpPair> {
    if len == 0 || addr & 3 != 0 {
        return None;
    }
    let pages = prp_page_count(addr, len);
    let prp1 = translate(addr)?;
    let first_page = addr & !(PAGE - 1);
    match pages {
        1 => Some(PrpPair { prp1, prp2: 0 }),
        2 => Some(PrpPair {
            prp1,
            prp2: translate(first_page + PAGE)? & !(PAGE as u64 - 1),
        }),
        n => {
            if n - 1 > list.len() {
                return None;
            }
            for (i, slot) in list.iter_mut().take(n - 1).enumerate() {
                *slot = translate(first_page + (i + 1) * PAGE)? & !(PAGE as u64 - 1);
            }
            Some(PrpPair {
                prp1,
                prp2: list_phys,
            })
        }
    }
}

pub struct Controller<H: Hal> {
    hal: H,
    dstrd_shift: u32,
    ready_spins: u64,
    admin_sq: Queue,
    admin_cq: Queue,
    io_sq: Queue,
    io_cq: Queue,
    /// Identify / PRP list scratch page (also PRP list of batch slot 0).
    prp_list: DmaRegion,
    /// PRP list pages of batch slots `1..`, allocated the first time a slot
    /// carries a command spanning more than two pages (≤ `MAX_INFLIGHT - 1`).
    slot_lists: Vec<DmaRegion>,
    bounce: DmaRegion,
    next_cid: u16,
    pub info: ControllerInfo,
    pub stats: Stats,
}

impl<H: Hal> Drop for Controller<H> {
    fn drop(&mut self) {
        // No MMIO here: a dropped driver may belong to a snapshot restored
        // without the device. Controllers only DMA on doorbells, and the next
        // `bring_up` resets `CC.EN` before reusing any queue memory.
        for r in [
            self.admin_sq.mem,
            self.admin_cq.mem,
            self.io_sq.mem,
            self.io_cq.mem,
            self.prp_list,
            self.bounce,
        ] {
            self.hal.dma_free(r);
        }
        for r in core::mem::take(&mut self.slot_lists) {
            self.hal.dma_free(r);
        }
    }
}

/// One command of a pipelined batch.
#[derive(Copy, Clone)]
struct IoCmd {
    lba: u64,
    addr: usize,
    bytes: usize,
    prp: PrpPair,
}

impl IoCmd {
    const EMPTY: IoCmd = IoCmd {
        lba: 0,
        addr: 0,
        bytes: 0,
        prp: PrpPair { prp1: 0, prp2: 0 },
    };
}

struct Command {
    opcode: u8,
    nsid: u32,
    prp1: u64,
    prp2: u64,
    cdw10: u32,
    cdw11: u32,
    cdw12: u32,
}

impl<H: Hal> Controller<H> {
    /// Reset and bring up the controller, create I/O queue pair 1 and read
    /// namespace 1 geometry.
    pub fn init(mut hal: H) -> Result<Self, NvmeError> {
        let mut alloc = |pages: usize| hal.dma_alloc(pages).ok_or(NvmeError::Dma);
        let admin_sq = alloc(1)?;
        let admin_cq = alloc(1)?;
        let io_sq = alloc(1)?;
        let io_cq = alloc(1)?;
        let prp_list = alloc(1)?;
        let bounce = alloc(BOUNCE_PAGES)?;
        let mut ctrl = Self {
            hal,
            dstrd_shift: 2,
            ready_spins: 1 << 24,
            admin_sq: Queue::new(admin_sq, ADMIN_QUEUE_DEPTH),
            admin_cq: Queue::new(admin_cq, ADMIN_QUEUE_DEPTH),
            io_sq: Queue::new(io_sq, IO_QUEUE_DEPTH),
            io_cq: Queue::new(io_cq, IO_QUEUE_DEPTH),
            prp_list,
            slot_lists: Vec::new(),
            bounce,
            next_cid: 0,
            info: ControllerInfo::default(),
            stats: Stats::default(),
        };
        ctrl.bring_up()?;
        Ok(ctrl)
    }

    pub fn hal_mut(&mut self) -> &mut H {
        &mut self.hal
    }

    fn wait_ready(&mut self, want: bool) -> Result<(), NvmeError> {
        for _ in 0..self.ready_spins {
            let csts = self.hal.mmio_read32(REG_CSTS);
            if csts == u32::MAX {
                return Err(NvmeError::Fatal);
            }
            if ((csts & CSTS_RDY) != 0) == want {
                return Ok(());
            }
            if want && csts & CSTS_CFS != 0 {
                return Err(NvmeError::Fatal);
            }
            self.hal.relax();
        }
        Err(NvmeError::ReadyTimeout)
    }

    /// (Re-)initialize the controller from scratch: disable, program the
    /// admin queues, enable, identify, create I/O queue pair 1.
    pub fn bring_up(&mut self) -> Result<(), NvmeError> {
        let cap = self.hal.mmio_read64(REG_CAP);
        let mqes = (cap & 0xffff) as u16; // 0-based
        let to = ((cap >> 24) & 0xff).max(1);
        self.dstrd_shift = 2 + ((cap >> 32) & 0xf) as u32;
        // CAP.TO is in 500 ms units; bound polling generously by spin count.
        self.ready_spins = (to + 1) << 22;
        let mpsmin = (cap >> 48) & 0xf;
        if mpsmin != 0 {
            return Err(NvmeError::Fatal); // controller cannot do 4 KiB pages
        }
        self.info.version = self.hal.mmio_read32(REG_VS);

        if self.hal.mmio_read32(REG_CC) & 1 != 0 {
            self.hal.mmio_write32(REG_CC, 0);
        }
        self.wait_ready(false)?;

        self.admin_sq.depth = ADMIN_QUEUE_DEPTH.min(mqes.saturating_add(1)).max(2);
        self.admin_cq.depth = self.admin_sq.depth;
        self.io_sq.depth = IO_QUEUE_DEPTH.min(mqes.saturating_add(1)).max(2);
        self.io_cq.depth = self.io_sq.depth;
        for q in [
            &mut self.admin_sq,
            &mut self.admin_cq,
            &mut self.io_sq,
            &mut self.io_cq,
        ] {
            q.index = 0;
            q.phase = true;
            q.rung = 0;
            unsafe { core::ptr::write_bytes(q.mem.virt, 0, PAGE) };
        }
        self.hal.sync_for_device(self.admin_cq.mem.virt, PAGE);
        self.hal.sync_for_device(self.io_cq.mem.virt, PAGE);

        // Mask all interrupts: pure poll mode.
        self.hal.mmio_write32(REG_INTMS, u32::MAX);
        let aqa = (u32::from(self.admin_cq.depth - 1) << 16) | u32::from(self.admin_sq.depth - 1);
        self.hal.mmio_write32(REG_AQA, aqa);
        self.hal.mmio_write64(REG_ASQ, self.admin_sq.mem.phys);
        self.hal.mmio_write64(REG_ACQ, self.admin_cq.mem.phys);
        fence(Ordering::SeqCst);
        self.hal.mmio_write32(REG_CC, CC_ENABLE);
        self.wait_ready(true)?;

        // Identify Controller (CNS = 1).
        let page_phys = self.prp_list.phys;
        self.admin(Command {
            opcode: ADMIN_IDENTIFY,
            nsid: 0,
            prp1: page_phys,
            prp2: 0,
            cdw10: 1,
            cdw11: 0,
            cdw12: 0,
        })?;
        self.hal.sync_for_cpu(self.prp_list.virt, PAGE);
        let id = unsafe { core::slice::from_raw_parts(self.prp_list.virt, PAGE) };
        self.info.vendor_id = u16::from_le_bytes([id[0], id[1]]);
        self.info.serial.copy_from_slice(&id[4..24]);
        self.info.model.copy_from_slice(&id[24..64]);
        let mdts = id[77];
        self.info.max_transfer = if mdts == 0 || mdts >= 12 {
            MAX_PRP_TRANSFER
        } else {
            (PAGE << mdts).min(MAX_PRP_TRANSFER)
        };
        self.info.volatile_write_cache = id[525] & 1 != 0;

        // Create I/O Completion Queue 1 (PC = 1, IEN = 0), then SQ 1 -> CQ 1.
        self.admin(Command {
            opcode: ADMIN_CREATE_IO_CQ,
            nsid: 0,
            prp1: self.io_cq.mem.phys,
            prp2: 0,
            cdw10: (u32::from(self.io_cq.depth - 1) << 16) | 1,
            cdw11: 1,
            cdw12: 0,
        })?;
        self.admin(Command {
            opcode: ADMIN_CREATE_IO_SQ,
            nsid: 0,
            prp1: self.io_sq.mem.phys,
            prp2: 0,
            cdw10: (u32::from(self.io_sq.depth - 1) << 16) | 1,
            cdw11: (1 << 16) | 1,
            cdw12: 0,
        })?;

        // Identify Namespace 1 (CNS = 0).
        unsafe { core::ptr::write_bytes(self.prp_list.virt, 0, PAGE) };
        self.hal.sync_for_device(self.prp_list.virt, PAGE);
        self.admin(Command {
            opcode: ADMIN_IDENTIFY,
            nsid: 1,
            prp1: page_phys,
            prp2: 0,
            cdw10: 0,
            cdw11: 0,
            cdw12: 0,
        })?;
        self.hal.sync_for_cpu(self.prp_list.virt, PAGE);
        let ns = unsafe { core::slice::from_raw_parts(self.prp_list.virt, PAGE) };
        let nsze = u64::from_le_bytes(ns[0..8].try_into().unwrap());
        let flbas = (ns[26] & 0xf) as usize;
        let lbaf = u32::from_le_bytes(ns[128 + flbas * 4..132 + flbas * 4].try_into().unwrap());
        let metadata = lbaf & 0xffff;
        let lbads = (lbaf >> 16) & 0xff;
        if nsze == 0 || metadata != 0 || !(9..=12).contains(&lbads) {
            return Err(NvmeError::Namespace);
        }
        self.info.nsze = nsze;
        self.info.lba_shift = lbads;
        Ok(())
    }

    fn doorbell(&self, qid: u16, completion: bool) -> usize {
        REG_DOORBELL_BASE + ((2 * qid as usize + completion as usize) << self.dstrd_shift)
    }

    fn admin(&mut self, cmd: Command) -> Result<u32, NvmeError> {
        self.submit(0, cmd)
    }

    /// Submit one command on queue pair `qid` and poll its completion.
    fn submit(&mut self, qid: u16, cmd: Command) -> Result<u32, NvmeError> {
        let cid = self.next_cid;
        self.next_cid = self.next_cid.wrapping_add(1);
        let sq_tail_db = self.doorbell(qid, false);
        let cq_head_db = self.doorbell(qid, true);
        let (sq, cq) = if qid == 0 {
            (&mut self.admin_sq, &mut self.admin_cq)
        } else {
            (&mut self.io_sq, &mut self.io_cq)
        };

        let mut sqe = [0u32; 16];
        sqe[0] = u32::from(cmd.opcode) | (u32::from(cid) << 16);
        sqe[1] = cmd.nsid;
        sqe[6] = cmd.prp1 as u32;
        sqe[7] = (cmd.prp1 >> 32) as u32;
        sqe[8] = cmd.prp2 as u32;
        sqe[9] = (cmd.prp2 >> 32) as u32;
        sqe[10] = cmd.cdw10;
        sqe[11] = cmd.cdw11;
        sqe[12] = cmd.cdw12;
        let slot = unsafe { sq.mem.virt.add(usize::from(sq.index) * 64) } as *mut u32;
        for (i, w) in sqe.iter().enumerate() {
            unsafe { core::ptr::write_volatile(slot.add(i), *w) };
        }
        self.hal.sync_for_device(slot as *const u8, 64);
        sq.index = (sq.index + 1) % sq.depth;
        let new_tail = sq.index;
        // SQE stores must be globally visible before the doorbell MMIO write.
        fence(Ordering::SeqCst);
        self.hal.mmio_write32(sq_tail_db, u32::from(new_tail));
        self.stats.commands += 1;
        self.stats.io_doorbells += u64::from(qid != 0);

        let cqe_ptr = unsafe { cq.mem.virt.add(usize::from(cq.index) * 16) } as *mut u32;
        let mut spins: u64 = 0;
        let limit = self.ready_spins.max(1 << 26);
        let dw3 = loop {
            self.hal.sync_for_cpu(cqe_ptr as *mut u8, 16);
            let dw3 = unsafe { core::ptr::read_volatile(cqe_ptr.add(3)) };
            if ((dw3 >> 16) & 1 != 0) == cq.phase {
                break dw3;
            }
            spins += 1;
            if spins >= limit {
                return Err(NvmeError::CommandTimeout);
            }
            if spins & 0xfff == 0 && self.hal.mmio_read32(REG_CSTS) & CSTS_CFS != 0 {
                return Err(NvmeError::Fatal);
            }
            self.hal.relax();
        };
        // Read the rest of the CQE only after observing the phase tag.
        fence(Ordering::Acquire);
        let dw0 = unsafe { core::ptr::read_volatile(cqe_ptr) };
        cq.index += 1;
        if cq.index == cq.depth {
            cq.index = 0;
            cq.phase = !cq.phase;
        }
        // One command is in flight at a time, so the CQ cannot fill: release
        // consumed entries every half queue (1 doorbell MMIO exit per command
        // instead of 2). Admin completions are rare; acknowledge them at once.
        let pending = (cq.index + cq.depth - cq.rung) % cq.depth;
        if qid == 0 || pending >= cq.depth / 2 {
            cq.rung = cq.index;
            fence(Ordering::SeqCst);
            self.hal.mmio_write32(cq_head_db, u32::from(cq.index));
        }
        let status = ((dw3 >> 17) & 0x7ff) as u16;
        if (dw3 & 0xffff) as u16 != cid {
            return Err(NvmeError::Status(0xfff));
        }
        if status != 0 {
            return Err(NvmeError::Status(status & 0x7ff));
        }
        Ok(dw0)
    }

    #[inline]
    pub fn block_size(&self) -> usize {
        1 << self.info.lba_shift
    }

    #[inline]
    pub fn capacity_bytes(&self) -> u64 {
        self.info.nsze << self.info.lba_shift
    }

    fn check_range(&self, lba: u64, bytes: usize) -> Result<u64, NvmeError> {
        let bs = self.block_size();
        if bytes % bs != 0 {
            return Err(NvmeError::Range);
        }
        let n = (bytes / bs) as u64;
        if lba.checked_add(n).is_none_or(|end| end > self.info.nsze) {
            return Err(NvmeError::Range);
        }
        Ok(n)
    }

    /// Read whole blocks starting at `lba` into `buf` (`len % block_size == 0`).
    /// Transfers larger than one command are pipelined ([`Self::read_blocks_pipelined`]).
    pub fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), NvmeError> {
        self.check_range(lba, buf.len())?;
        if buf.len() > self.max_chunk() {
            return self.pipelined(IO_READ, &mut [(lba, buf.as_mut_ptr(), buf.len())]);
        }
        self.transfer(IO_READ, lba, buf.as_mut_ptr(), buf.len())
    }

    /// Write whole blocks starting at `lba` from `data` (`len % block_size == 0`).
    /// Transfers larger than one command are pipelined ([`Self::write_blocks_pipelined`]).
    pub fn write_blocks(&mut self, lba: u64, data: &[u8]) -> Result<(), NvmeError> {
        self.check_range(lba, data.len())?;
        if data.len() > self.max_chunk() {
            return self.pipelined(IO_WRITE, &mut [(lba, data.as_ptr() as *mut u8, data.len())]);
        }
        self.transfer(IO_WRITE, lba, data.as_ptr() as *mut u8, data.len())
    }

    /// [`Self::read_blocks`] split into `MDTS` commands submitted together
    /// (up to [`MAX_INFLIGHT`] per SQ doorbell).
    pub fn read_blocks_pipelined(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), NvmeError> {
        self.check_range(lba, buf.len())?;
        self.pipelined(IO_READ, &mut [(lba, buf.as_mut_ptr(), buf.len())])
    }

    /// [`Self::write_blocks`] split into `MDTS` commands submitted together.
    pub fn write_blocks_pipelined(&mut self, lba: u64, data: &[u8]) -> Result<(), NvmeError> {
        self.check_range(lba, data.len())?;
        self.pipelined(IO_WRITE, &mut [(lba, data.as_ptr() as *mut u8, data.len())])
    }

    /// Read every `(lba, buf)` extent, submitting up to [`MAX_INFLIGHT`]
    /// commands per SQ tail doorbell and reaping completions by `cid`.
    /// Extents that cannot DMA directly (misaligned or untranslatable) fall
    /// back to bounced `QD = 1` commands after the batch ahead of them.
    pub fn read_scatter(&mut self, reqs: &mut [(u64, &mut [u8])]) -> Result<(), NvmeError> {
        self.scatter(IO_READ, reqs.iter_mut().map(|(lba, b)| (*lba, b.as_mut_ptr(), b.len())))
    }

    /// Write every `(lba, data)` extent; see [`Self::read_scatter`].
    pub fn write_scatter(&mut self, reqs: &[(u64, &[u8])]) -> Result<(), NvmeError> {
        self.scatter(IO_WRITE, reqs.iter().map(|(lba, d)| (*lba, d.as_ptr() as *mut u8, d.len())))
    }

    fn pipelined(&mut self, opcode: u8, reqs: &mut [(u64, *mut u8, usize)]) -> Result<(), NvmeError> {
        self.scatter(opcode, reqs.iter().copied())
    }

    /// Bytes per command: `min(MDTS, 65536 blocks)`, whole blocks.
    #[inline]
    fn max_chunk(&self) -> usize {
        let bs = self.block_size();
        (self.info.max_transfer.min(65536 * bs) / bs) * bs
    }

    fn scatter(
        &mut self,
        opcode: u8,
        reqs: impl Iterator<Item = (u64, *mut u8, usize)>,
    ) -> Result<(), NvmeError> {
        let bs = self.block_size();
        let max_chunk = self.max_chunk();
        let device_writes = opcode == IO_READ;
        let mut batch = [IoCmd::EMPTY; MAX_INFLIGHT];
        // Never more commands than free SQ slots.
        let cap = MAX_INFLIGHT.min(usize::from(self.io_sq.depth) - 1);
        let mut n = 0usize;
        for (lba, ptr, len) in reqs {
            self.check_range(lba, len)?;
            let mut done = 0usize;
            let mut lba = lba;
            while done < len {
                let chunk = (len - done).min(max_chunk);
                let addr = ptr as usize + done;
                if n == cap {
                    self.submit_batch(opcode, &batch[..n])?;
                    n = 0;
                }
                match self.direct_prps(n, addr, chunk, device_writes) {
                    Some(prp) => {
                        if let Some(slot) = batch.get_mut(n) {
                            *slot = IoCmd { lba, addr, bytes: chunk, prp };
                        }
                        n += 1;
                    }
                    None => {
                        // Bounced chunks reuse `prp_list` and `bounce`: drain first.
                        if n > 0 {
                            self.submit_batch(opcode, &batch[..n])?;
                            n = 0;
                        }
                        self.transfer(opcode, lba, addr as *mut u8, chunk)?;
                    }
                }
                lba += (chunk / bs) as u64;
                done += chunk;
            }
        }
        if n > 0 {
            self.submit_batch(opcode, &batch[..n])?;
        }
        Ok(())
    }

    /// PRPs for `[addr, addr+len)` straight into caller memory, using batch
    /// slot `slot`'s PRP list page when more than two pages are touched.
    fn direct_prps(&mut self, slot: usize, addr: usize, len: usize, device_writes: bool) -> Option<PrpPair> {
        if addr & 3 != 0 {
            return None;
        }
        let list = if prp_page_count(addr, len) <= 2 {
            None
        } else if slot == 0 {
            Some(self.prp_list)
        } else {
            while self.slot_lists.len() < slot {
                let page = self.hal.dma_alloc(1)?;
                self.slot_lists.push(page);
            }
            self.slot_lists.get(slot - 1).copied()
        };
        let mut empty: [u64; 0] = [];
        let (entries, list_phys) = match list {
            // SAFETY: a driver-owned 4 KiB DMA page, not aliased while building.
            Some(r) => (unsafe { core::slice::from_raw_parts_mut(r.virt as *mut u64, PAGE / 8) }, r.phys),
            None => (&mut empty[..], 0),
        };
        let hal = &mut self.hal;
        let prp = build_prps(addr, len, entries, list_phys, |v| hal.dma_translate(v, device_writes))?;
        if let Some(r) = list {
            self.hal.sync_for_device(r.virt, PAGE);
        }
        Some(prp)
    }

    /// Write `cmds` into the I/O SQ, publish them with one fence + one tail
    /// doorbell, then reap all completions (any order) by command identifier.
    fn submit_batch(&mut self, opcode: u8, cmds: &[IoCmd]) -> Result<(), NvmeError> {
        let n = cmds.len();
        if n == 0 {
            return Ok(());
        }
        let device_writes = opcode == IO_READ;
        if !device_writes {
            for c in cmds {
                self.hal.sync_for_device(c.addr as *const u8, c.bytes);
            }
        }
        let sq_tail_db = self.doorbell(1, false);
        let cq_head_db = self.doorbell(1, true);
        // Released CQ slots must cover every completion of this batch.
        {
            let cq = &mut self.io_cq;
            let unreleased = usize::from((cq.index + cq.depth - cq.rung) % cq.depth);
            if unreleased + n > usize::from(cq.depth) - 1 {
                cq.rung = cq.index;
                fence(Ordering::SeqCst);
                self.hal.mmio_write32(cq_head_db, u32::from(cq.index));
            }
        }
        let base_cid = self.next_cid;
        self.next_cid = self.next_cid.wrapping_add(n as u16);
        let lba_shift = self.info.lba_shift;
        for (i, c) in cmds.iter().enumerate() {
            let sq = &mut self.io_sq;
            let nlb = (c.bytes >> lba_shift) as u32 - 1;
            let sqe = [
                u32::from(opcode) | (u32::from(base_cid.wrapping_add(i as u16)) << 16),
                1,
                0,
                0,
                0,
                0,
                c.prp.prp1 as u32,
                (c.prp.prp1 >> 32) as u32,
                c.prp.prp2 as u32,
                (c.prp.prp2 >> 32) as u32,
                c.lba as u32,
                (c.lba >> 32) as u32,
                nlb & 0xffff,
                0,
                0,
                0,
            ];
            // SAFETY: `index < depth` entries of 64 B inside the SQ page.
            let slot = unsafe { sq.mem.virt.add(usize::from(sq.index) * 64) } as *mut u32;
            for (w, v) in sqe.iter().enumerate() {
                unsafe { core::ptr::write_volatile(slot.add(w), *v) };
            }
            sq.index = (sq.index + 1) % sq.depth;
            self.hal.sync_for_device(slot as *const u8, 64);
        }
        // Every SQE store is visible before the single tail doorbell.
        fence(Ordering::SeqCst);
        self.hal.mmio_write32(sq_tail_db, u32::from(self.io_sq.index));
        self.stats.commands += n as u64;
        self.stats.io_doorbells += 1;
        self.stats.batches += 1;
        self.stats.max_batch = self.stats.max_batch.max(n as u32);

        // Reap n completions in arrival order, matching each by cid.
        let mut done: u32 = 0;
        let mut first_err: Option<NvmeError> = None;
        let limit = self.ready_spins.max(1 << 26);
        for reaped in 0..n {
            let cq = &mut self.io_cq;
            let cqe_ptr = unsafe { cq.mem.virt.add(usize::from(cq.index) * 16) } as *mut u32;
            let mut spins: u64 = 0;
            let dw3 = loop {
                self.hal.sync_for_cpu(cqe_ptr as *mut u8, 16);
                let dw3 = unsafe { core::ptr::read_volatile(cqe_ptr.add(3)) };
                if ((dw3 >> 16) & 1 != 0) == self.io_cq.phase {
                    break dw3;
                }
                spins += 1;
                if spins >= limit {
                    return Err(NvmeError::CommandTimeout);
                }
                if spins & 0xfff == 0 && self.hal.mmio_read32(REG_CSTS) & CSTS_CFS != 0 {
                    return Err(NvmeError::Fatal);
                }
                self.hal.relax();
            };
            fence(Ordering::Acquire);
            let cq = &mut self.io_cq;
            cq.index += 1;
            if cq.index == cq.depth {
                cq.index = 0;
                cq.phase = !cq.phase;
            }
            let idx = (dw3 as u16).wrapping_sub(base_cid) as usize;
            let bit = 1u32 << (idx & 31);
            if idx >= n || done & bit != 0 {
                first_err.get_or_insert(NvmeError::Status(0xfff));
                continue;
            }
            done |= bit;
            if idx != reaped {
                self.stats.out_of_order += 1;
            }
            let status = ((dw3 >> 17) & 0x7ff) as u16;
            if status != 0 {
                first_err.get_or_insert(NvmeError::Status(status));
            }
        }
        // Deferred CQ head doorbell: release consumed entries every half queue.
        let cq = &mut self.io_cq;
        if (cq.index + cq.depth - cq.rung) % cq.depth >= cq.depth / 2 {
            cq.rung = cq.index;
            fence(Ordering::SeqCst);
            self.hal.mmio_write32(cq_head_db, u32::from(cq.index));
        }
        if let Some(e) = first_err {
            return Err(e);
        }
        for c in cmds {
            if device_writes {
                self.hal.sync_for_cpu(c.addr as *mut u8, c.bytes);
            }
            self.stats.zero_copy_bytes += c.bytes as u64;
        }
        Ok(())
    }

    /// NVMe `Flush` (`0x00`): commit the volatile write cache to media.
    pub fn flush(&mut self) -> Result<(), NvmeError> {
        self.stats.flushes += 1;
        self.submit(
            1,
            Command {
                opcode: IO_FLUSH,
                nsid: 1,
                prp1: 0,
                prp2: 0,
                cdw10: 0,
                cdw11: 0,
                cdw12: 0,
            },
        )
        .map(|_| ())
    }

    fn rw_command(&mut self, opcode: u8, lba: u64, bytes: usize, prp: PrpPair) -> Result<(), NvmeError> {
        let nlb = (bytes >> self.info.lba_shift) as u32 - 1;
        self.submit(
            1,
            Command {
                opcode,
                nsid: 1,
                prp1: prp.prp1,
                prp2: prp.prp2,
                cdw10: lba as u32,
                cdw11: (lba >> 32) as u32,
                cdw12: nlb & 0xffff,
            },
        )
        .map(|_| ())
    }

    /// Split into ≤ `max_transfer` (and ≤ 65536-block) commands; each chunk
    /// DMAs directly to/from `ptr` when every page translates, else bounces.
    fn transfer(&mut self, opcode: u8, mut lba: u64, ptr: *mut u8, len: usize) -> Result<(), NvmeError> {
        let bs = self.block_size();
        let max_chunk = self.max_chunk();
        let device_writes = opcode == IO_READ;
        let mut done = 0usize;
        while done < len {
            let chunk = (len - done).min(max_chunk);
            let addr = ptr as usize + done;
            let list = unsafe {
                core::slice::from_raw_parts_mut(self.prp_list.virt as *mut u64, PAGE / 8)
            };
            let list_phys = self.prp_list.phys;
            let hal = &mut self.hal;
            let direct = if addr & 3 == 0 {
                build_prps(addr, chunk, list, list_phys, |v| hal.dma_translate(v, device_writes))
            } else {
                None
            };
            match direct {
                Some(prp) => {
                    if prp_page_count(addr, chunk) > 2 {
                        self.hal.sync_for_device(self.prp_list.virt, PAGE);
                    }
                    if !device_writes {
                        self.hal.sync_for_device(addr as *const u8, chunk);
                    }
                    self.rw_command(opcode, lba, chunk, prp)?;
                    if device_writes {
                        self.hal.sync_for_cpu(addr as *mut u8, chunk);
                    }
                    self.stats.zero_copy_bytes += chunk as u64;
                    lba += (chunk / bs) as u64;
                    done += chunk;
                }
                None => {
                    // Bounce at most `BOUNCE_BYTES` (contiguous pages) per command.
                    let chunk = chunk.min(BOUNCE_BYTES / bs * bs);
                    let bounce = self.bounce;
                    let prp = PrpPair {
                        prp1: bounce.phys,
                        prp2: if chunk > PAGE { self.prp_list.phys } else { 0 },
                    };
                    if chunk > 2 * PAGE {
                        for i in 1..prp_page_count(0, chunk) {
                            list[i - 1] = bounce.phys + (i * PAGE) as u64;
                        }
                        self.hal.sync_for_device(self.prp_list.virt, PAGE);
                    }
                    let prp = if chunk > PAGE && chunk <= 2 * PAGE {
                        PrpPair {
                            prp1: bounce.phys,
                            prp2: bounce.phys + PAGE as u64,
                        }
                    } else {
                        prp
                    };
                    if !device_writes {
                        unsafe { core::ptr::copy_nonoverlapping(addr as *const u8, bounce.virt, chunk) };
                        self.hal.sync_for_device(bounce.virt, chunk);
                    }
                    self.rw_command(opcode, lba, chunk, prp)?;
                    if device_writes {
                        self.hal.sync_for_cpu(bounce.virt, chunk);
                        unsafe { core::ptr::copy_nonoverlapping(bounce.virt, addr as *mut u8, chunk) };
                    }
                    self.stats.bounce_bytes += chunk as u64;
                    lba += (chunk / bs) as u64;
                    done += chunk;
                }
            }
        }
        Ok(())
    }
}

impl<H: Hal> BlockDevice for Controller<H> {
    fn block_size(&self) -> usize {
        Controller::block_size(self)
    }
    fn num_blocks(&self) -> u64 {
        self.info.nsze
    }
    fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), IoError> {
        Ok(Controller::read_blocks(self, lba, buf)?)
    }
    fn write_blocks(&mut self, lba: u64, data: &[u8]) -> Result<(), IoError> {
        Ok(Controller::write_blocks(self, lba, data)?)
    }
    fn read_scatter(&mut self, reqs: &mut [(u64, &mut [u8])]) -> Result<(), IoError> {
        Ok(Controller::read_scatter(self, reqs)?)
    }
    fn write_scatter(&mut self, reqs: &[(u64, &[u8])]) -> Result<(), IoError> {
        Ok(Controller::write_scatter(self, reqs)?)
    }
    fn flush(&mut self) -> Result<(), IoError> {
        Ok(Controller::flush(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prp_single_page_with_offset() {
        let mut list = [0u64; 512];
        let p = build_prps(0x1_0010, 512, &mut list, 0xdead_0000, |v| Some(v as u64 + 0x100_0000))
            .unwrap();
        assert_eq!(p, PrpPair { prp1: 0x101_0010, prp2: 0 });
    }

    #[test]
    fn prp_two_pages_unaligned_start_uses_page_aligned_prp2() {
        let mut list = [0u64; 512];
        // Starts 0x200 before a page boundary, crosses into the next page.
        let p = build_prps(0x2_0e00, 0x400, &mut list, 0, |v| Some((v as u64) ^ 0x4000_0000)).unwrap();
        assert_eq!(p.prp1, 0x4002_0e00);
        assert_eq!(p.prp2, 0x4002_1000);
        assert_eq!(prp_page_count(0x2_0e00, 0x400), 2);
    }

    #[test]
    fn prp_list_for_scattered_pages() {
        let mut list = [0u64; 512];
        // Pages map in reverse physical order (non-contiguous backing).
        let translate = |v: usize| {
            let page = (v - 0x10_0000) / PAGE;
            Some(0x9000_0000 - (page as u64) * 0x1_0000 + (v & (PAGE - 1)) as u64)
        };
        let p = build_prps(0x10_0000, 5 * PAGE, &mut list, 0x7000, translate).unwrap();
        assert_eq!(p.prp1, 0x9000_0000);
        assert_eq!(p.prp2, 0x7000);
        assert_eq!(&list[..4], &[0x8fff_0000, 0x8ffe_0000, 0x8ffd_0000, 0x8ffc_0000]);
    }

    #[test]
    fn prp_rejects_unaligned_and_untranslatable() {
        let mut list = [0u64; 512];
        assert!(build_prps(0x1001, 512, &mut list, 0, |v| Some(v as u64)).is_none());
        assert!(build_prps(0x1000, 3 * PAGE, &mut list, 0, |v| (v < 0x2000).then_some(v as u64)).is_none());
        // 2 MiB + offset needs 513 pages -> 512 list entries: fits exactly.
        assert!(build_prps(0x200, MAX_PRP_TRANSFER, &mut list, 0, |v| Some(v as u64)).is_some());
        assert!(build_prps(0x200, MAX_PRP_TRANSFER + PAGE, &mut list, 0, |v| Some(v as u64)).is_none());
    }

    // ----------------------------------------------------------------------
    // In-process mock controller: identity-mapped DMA, admin + one I/O queue
    // pair, completions posted in reverse order within each doorbell batch.

    use std::vec;
    use std::vec::Vec;

    #[derive(Default, Clone, Copy)]
    struct MockQ {
        base: u64,
        size: u32,
        head: u32,
        tail: u32,
        phase: bool,
    }

    struct Mock {
        disk: Vec<u8>,
        lba_shift: u32,
        mdts: u8,
        reverse: bool,
        /// LBAs whose commands fail with `SC_INTERNAL_ERROR`.
        fail_lba: Option<u64>,
        /// Virtual pages [lo, hi) that do not translate (force bounce).
        untranslatable: Option<(usize, usize)>,
        cc: u32,
        aqa: u32,
        asq: u64,
        acq: u64,
        sq: [MockQ; 2],
        cq: [MockQ; 2],
        io_doorbells: u64,
        batch_sizes: Vec<usize>,
        allocs: Vec<(usize, usize)>,
    }

    impl Mock {
        fn new(bytes: usize, lba_shift: u32, mdts: u8) -> Self {
            Mock {
                disk: (0..bytes).map(|i| (i as u32).wrapping_mul(2654435761).to_le_bytes()[1]).collect(),
                lba_shift,
                mdts,
                reverse: true,
                fail_lba: None,
                untranslatable: None,
                cc: 0,
                aqa: 0,
                asq: 0,
                acq: 0,
                sq: [MockQ::default(); 2],
                cq: [MockQ::default(); 2],
                io_doorbells: 0,
                batch_sizes: Vec::new(),
                allocs: Vec::new(),
            }
        }

        fn mem(addr: u64, len: usize) -> &'static mut [u8] {
            unsafe { core::slice::from_raw_parts_mut(addr as *mut u8, len) }
        }

        fn prp_pages(cmd: &[u32; 16], len: usize) -> Vec<(u64, usize)> {
            let prp1 = u64::from(cmd[6]) | (u64::from(cmd[7]) << 32);
            let prp2 = u64::from(cmd[8]) | (u64::from(cmd[9]) << 32);
            let first = len.min(PAGE - (prp1 as usize & (PAGE - 1)));
            let mut out = vec![(prp1, first)];
            let mut left = len - first;
            if left == 0 {
                return out;
            }
            if left <= PAGE {
                assert_eq!(prp2 & 0xfff, 0, "PRP2 page aligned");
                out.push((prp2, left));
                return out;
            }
            let list = Self::mem(prp2, PAGE);
            let mut i = 0;
            while left > 0 {
                let e = u64::from_le_bytes(list[i * 8..i * 8 + 8].try_into().unwrap());
                assert_eq!(e & 0xfff, 0);
                let n = left.min(PAGE);
                out.push((e, n));
                left -= n;
                i += 1;
            }
            out
        }

        fn post(&mut self, q: usize, sq_head: u32, cid: u32, status: u16, dw0: u32) {
            let cq = &mut self.cq[q];
            assert_ne!((cq.tail + 1) % cq.size, cq.head, "CQ{q} overflow: driver released too few entries");
            let e = Self::mem(cq.base + u64::from(cq.tail) * 16, 16);
            e[0..4].copy_from_slice(&dw0.to_le_bytes());
            e[8..12].copy_from_slice(&(sq_head | ((q as u32) << 16)).to_le_bytes());
            let dw3 = (cid & 0xffff) | (u32::from(cq.phase) << 16) | (u32::from(status) << 17);
            e[12..16].copy_from_slice(&dw3.to_le_bytes());
            cq.tail += 1;
            if cq.tail == cq.size {
                cq.tail = 0;
                cq.phase = !cq.phase;
            }
        }

        fn exec(&mut self, q: usize, cmd: &[u32; 16]) -> (u16, u32) {
            let opc = cmd[0] as u8;
            if q == 0 {
                match opc {
                    ADMIN_IDENTIFY => {
                        let page = Self::mem(u64::from(cmd[6]) | (u64::from(cmd[7]) << 32), PAGE);
                        page.fill(0);
                        if cmd[10] & 0xff == 1 {
                            page[0] = 0x36;
                            page[1] = 0x1b;
                            page[77] = self.mdts;
                        } else {
                            let nsze = (self.disk.len() >> self.lba_shift) as u64;
                            page[0..8].copy_from_slice(&nsze.to_le_bytes());
                            page[128..132].copy_from_slice(&(self.lba_shift << 16).to_le_bytes());
                        }
                        (0, 0)
                    }
                    ADMIN_CREATE_IO_CQ => {
                        self.cq[1] = MockQ {
                            base: u64::from(cmd[6]) | (u64::from(cmd[7]) << 32),
                            size: (cmd[10] >> 16) + 1,
                            phase: true,
                            ..MockQ::default()
                        };
                        (0, 0)
                    }
                    ADMIN_CREATE_IO_SQ => {
                        self.sq[1] = MockQ {
                            base: u64::from(cmd[6]) | (u64::from(cmd[7]) << 32),
                            size: (cmd[10] >> 16) + 1,
                            ..MockQ::default()
                        };
                        (0, 0)
                    }
                    _ => (1, 0),
                }
            } else {
                let lba = u64::from(cmd[10]) | (u64::from(cmd[11]) << 32);
                let bytes = ((cmd[12] & 0xffff) as usize + 1) << self.lba_shift;
                assert!(bytes <= PAGE << self.mdts, "command exceeds MDTS");
                if self.fail_lba == Some(lba) {
                    return (0x06, 0);
                }
                let mut off = (lba as usize) << self.lba_shift;
                for (addr, n) in Self::prp_pages(cmd, bytes) {
                    let m = Self::mem(addr, n);
                    match opc {
                        IO_READ => m.copy_from_slice(&self.disk[off..off + n]),
                        IO_WRITE => self.disk[off..off + n].copy_from_slice(m),
                        _ => return (1, 0),
                    }
                    off += n;
                }
                (0, 0)
            }
        }

        fn ring_sq(&mut self, q: usize, tail: u32) {
            self.sq[q].tail = tail;
            let mut done = Vec::new();
            while self.sq[q].head != self.sq[q].tail {
                let sq = self.sq[q];
                let raw = Self::mem(sq.base + u64::from(sq.head) * 64, 64);
                let mut cmd = [0u32; 16];
                for (i, w) in cmd.iter_mut().enumerate() {
                    *w = u32::from_le_bytes(raw[i * 4..i * 4 + 4].try_into().unwrap());
                }
                self.sq[q].head = (sq.head + 1) % sq.size;
                let (st, dw0) = self.exec(q, &cmd);
                done.push((self.sq[q].head, cmd[0] >> 16, st, dw0));
            }
            if q == 1 {
                self.io_doorbells += 1;
                self.batch_sizes.push(done.len());
                if self.reverse {
                    done.reverse();
                }
            }
            for (head, cid, st, dw0) in done {
                self.post(q, head, cid, st, dw0);
            }
        }
    }

    impl Hal for Mock {
        fn mmio_read32(&mut self, off: usize) -> u32 {
            match off {
                // MQES = 63, CQR, TO = 1, DSTRD = 0, MPSMIN = 0.
                REG_CAP => 63 | (1 << 16) | (1 << 24),
                0x04 => 0,
                REG_VS => 0x0001_0400,
                REG_CC => self.cc,
                REG_CSTS => self.cc & 1,
                _ => 0,
            }
        }
        fn mmio_write32(&mut self, off: usize, val: u32) {
            match off {
                REG_CC => {
                    self.cc = val;
                    if val & 1 == 1 {
                        let depth = (self.aqa & 0xfff) + 1;
                        self.sq[0] = MockQ { base: self.asq, size: depth, ..MockQ::default() };
                        self.cq[0] = MockQ { base: self.acq, size: depth, phase: true, ..MockQ::default() };
                    } else {
                        self.sq = [MockQ::default(); 2];
                        self.cq = [MockQ::default(); 2];
                    }
                }
                REG_AQA => self.aqa = val,
                REG_ASQ => self.asq = (self.asq & !0xffff_ffff) | u64::from(val),
                0x2c => self.asq = (self.asq & 0xffff_ffff) | (u64::from(val) << 32),
                REG_ACQ => self.acq = (self.acq & !0xffff_ffff) | u64::from(val),
                0x34 => self.acq = (self.acq & 0xffff_ffff) | (u64::from(val) << 32),
                0x1000 => self.ring_sq(0, val),
                0x1004 => self.cq[0].head = val,
                0x1008 => self.ring_sq(1, val),
                0x100c => self.cq[1].head = val,
                _ => {}
            }
        }
        fn dma_alloc(&mut self, pages: usize) -> Option<DmaRegion> {
            let layout = std::alloc::Layout::from_size_align(pages * PAGE, PAGE).ok()?;
            let virt = unsafe { std::alloc::alloc_zeroed(layout) };
            self.allocs.push((virt as usize, pages));
            Some(DmaRegion { virt, phys: virt as u64, len: pages * PAGE })
        }
        fn dma_free(&mut self, r: DmaRegion) {
            let layout = std::alloc::Layout::from_size_align(r.len, PAGE).unwrap();
            unsafe { std::alloc::dealloc(r.virt, layout) };
        }
        fn dma_translate(&mut self, virt: usize, _device_writes: bool) -> Option<u64> {
            match self.untranslatable {
                Some((lo, hi)) if (lo..hi).contains(&virt) => None,
                _ => Some(virt as u64),
            }
        }
    }

    fn mock_ctrl(bytes: usize, lba_shift: u32, mdts: u8) -> Controller<Mock> {
        Controller::init(Mock::new(bytes, lba_shift, mdts)).expect("mock bring-up")
    }

    /// 4 KiB-aligned host buffer (identity-mapped DMA).
    fn aligned(len: usize) -> (std::boxed::Box<[u8]>, usize) {
        let raw = vec![0u8; len + PAGE].into_boxed_slice();
        let off = raw.as_ptr().align_offset(PAGE);
        (raw, off)
    }

    #[test]
    fn qd32_read_scatter_one_doorbell_out_of_order_cid_matching() {
        let mut c = mock_ctrl(8 << 20, 12, 5);
        let base = c.hal_mut().io_doorbells;
        let (mut raw, off) = aligned(32 * PAGE);
        let lbas: Vec<u64> = (0..32u64).map(|i| (i * 37 + 5) % 2000).collect();
        {
            let buf = &mut raw[off..off + 32 * PAGE];
            let mut reqs: Vec<(u64, &mut [u8])> = lbas.iter().copied().zip(buf.chunks_mut(PAGE)).collect();
            c.read_scatter(&mut reqs).unwrap();
        }
        let m = c.hal_mut();
        assert_eq!(m.io_doorbells - base, 1, "32 commands, one SQ doorbell");
        assert_eq!(m.batch_sizes.last(), Some(&32));
        for (i, lba) in lbas.iter().enumerate() {
            let want = &m.disk[(*lba as usize) << 12..((*lba as usize) << 12) + PAGE];
            assert_eq!(&raw[off + i * PAGE..off + (i + 1) * PAGE], want, "extent {i} (lba {lba})");
        }
        assert_eq!(c.stats.max_batch, 32);
        assert!(c.stats.out_of_order >= 30, "reverse completions matched by cid: {}", c.stats.out_of_order);
        assert_eq!(c.stats.bounce_bytes, 0);
    }

    #[test]
    fn write_scatter_over_qd32_splits_batches_and_round_trips() {
        let mut c = mock_ctrl(8 << 20, 9, 5);
        let base = c.hal_mut().io_doorbells;
        // 40 extents of 1..4 KiB (512 B LBAs) at scattered LBAs.
        let mut data = Vec::new();
        let mut extents = Vec::new();
        let (mut raw, off) = aligned(40 * 4 * PAGE);
        for i in 0..40usize {
            let len = 512 * (1 + i % 8);
            let lba = (i as u64 * 97) % 15000;
            let at = off + i * 4 * PAGE;
            for (j, b) in raw[at..at + len].iter_mut().enumerate() {
                *b = (i * 31 + j) as u8;
            }
            extents.push((lba, at, len));
        }
        {
            let reqs: Vec<(u64, &[u8])> = extents.iter().map(|&(lba, at, len)| (lba, &raw[at..at + len])).collect();
            c.write_scatter(&reqs).unwrap();
            data.extend(reqs.iter().map(|(_, d)| d.to_vec()));
        }
        let m = c.hal_mut();
        assert_eq!(m.io_doorbells - base, 2, "40 commands = 32 + 8");
        // Extents may overlap: the last writer of each byte wins.
        let mut shadow = vec![None::<u8>; 15000 * 512 + 8 * 512];
        for ((lba, _, len), want) in extents.iter().zip(&data) {
            for j in 0..*len {
                shadow[(*lba as usize) * 512 + j] = Some(want[j]);
            }
        }
        for (i, s) in shadow.iter().enumerate() {
            if let Some(b) = s {
                assert_eq!(m.disk[i], *b, "byte {i}");
            }
        }
    }

    #[test]
    fn multi_mdts_transfer_is_pipelined_with_per_slot_prp_lists() {
        // MDTS = 2: 16 KiB (4 pages, PRP list) per command.
        let mut c = mock_ctrl(8 << 20, 9, 2);
        assert_eq!(c.info.max_transfer, 4 * PAGE);
        let base = c.hal_mut().io_doorbells;
        let (mut raw, off) = aligned(1 << 20);
        let buf = &mut raw[off..off + (512 << 10)];
        c.read_blocks(64, buf).unwrap();
        assert_eq!(c.hal_mut().io_doorbells - base, 1, "512 KiB = 32 x 16 KiB in one doorbell");
        assert_eq!(&buf[..], &c.hal_mut().disk[64 * 512..64 * 512 + (512 << 10)]);
        assert_eq!(c.slot_lists.len(), 31, "one PRP list page per extra slot");
        // 1 MiB + 4 KiB write: 65 commands -> 3 doorbells; read back with an
        // unaligned (4-byte) start.
        let (mut src, so) = aligned((1 << 20) + 2 * PAGE);
        for (i, b) in src.iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        let at = so + 4;
        let n = (1 << 20) + PAGE;
        let base = c.hal_mut().io_doorbells;
        c.write_blocks(4096, &src[at..at + n]).unwrap();
        assert_eq!(c.hal_mut().io_doorbells - base, 3);
        assert_eq!(&c.hal_mut().disk[4096 * 512..4096 * 512 + n], &src[at..at + n]);
        assert_eq!(c.slot_lists.len(), 31, "slot lists are reused, bounded by MAX_INFLIGHT");
        assert_eq!(c.stats.bounce_bytes, 0);
    }

    #[test]
    fn completion_queue_wraps_many_times_without_overflow() {
        let mut c = mock_ctrl(4 << 20, 12, 0);
        let (mut raw, off) = aligned(32 * PAGE);
        for round in 0..40u64 {
            let n = 1 + (round as usize * 7) % 32;
            let buf = &mut raw[off..off + n * PAGE];
            let mut reqs: Vec<(u64, &mut [u8])> =
                buf.chunks_mut(PAGE).enumerate().map(|(i, b)| ((round * 13 + i as u64 * 3) % 1000, b)).collect();
            c.read_scatter(&mut reqs).unwrap();
            let lbas: Vec<u64> = reqs.iter().map(|r| r.0).collect();
            drop(reqs);
            for (i, lba) in lbas.iter().enumerate() {
                let want = &c.hal_mut().disk[(*lba as usize) << 12..((*lba as usize) << 12) + PAGE];
                assert_eq!(&raw[off + i * PAGE..off + (i + 1) * PAGE], want);
            }
            // Interleave QD = 1 commands (deferred CQ head doorbells).
            c.read_blocks(round, &mut raw[off..off + PAGE]).unwrap();
        }
        assert!(c.stats.commands > 64 * 5, "CQ phase flipped several times");
    }

    #[test]
    fn scatter_bounces_untranslatable_extents_and_reports_errors() {
        let mut c = mock_ctrl(4 << 20, 12, 5);
        let (mut raw, off) = aligned(8 * PAGE);
        let start = raw.as_ptr() as usize + off;
        // Extent 2 lives in an untranslatable page: it bounces at QD = 1.
        c.hal_mut().untranslatable = Some((start + 2 * PAGE, start + 3 * PAGE));
        let base = c.hal_mut().io_doorbells;
        {
            let buf = &mut raw[off..off + 8 * PAGE];
            let mut reqs: Vec<(u64, &mut [u8])> =
                buf.chunks_mut(PAGE).enumerate().map(|(i, b)| (100 + 2 * i as u64, b)).collect();
            c.read_scatter(&mut reqs).unwrap();
        }
        // batch [0,1] + bounce [2] + batch [3..8]
        assert_eq!(c.hal_mut().io_doorbells - base, 3);
        assert_eq!(c.stats.bounce_bytes, PAGE as u64);
        for i in 0..8usize {
            let lba = 100 + 2 * i;
            assert_eq!(&raw[off + i * PAGE..off + (i + 1) * PAGE], &c.hal_mut().disk[lba << 12..(lba << 12) + PAGE]);
        }
        // A failing command in the middle of a batch: error, queue stays usable.
        c.hal_mut().untranslatable = None;
        c.hal_mut().fail_lba = Some(203);
        {
            let buf = &mut raw[off..off + 4 * PAGE];
            let mut reqs: Vec<(u64, &mut [u8])> =
                buf.chunks_mut(PAGE).enumerate().map(|(i, b)| (201 + i as u64, b)).collect();
            assert_eq!(c.read_scatter(&mut reqs), Err(NvmeError::Status(0x06)));
        }
        c.hal_mut().fail_lba = None;
        c.read_blocks(203, &mut raw[off..off + PAGE]).unwrap();
        assert_eq!(&raw[off..off + PAGE], &c.hal_mut().disk[203 << 12..(203 << 12) + PAGE]);
    }

    // ----------------------------------------------------------------------
    // QEMU `-device nvme` (qtest) with QD > 1: caller buffers inside a
    // QEMU-RAM DMA region translate, so batches go straight to the device.

    /// `QtestHal` plus caller-visible data regions whose host shadows are
    /// 4 KiB aligned (virtual and guest-physical page offsets agree, as they
    /// do under real paging) and synchronized here.
    struct DmaQtest {
        inner: crate::qtest::QtestHal,
        q: std::rc::Rc<std::cell::RefCell<crate::qtest::Qtest>>,
        data: Vec<DmaRegion>,
    }

    impl DmaQtest {
        fn alloc_data(&mut self, pages: usize) -> DmaRegion {
            let gpa = self.inner.dma_alloc(pages).unwrap().phys;
            let layout = std::alloc::Layout::from_size_align(pages * PAGE, PAGE).unwrap();
            let virt = unsafe { std::alloc::alloc_zeroed(layout) };
            let r = DmaRegion { virt, phys: gpa, len: pages * PAGE };
            self.data.push(r);
            r
        }
        fn data_gpa(&self, virt: usize, len: usize) -> Option<u64> {
            self.data
                .iter()
                .find(|r| virt >= r.virt as usize && virt + len <= r.virt as usize + r.len)
                .map(|r| r.phys + (virt - r.virt as usize) as u64)
        }
    }

    impl Drop for DmaQtest {
        fn drop(&mut self) {
            for r in self.data.drain(..) {
                let layout = std::alloc::Layout::from_size_align(r.len, PAGE).unwrap();
                unsafe { std::alloc::dealloc(r.virt, layout) };
            }
        }
    }

    impl Hal for DmaQtest {
        fn mmio_read32(&mut self, off: usize) -> u32 {
            self.inner.mmio_read32(off)
        }
        fn mmio_write32(&mut self, off: usize, val: u32) {
            self.inner.mmio_write32(off, val)
        }
        fn dma_alloc(&mut self, pages: usize) -> Option<DmaRegion> {
            self.inner.dma_alloc(pages)
        }
        fn dma_free(&mut self, region: DmaRegion) {
            self.inner.dma_free(region)
        }
        fn dma_translate(&mut self, virt: usize, _device_writes: bool) -> Option<u64> {
            self.data_gpa(virt, 1)
        }
        fn sync_for_device(&mut self, virt: *const u8, len: usize) {
            match self.data_gpa(virt as usize, len) {
                Some(gpa) => self.q.borrow_mut().write_mem(gpa, unsafe { core::slice::from_raw_parts(virt, len) }),
                None => self.inner.sync_for_device(virt, len),
            }
        }
        fn sync_for_cpu(&mut self, virt: *mut u8, len: usize) {
            match self.data_gpa(virt as usize, len) {
                Some(gpa) => self.q.borrow_mut().read_mem(gpa, unsafe { core::slice::from_raw_parts_mut(virt, len) }),
                None => self.inner.sync_for_cpu(virt, len),
            }
        }
        fn relax(&mut self) {
            self.inner.relax()
        }
    }

    #[test]
    fn qemu_reference_nvme_qd32_scatter_and_multi_mdts() {
        use crate::qtest::{Qtest, QtestCfg, QtestHal, find_tool};
        use std::cell::RefCell;
        use std::rc::Rc;
        let Some(qemu) = find_tool("qemu-system-x86_64") else {
            std::eprintln!("SKIP: qemu-system-x86_64 not installed");
            return;
        };
        let img = std::env::temp_dir().join(std::format!("offs-nvme-qd32-{}.img", std::process::id()));
        std::fs::File::create(&img).unwrap().set_len(16 << 20).unwrap();
        let (writes, big) = {
            let q = Rc::new(RefCell::new(Qtest::spawn(&qemu, &img)));
            let mut cfg = QtestCfg(q.clone());
            let f = crate::pci::find_nvme(&mut cfg, 4).expect("QEMU NVMe function");
            let (bar, _) = crate::pci::enable_bar0(&mut cfg, f.bdf, crate::pci::DEFAULT_BAR0_GPA).unwrap();
            let hal = DmaQtest { inner: QtestHal::new(q.clone(), bar), q: q.clone(), data: Vec::new() };
            let mut c = Controller::init(hal).expect("QEMU bring-up");
            let mdts = c.info.max_transfer;
            // 32 x 4 KiB extents + a 2 x MDTS transfer, all in QEMU RAM.
            let small = c.hal_mut().alloc_data(32);
            let large = c.hal_mut().alloc_data(2 * mdts / PAGE);
            let s = unsafe { core::slice::from_raw_parts_mut(small.virt, small.len) };
            for (i, b) in s.iter_mut().enumerate() {
                *b = (i as u32).wrapping_mul(2654435761).to_le_bytes()[2];
            }
            let lbas: Vec<u64> = (0..32u64).map(|i| (i * 131 + 7) % 30000 / 8 * 8).collect();
            let writes: Vec<(u64, Vec<u8>)> = lbas.iter().zip(s.chunks(PAGE)).map(|(l, d)| (*l, d.to_vec())).collect();
            let before = c.stats;
            {
                let reqs: Vec<(u64, &[u8])> = lbas.iter().copied().zip(s.chunks(PAGE)).collect();
                c.write_scatter(&reqs).unwrap();
            }
            assert_eq!(c.stats.io_doorbells - before.io_doorbells, 1, "32 writes, one SQ doorbell");
            assert_eq!(c.stats.max_batch, 32);
            s.fill(0);
            c.hal_mut().sync_for_device(s.as_ptr(), s.len()); // reads must overwrite QEMU RAM
            let before = c.stats;
            {
                let mut reqs: Vec<(u64, &mut [u8])> = lbas.iter().copied().zip(s.chunks_mut(PAGE)).collect();
                c.read_scatter(&mut reqs).unwrap();
            }
            assert_eq!(c.stats.io_doorbells - before.io_doorbells, 1, "32 reads, one SQ doorbell");
            for ((_, want), got) in writes.iter().zip(s.chunks(PAGE)) {
                assert_eq!(got, &want[..]);
            }
            // Multi-MDTS: one 2 x MDTS write and read, each one doorbell.
            let l = unsafe { core::slice::from_raw_parts_mut(large.virt, large.len) };
            for (i, b) in l.iter_mut().enumerate() {
                *b = (i % 253) as u8;
            }
            let big = l.to_vec();
            let before = c.stats;
            c.write_blocks((4 << 20) / 512, l).unwrap();
            c.flush().unwrap();
            l.fill(0);
            c.hal_mut().sync_for_device(l.as_ptr(), l.len());
            c.read_blocks((4 << 20) / 512, l).unwrap();
            assert_eq!(c.stats.io_doorbells - before.io_doorbells, 3, "write batch + flush + read batch");
            assert_eq!(&l[..], &big[..]);
            assert_eq!(c.stats.bounce_bytes, 0);
            std::eprintln!(
                "QEMU QD32: mdts={} KiB commands={} doorbells={} batches={} max_batch={} out_of_order={}",
                mdts >> 10,
                c.stats.commands,
                c.stats.io_doorbells,
                c.stats.batches,
                c.stats.max_batch,
                c.stats.out_of_order
            );
            c.flush().unwrap();
            (writes, big)
        };
        // QEMU's image agrees, byte for byte.
        let disk = std::fs::read(&img).unwrap();
        for (lba, want) in &writes {
            let at = *lba as usize * 512;
            assert_eq!(&disk[at..at + PAGE], &want[..], "lba {lba}");
        }
        assert_eq!(&disk[4 << 20..(4 << 20) + big.len()], &big[..]);
        let _ = std::fs::remove_file(&img);
    }
}
