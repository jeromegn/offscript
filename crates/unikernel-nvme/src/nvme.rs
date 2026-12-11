//! NVMe 1.4 poll-mode controller driver: one admin queue pair, one I/O queue
//! pair, synchronous submit + phase-tag polling, zero-copy PRP1/PRP2/PRP-list
//! DMA with a 16 KiB bounce buffer for misaligned transfers.

use core::sync::atomic::{Ordering, fence};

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
    /// Identify / PRP list scratch page.
    prp_list: DmaRegion,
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
    }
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
    pub fn read_blocks(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), NvmeError> {
        self.check_range(lba, buf.len())?;
        self.transfer(IO_READ, lba, buf.as_mut_ptr(), buf.len())
    }

    /// Write whole blocks starting at `lba` from `data` (`len % block_size == 0`).
    pub fn write_blocks(&mut self, lba: u64, data: &[u8]) -> Result<(), NvmeError> {
        self.check_range(lba, data.len())?;
        self.transfer(IO_WRITE, lba, data.as_ptr() as *mut u8, data.len())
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
        let max_chunk = (self.info.max_transfer.min(65536 * bs) / bs) * bs;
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
}
