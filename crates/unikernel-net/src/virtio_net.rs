//! Poll-mode PCI `virtio-net` driver: modern virtio 1.0 (`0x1AF4:0x1041`,
//! or a transitional `0x1AF4:0x1000` exposing the vendor capabilities) and
//! legacy virtio 0.9.5 (transitional I/O `BAR0`).
//!
//! The device is found by scanning PCI configuration space through the
//! `0xCF8`/`0xCFC` mechanism. When the function carries the virtio 1.0
//! `COMMON`/`NOTIFY`/`ISR`/`DEVICE` capabilities (and the platform can map
//! MMIO uncached), the driver negotiates `VIRTIO_F_VERSION_1` and programs
//! the memory BAR (12-byte `virtio_net_hdr_v1`, 64-bit queue addresses,
//! queues shrunk to [`MODERN_QUEUE_SIZE`]); otherwise it falls back to the
//! legacy I/O `BAR0` register file (10-byte header, `QUEUE_PFN`). QEMU's
//! `virtio-net-pci` (transitional or `disable-legacy=on`) and the
//! `unikernel-vmm` emulator (legacy, modern or both) are all handled.
//!
//! Memory model (all allocated once, when `FLAG_RING0_NET` brings the stack
//! up; nothing lives in `.data`/`.bss`):
//!
//! - two virtqueues (`RX` = 0, `TX` = 1) in page-aligned, physically
//!   contiguous allocations (checked with the platform's `virt_to_phys`);
//! - [`RX_BUFS`] receive and [`TX_BUFS`] transmit buffers of [`BUF_SIZE`]
//!   bytes, 2 KiB-aligned so none crosses a page; their physical addresses
//!   are translated once at setup.
//!
//! Steady-state receive and transmit perform no heap allocation and no
//! address translation: a received frame is handed to `smoltcp` in place and
//! its buffer is re-posted when the token is consumed; a transmitted frame is
//! written straight into a free TX buffer. Doorbells (`QUEUE_NOTIFY`, one
//! `OUT` each) are batched: [`VirtioNet::flush`] kicks each queue at most
//! once per stack poll, and only when the device has not set
//! `VRING_USED_F_NO_NOTIFY`.

use alloc::alloc::{Layout, alloc_zeroed, dealloc};
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{Ordering, fence};

use smoltcp::phy::{self, DeviceCapabilities, Medium};
use smoltcp::time::Instant;

pub const VIRTIO_VENDOR: u16 = 0x1af4;
/// Transitional virtio-net (legacy I/O BAR0 + optional modern capabilities).
pub const VIRTIO_NET_TRANSITIONAL: u16 = 0x1000;
/// Modern-only virtio-net (`0x1040 + VIRTIO_ID_NET`).
pub const VIRTIO_NET_MODERN: u16 = 0x1041;
/// Physical address given to an unprogrammed modern memory BAR (no
/// firmware ran) when the control page names none.
pub const DEFAULT_MODERN_BAR_GPA: u64 = 0xfe01_0000;

// Virtio 1.0 PCI capability types (`cfg_type`, vendor capability 0x09).
pub const CAP_COMMON_CFG: u8 = 1;
pub const CAP_NOTIFY_CFG: u8 = 2;
pub const CAP_ISR_CFG: u8 = 3;
pub const CAP_DEVICE_CFG: u8 = 4;

// `virtio_pci_common_cfg` offsets.
pub const COMMON_DFSELECT: usize = 0x00;
pub const COMMON_DF: usize = 0x04;
pub const COMMON_GFSELECT: usize = 0x08;
pub const COMMON_GF: usize = 0x0c;
pub const COMMON_NUM_QUEUES: usize = 0x12;
pub const COMMON_STATUS: usize = 0x14;
pub const COMMON_Q_SELECT: usize = 0x16;
pub const COMMON_Q_SIZE: usize = 0x18;
pub const COMMON_Q_ENABLE: usize = 0x1c;
pub const COMMON_Q_NOFF: usize = 0x1e;
pub const COMMON_Q_DESC: usize = 0x20;
pub const COMMON_Q_AVAIL: usize = 0x28;
pub const COMMON_Q_USED: usize = 0x30;
/// Bytes of `virtio_pci_common_cfg` the driver touches.
pub const COMMON_CFG_LEN: u32 = 0x38;

/// The VMM's fixed modern BAR layout (used with an explicit
/// `virtio_net_mmio_gpa` and no PCI function).
pub const FIXED_COMMON_OFF: u32 = 0x0000;
pub const FIXED_ISR_OFF: u32 = 0x1000;
pub const FIXED_DEVICE_OFF: u32 = 0x2000;
pub const FIXED_NOTIFY_OFF: u32 = 0x3000;
pub const FIXED_NOTIFY_MULT: u32 = 4;
pub const FIXED_BAR_LEN: u32 = 0x4000;

// Legacy virtio-pci I/O register offsets (no MSI-X).
pub const REG_DEVICE_FEATURES: u16 = 0x00;
pub const REG_GUEST_FEATURES: u16 = 0x04;
pub const REG_QUEUE_PFN: u16 = 0x08;
pub const REG_QUEUE_SIZE: u16 = 0x0c;
pub const REG_QUEUE_SELECT: u16 = 0x0e;
pub const REG_QUEUE_NOTIFY: u16 = 0x10;
pub const REG_STATUS: u16 = 0x12;
pub const REG_ISR: u16 = 0x13;
pub const REG_CONFIG: u16 = 0x14;

/// Offscript VMM extension window at the top of a 256-byte I/O `BAR0`
/// (absent on QEMU, whose legacy BAR is smaller): extra DER trust anchors the
/// (already fully trusted) VMM provisions for the TLS client, e.g. a test CA.
/// `PROV_MAGIC` reads [`PROV_MAGIC_VALUE`]; reading `PROV_LEN` returns the
/// blob length and rewinds the cursor; each `PROV_DATA` 32-bit read returns
/// the next 4 blob bytes (little-endian). The blob is a sequence of
/// `u32 len (LE) || DER certificate` records.
pub const PROV_MAGIC: u16 = 0xf0;
pub const PROV_LEN: u16 = 0xf4;
pub const PROV_DATA: u16 = 0xf8;
pub const PROV_MAGIC_VALUE: u32 = u32::from_le_bytes(*b"OFTA");
/// Upper bound accepted for the provisioned trust-anchor blob.
pub const PROV_MAX_LEN: usize = 64 << 10;

pub const STATUS_ACKNOWLEDGE: u8 = 1;
pub const STATUS_DRIVER: u8 = 2;
pub const STATUS_DRIVER_OK: u8 = 4;
pub const STATUS_FEATURES_OK: u8 = 8;
pub const STATUS_FAILED: u8 = 128;

pub const F_MAC: u32 = 1 << 5;
pub const F_STATUS: u32 = 1 << 16;
/// `VIRTIO_F_VERSION_1` (feature bit 32 = bit 0 of the high word).
pub const F_HI_VERSION_1: u32 = 1 << 0;

pub const VRING_DESC_F_NEXT: u16 = 1;
pub const VRING_DESC_F_WRITE: u16 = 2;
pub const VRING_AVAIL_F_NO_INTERRUPT: u16 = 1;
pub const VRING_USED_F_NO_NOTIFY: u16 = 1;

/// Legacy `virtio_net_hdr` without `VIRTIO_NET_F_MRG_RXBUF` / `VERSION_1`.
pub const NET_HDR_LEN: usize = 10;
/// `virtio_net_hdr_v1` (`num_buffers` is always present with `VERSION_1`).
pub const NET_HDR_V1_LEN: usize = 12;
/// Modern queue size requested (legacy devices fix their own size).
pub const MODERN_QUEUE_SIZE: u16 = 64;
/// One Ethernet frame (1514 B) plus the header, rounded to a power of two.
pub const BUF_SIZE: usize = 2048;
pub const RX_BUFS: usize = 64;
pub const TX_BUFS: usize = 32;
pub const MTU: usize = 1514;

const PAGE: usize = 4096;
const QUEUE_ALIGN: usize = 4096;

/// Byte layout of a legacy split virtqueue of `size` entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueLayout {
    pub avail_off: usize,
    pub used_off: usize,
    pub total: usize,
}

impl QueueLayout {
    pub const fn new(size: usize) -> Self {
        let avail_off = 16 * size;
        let avail_end = avail_off + 6 + 2 * size;
        let used_off = (avail_end + QUEUE_ALIGN - 1) & !(QUEUE_ALIGN - 1);
        let used_len = 6 + 8 * size;
        let total = used_off + ((used_len + QUEUE_ALIGN - 1) & !(QUEUE_ALIGN - 1));
        Self {
            avail_off,
            used_off,
            total,
        }
    }
}

// ---------------------------------------------------------------------------
// Port I/O + PCI configuration mechanism #1
// ---------------------------------------------------------------------------

#[inline(always)]
unsafe fn outb(port: u16, v: u8) {
    unsafe {
        core::arch::asm!("out dx, al", in("dx") port, in("al") v, options(nostack, preserves_flags))
    }
}
#[inline(always)]
unsafe fn outw(port: u16, v: u16) {
    unsafe {
        core::arch::asm!("out dx, ax", in("dx") port, in("ax") v, options(nostack, preserves_flags))
    }
}
#[inline(always)]
unsafe fn outl(port: u16, v: u32) {
    unsafe {
        core::arch::asm!("out dx, eax", in("dx") port, in("eax") v, options(nostack, preserves_flags))
    }
}
#[inline(always)]
unsafe fn inb(port: u16) -> u8 {
    let v: u8;
    unsafe {
        core::arch::asm!("in al, dx", in("dx") port, out("al") v, options(nostack, preserves_flags))
    }
    v
}
#[inline(always)]
unsafe fn inw(port: u16) -> u16 {
    let v: u16;
    unsafe {
        core::arch::asm!("in ax, dx", in("dx") port, out("ax") v, options(nostack, preserves_flags))
    }
    v
}
#[inline(always)]
unsafe fn inl(port: u16) -> u32 {
    let v: u32;
    unsafe {
        core::arch::asm!("in eax, dx", in("dx") port, out("eax") v, options(nostack, preserves_flags))
    }
    v
}

const PCI_ADDR: u16 = 0xcf8;
const PCI_DATA: u16 = 0xcfc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PciAddress {
    pub bus: u8,
    pub dev: u8,
    pub func: u8,
}

impl PciAddress {
    #[inline]
    pub fn config_address(self, off: u8) -> u32 {
        0x8000_0000
            | (u32::from(self.bus) << 16)
            | (u32::from(self.dev) << 11)
            | (u32::from(self.func) << 8)
            | u32::from(off & 0xfc)
    }

    unsafe fn read32(self, off: u8) -> u32 {
        unsafe {
            outl(PCI_ADDR, self.config_address(off));
            inl(PCI_DATA)
        }
    }

    unsafe fn read8(self, off: u8) -> u8 {
        (unsafe { self.read32(off) } >> (8 * u32::from(off & 3))) as u8
    }

    unsafe fn read16(self, off: u8) -> u16 {
        (unsafe { self.read32(off) } >> (8 * u32::from(off & 2))) as u16
    }

    unsafe fn write32(self, off: u8, v: u32) {
        unsafe {
            outl(PCI_ADDR, self.config_address(off));
            outl(PCI_DATA, v);
        }
    }

    unsafe fn write16(self, off: u8, v: u16) {
        unsafe {
            outl(PCI_ADDR, self.config_address(off));
            outw(PCI_DATA + u16::from(off & 2), v);
        }
    }
}

/// One virtio 1.0 configuration structure: `length` bytes at `offset`
/// into the memory BAR `bar`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CapLoc {
    pub bar: u8,
    pub offset: u32,
    pub length: u32,
}

/// The virtio 1.0 capabilities of a function plus its memory BAR bases.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModernCaps {
    pub common: CapLoc,
    pub notify: CapLoc,
    pub isr: CapLoc,
    pub device: CapLoc,
    pub notify_mult: u32,
    /// Physical base of each memory BAR the capabilities use.
    pub bar_phys: [u64; 6],
}

impl ModernCaps {
    /// The VMM's fixed layout at `base` (no PCI function to read caps from).
    pub fn fixed(base: u64) -> Self {
        let loc = |offset, length| CapLoc {
            bar: 0,
            offset,
            length,
        };
        let mut bar_phys = [0u64; 6];
        bar_phys[0] = base;
        Self {
            common: loc(FIXED_COMMON_OFF, 0x1000),
            notify: loc(FIXED_NOTIFY_OFF, 0x1000),
            isr: loc(FIXED_ISR_OFF, 0x1000),
            device: loc(FIXED_DEVICE_OFF, 0x1000),
            notify_mult: FIXED_NOTIFY_MULT,
            bar_phys,
        }
    }
}

/// A probed virtio-net function.
#[derive(Clone, Copy, Debug)]
pub struct PciVirtioNet {
    /// `None` for a capability layout given by the control page alone.
    pub addr: Option<PciAddress>,
    pub device_id: u16,
    /// Legacy I/O `BAR0` (`0` = none, i.e. modern-only).
    pub io_base: u16,
    /// Decoded `BAR0` size in bytes (`0x100` on `unikernel-vmm`).
    pub io_len: u32,
    /// Virtio 1.0 capabilities, when present.
    pub modern: Option<ModernCaps>,
}

/// Parse the virtio vendor capabilities of `a` (`None` without COMMON +
/// NOTIFY + ISR + DEVICE).
unsafe fn read_caps(a: PciAddress) -> Option<ModernCaps> {
    let status = unsafe { a.read16(0x06) };
    if status & 0x10 == 0 {
        return None;
    }
    let mut caps = ModernCaps::default();
    let mut seen = 0u8;
    let mut ptr = unsafe { a.read8(0x34) } & 0xfc;
    let mut guard = 0;
    while ptr >= 0x40 && guard < 48 {
        guard += 1;
        let head = unsafe { a.read32(ptr) };
        let (id, next, cfg_type) = (head as u8, (head >> 8) as u8, (head >> 24) as u8);
        if id == 0x09 && (CAP_COMMON_CFG..=CAP_DEVICE_CFG).contains(&cfg_type) {
            let loc = CapLoc {
                bar: unsafe { a.read8(ptr + 4) },
                offset: unsafe { a.read32(ptr + 8) },
                length: unsafe { a.read32(ptr + 12) },
            };
            // The first capability of each type is the preferred one.
            if loc.bar < 6 && seen & (1 << cfg_type) == 0 {
                seen |= 1 << cfg_type;
                match cfg_type {
                    CAP_COMMON_CFG => caps.common = loc,
                    CAP_NOTIFY_CFG => {
                        caps.notify = loc;
                        caps.notify_mult = unsafe { a.read32(ptr + 16) };
                    }
                    CAP_ISR_CFG => caps.isr = loc,
                    _ => caps.device = loc,
                }
            }
        }
        ptr = next & 0xfc;
    }
    (seen == 0b1_1110).then_some(caps)
}

/// Physical base of memory BAR `i`, programming an unassigned one at
/// `assign` (32-bit or 64-bit BARs; `None` for I/O BARs).
unsafe fn memory_bar(a: PciAddress, i: u8, assign: u64) -> Option<u64> {
    let off = 0x10 + 4 * i;
    let lo = unsafe { a.read32(off) };
    if lo & 1 != 0 {
        return None;
    }
    let is64 = (lo >> 1) & 3 == 2;
    let hi = if is64 && i < 5 { unsafe { a.read32(off + 4) } } else { 0 };
    let base = (u64::from(hi) << 32) | u64::from(lo & !0xf);
    if base != 0 {
        return Some(base);
    }
    unsafe {
        a.write32(off, assign as u32);
        if is64 && i < 5 {
            a.write32(off + 4, (assign >> 32) as u32);
        }
    }
    Some(assign)
}

/// Scan PCI buses `0..max_bus` for a virtio-net function and enable its
/// decoding and bus mastering. `mmio_override` (the control page's
/// `virtio_net_mmio_gpa`) replaces the modern BAR address; with no PCI
/// function found it selects the VMM's fixed modern layout at that address.
///
/// # Safety
/// Performs raw port I/O (and may program a BAR); Ring 0 only, and only on
/// a platform that emulates PCI configuration mechanism #1.
pub unsafe fn probe(max_bus: u8, mmio_override: u64) -> Option<PciVirtioNet> {
    for bus in 0..max_bus {
        for dev in 0..32u8 {
            let f0 = PciAddress { bus, dev, func: 0 };
            let id = unsafe { f0.read32(0x00) };
            if id & 0xffff == 0xffff {
                continue;
            }
            let multi = unsafe { (f0.read32(0x0c) >> 16) & 0x80 != 0 };
            for func in 0..if multi { 8u8 } else { 1 } {
                let a = PciAddress { bus, dev, func };
                let id = if func == 0 {
                    id
                } else {
                    unsafe { a.read32(0x00) }
                };
                let device_id = (id >> 16) as u16;
                if (id & 0xffff) as u16 != VIRTIO_VENDOR
                    || !matches!(device_id, VIRTIO_NET_TRANSITIONAL | VIRTIO_NET_MODERN)
                {
                    continue;
                }
                // Decoding off while BARs are sized / assigned.
                unsafe { a.write16(0x04, 0) };
                let bar0 = unsafe { a.read32(0x10) };
                let (io_base, io_len) = if bar0 & 1 == 1 {
                    let len = unsafe {
                        a.write32(0x10, 0xffff_ffff);
                        let mask = a.read32(0x10) & !0x3;
                        a.write32(0x10, bar0);
                        (!mask).wrapping_add(1) & 0xffff
                    };
                    ((bar0 & 0xfffc) as u16, len)
                } else {
                    (0, 0)
                };
                let mut modern = unsafe { read_caps(a) };
                if let Some(caps) = modern.as_mut() {
                    let assign = if mmio_override != 0 {
                        mmio_override
                    } else {
                        DEFAULT_MODERN_BAR_GPA
                    };
                    let mut ok = true;
                    for loc in [caps.common, caps.notify, caps.isr, caps.device] {
                        let b = loc.bar as usize;
                        if caps.bar_phys[b] == 0 {
                            match unsafe { memory_bar(a, loc.bar, assign) } {
                                Some(base) => caps.bar_phys[b] = base,
                                None => ok = false,
                            }
                        }
                    }
                    if mmio_override != 0 {
                        let b = caps.common.bar as usize;
                        caps.bar_phys[b] = mmio_override;
                    }
                    if !ok {
                        modern = None;
                    }
                }
                if io_base == 0 && modern.is_none() {
                    unsafe { a.write16(0x04, 0x0007) };
                    continue;
                }
                // Command: I/O space + memory space + bus master.
                unsafe { a.write16(0x04, 0x0007) };
                return Some(PciVirtioNet {
                    addr: Some(a),
                    device_id,
                    io_base,
                    io_len,
                    modern,
                });
            }
        }
    }
    (mmio_override != 0).then(|| PciVirtioNet {
        addr: None,
        device_id: VIRTIO_NET_MODERN,
        io_base: 0,
        io_len: 0,
        modern: Some(ModernCaps::fixed(mmio_override)),
    })
}

// ---------------------------------------------------------------------------
// Split virtqueue
// ---------------------------------------------------------------------------

struct Region {
    ptr: *mut u8,
    layout: Layout,
}

impl Region {
    fn new(len: usize, align: usize) -> Option<Self> {
        let layout = Layout::from_size_align(len, align).ok()?;
        let ptr = unsafe { alloc_zeroed(layout) };
        (!ptr.is_null()).then_some(Self { ptr, layout })
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        unsafe { dealloc(self.ptr, self.layout) };
    }
}

/// Translate `[va, va+len)` and require physical contiguity.
fn contiguous_phys(va: *const u8, len: usize, virt_to_phys: fn(u64) -> Option<u64>) -> Option<u64> {
    let base = virt_to_phys(va as u64)?;
    let mut off = PAGE - (va as usize & (PAGE - 1));
    while off < len {
        if virt_to_phys(va as u64 + off as u64)? != base + off as u64 {
            return None;
        }
        off += PAGE;
    }
    Some(base)
}

/// Register access: legacy I/O `BAR0` or mapped virtio 1.0 structures.
#[derive(Clone, Copy)]
enum Regs {
    Legacy {
        io: u16,
    },
    Modern {
        common: *mut u8,
        isr: *mut u8,
        device: *mut u8,
        device_len: u32,
        /// Doorbell address of queue 0 / 1.
        notify: [*mut u16; 2],
    },
}

#[inline(always)]
unsafe fn mmio_r8(p: *mut u8, off: usize) -> u8 {
    unsafe { read_volatile(p.add(off)) }
}
#[inline(always)]
unsafe fn mmio_r16(p: *mut u8, off: usize) -> u16 {
    unsafe { read_volatile(p.add(off) as *const u16) }
}
#[inline(always)]
unsafe fn mmio_r32(p: *mut u8, off: usize) -> u32 {
    unsafe { read_volatile(p.add(off) as *const u32) }
}
#[inline(always)]
unsafe fn mmio_w8(p: *mut u8, off: usize, v: u8) {
    unsafe { write_volatile(p.add(off), v) }
}
#[inline(always)]
unsafe fn mmio_w16(p: *mut u8, off: usize, v: u16) {
    unsafe { write_volatile(p.add(off) as *mut u16, v) }
}
#[inline(always)]
unsafe fn mmio_w32(p: *mut u8, off: usize, v: u32) {
    unsafe { write_volatile(p.add(off) as *mut u32, v) }
}
#[inline(always)]
unsafe fn mmio_w64(p: *mut u8, off: usize, v: u64) {
    // Two 32-bit halves (the virtio 1.0 common-config access rule).
    unsafe {
        mmio_w32(p, off, v as u32);
        mmio_w32(p, off + 4, (v >> 32) as u32);
    }
}

impl Regs {
    unsafe fn set_status(self, v: u8) {
        match self {
            Regs::Legacy { io } => unsafe { outb(io + REG_STATUS, v) },
            Regs::Modern { common, .. } => unsafe { mmio_w8(common, COMMON_STATUS, v) },
        }
    }

    unsafe fn status(self) -> u8 {
        match self {
            Regs::Legacy { io } => unsafe { inb(io + REG_STATUS) },
            Regs::Modern { common, .. } => unsafe { mmio_r8(common, COMMON_STATUS) },
        }
    }

    unsafe fn notify(self, queue: u16) {
        match self {
            Regs::Legacy { io } => unsafe { outw(io + REG_QUEUE_NOTIFY, queue) },
            Regs::Modern { notify, .. } => unsafe { write_volatile(notify[queue as usize & 1], queue) },
        }
    }

    unsafe fn isr(self) -> u8 {
        match self {
            Regs::Legacy { io } => unsafe { inb(io + REG_ISR) },
            Regs::Modern { isr, .. } => unsafe { mmio_r8(isr, 0) },
        }
    }

    /// Byte `off` of the device-specific configuration.
    unsafe fn config8(self, off: usize) -> u8 {
        match self {
            Regs::Legacy { io } => unsafe { inb(io + REG_CONFIG + off as u16) },
            Regs::Modern { device, .. } => unsafe { mmio_r8(device, off) },
        }
    }

    unsafe fn config16(self, off: usize) -> u16 {
        match self {
            Regs::Legacy { io } => unsafe { inw(io + REG_CONFIG + off as u16) },
            Regs::Modern { device, .. } => unsafe { mmio_r16(device, off) },
        }
    }
}

struct Queue {
    mem: Region,
    size: u16,
    layout: QueueLayout,
    phys: u64,
    /// Shadow of `avail.idx` (the driver is its only writer).
    avail_idx: u16,
    last_used: u16,
    kick: bool,
}

impl Queue {
    fn new(size: u16, virt_to_phys: fn(u64) -> Option<u64>) -> Option<Self> {
        let layout = QueueLayout::new(size as usize);
        let mem = Region::new(layout.total, PAGE)?;
        let phys = contiguous_phys(mem.ptr, layout.total, virt_to_phys)?;
        let q = Self {
            mem,
            size,
            layout,
            phys,
            avail_idx: 0,
            last_used: 0,
            kick: false,
        };
        // Polling driver: suppress device interrupts.
        unsafe { write_volatile(q.avail_flags(), VRING_AVAIL_F_NO_INTERRUPT) };
        Some(q)
    }

    #[inline]
    fn desc(&self, i: u16) -> *mut u8 {
        unsafe { self.mem.ptr.add(16 * i as usize) }
    }

    #[inline]
    fn avail_flags(&self) -> *mut u16 {
        unsafe { self.mem.ptr.add(self.layout.avail_off) as *mut u16 }
    }

    #[inline]
    fn avail_idx_ptr(&self) -> *mut u16 {
        unsafe { self.mem.ptr.add(self.layout.avail_off + 2) as *mut u16 }
    }

    #[inline]
    fn avail_ring(&self, slot: u16) -> *mut u16 {
        unsafe {
            self.mem
                .ptr
                .add(self.layout.avail_off + 4 + 2 * slot as usize) as *mut u16
        }
    }

    #[inline]
    fn used_flags(&self) -> u16 {
        unsafe { read_volatile(self.mem.ptr.add(self.layout.used_off) as *const u16) }
    }

    #[inline]
    fn used_idx(&self) -> u16 {
        unsafe { read_volatile(self.mem.ptr.add(self.layout.used_off + 2) as *const u16) }
    }

    #[inline]
    fn used_elem(&self, slot: u16) -> (u32, u32) {
        unsafe {
            let p = self
                .mem
                .ptr
                .add(self.layout.used_off + 4 + 8 * slot as usize);
            (
                read_volatile(p as *const u32),
                read_volatile(p.add(4) as *const u32),
            )
        }
    }

    fn set_desc(&self, i: u16, addr: u64, len: u32, flags: u16) {
        unsafe {
            let d = self.desc(i);
            write_volatile(d as *mut u64, addr);
            write_volatile(d.add(8) as *mut u32, len);
            write_volatile(d.add(12) as *mut u16, flags);
            write_volatile(d.add(14) as *mut u16, 0);
        }
    }

    /// Make descriptor chain head `id` available (published by `publish`).
    #[inline]
    fn push_avail(&mut self, id: u16) {
        unsafe { write_volatile(self.avail_ring(self.avail_idx % self.size), id) };
        self.avail_idx = self.avail_idx.wrapping_add(1);
    }

    #[inline]
    fn publish(&mut self) {
        // Descriptor + ring writes must be visible before the new index.
        fence(Ordering::Release);
        unsafe { write_volatile(self.avail_idx_ptr(), self.avail_idx) };
        self.kick = true;
    }

    /// Next completed element, if any.
    #[inline]
    fn pop_used(&mut self) -> Option<(u32, u32)> {
        if self.used_idx() == self.last_used {
            return None;
        }
        fence(Ordering::Acquire);
        let e = self.used_elem(self.last_used % self.size);
        self.last_used = self.last_used.wrapping_add(1);
        Some(e)
    }
}

// ---------------------------------------------------------------------------
// Driver
// ---------------------------------------------------------------------------

struct RxRing {
    q: Queue,
    bufs: Region,
    hdr_len: usize,
    count: u16,
    frames: u64,
    bytes: u64,
}

struct TxRing {
    q: Queue,
    bufs: Region,
    phys: [u64; TX_BUFS],
    free: Vec<u16>,
    hdr_len: usize,
    frames: u64,
    bytes: u64,
}

impl TxRing {
    fn reclaim(&mut self) {
        while let Some((id, _)) = self.q.pop_used() {
            if (id as usize) < TX_BUFS {
                self.free.push(id as u16);
            }
        }
    }
}

pub struct VirtioNet {
    regs: Regs,
    pci: PciVirtioNet,
    mac: [u8; 6],
    rx: RxRing,
    tx: TxRing,
    kicks: u64,
    waits: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DriverStats {
    pub rx_frames: u64,
    pub tx_frames: u64,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub kicks: u64,
    pub waits: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitError {
    NoDevice,
    QueueUnavailable,
    OutOfMemory,
    NotContiguous,
    /// The device refused the feature set (`FEATURES_OK` did not stick).
    FeaturesRejected,
    /// A virtio 1.0 BAR could not be mapped.
    MapFailed,
}

/// Map `[phys, phys+len)` uncached into the kernel address space.
pub type MapMmio = fn(u64, usize) -> Option<*mut u8>;

impl VirtioNet {
    /// Reset and bring up `pci` with RX/TX virtqueues: virtio 1.0 when
    /// the function has the modern capabilities and `map_mmio` is given,
    /// the legacy I/O `BAR0` otherwise.
    ///
    /// # Safety
    /// Ring 0 port / MMIO access on a probed device; `virt_to_phys` must
    /// return the device-visible (DMA) address for heap memory.
    pub unsafe fn new(
        pci: PciVirtioNet,
        virt_to_phys: fn(u64) -> Option<u64>,
        map_mmio: Option<MapMmio>,
    ) -> Result<Self, InitError> {
        if let (Some(caps), Some(map)) = (pci.modern, map_mmio) {
            match unsafe { Self::new_modern(pci, caps, virt_to_phys, map) } {
                Ok(dev) => return Ok(dev),
                Err(e) if pci.io_base == 0 => return Err(e),
                Err(_) => {} // transitional: fall back to legacy
            }
        }
        if pci.io_base == 0 {
            return Err(InitError::NoDevice);
        }
        unsafe { Self::new_legacy(pci, virt_to_phys) }
    }

    /// `true` when running the virtio 1.0 transport.
    pub fn is_modern(&self) -> bool {
        matches!(self.regs, Regs::Modern { .. })
    }

    unsafe fn new_legacy(pci: PciVirtioNet, virt_to_phys: fn(u64) -> Option<u64>) -> Result<Self, InitError> {
        let io = pci.io_base;
        let regs = Regs::Legacy { io };
        unsafe {
            regs.set_status(0);
            regs.set_status(STATUS_ACKNOWLEDGE);
            regs.set_status(STATUS_ACKNOWLEDGE | STATUS_DRIVER);
            let offered = inl(io + REG_DEVICE_FEATURES);
            outl(io + REG_GUEST_FEATURES, offered & (F_MAC | F_STATUS));
        }
        let fail = |e| {
            unsafe { regs.set_status(STATUS_FAILED) };
            e
        };
        let rx_q = unsafe { Self::setup_legacy_queue(io, 0, virt_to_phys) }.map_err(fail)?;
        let tx_q = unsafe { Self::setup_legacy_queue(io, 1, virt_to_phys) }.map_err(fail)?;
        unsafe { Self::finish(pci, regs, rx_q, tx_q, NET_HDR_LEN, virt_to_phys) }.map_err(fail)
    }

    unsafe fn new_modern(
        pci: PciVirtioNet,
        caps: ModernCaps,
        virt_to_phys: fn(u64) -> Option<u64>,
        map: MapMmio,
    ) -> Result<Self, InitError> {
        let map_loc = |loc: CapLoc, min: u32| -> Result<*mut u8, InitError> {
            let base = caps.bar_phys[loc.bar as usize];
            if base == 0 {
                return Err(InitError::MapFailed);
            }
            map(base + u64::from(loc.offset), loc.length.max(min) as usize).ok_or(InitError::MapFailed)
        };
        let common = map_loc(caps.common, COMMON_CFG_LEN)?;
        let isr = map_loc(caps.isr, 1)?;
        let device = map_loc(caps.device, 8)?;
        let notify_base = map_loc(caps.notify, 2)?;
        let mut regs = Regs::Modern {
            common,
            isr,
            device,
            device_len: caps.device.length,
            notify: [notify_base as *mut u16; 2],
        };
        unsafe {
            regs.set_status(0);
            // Reset completes when the status reads back 0.
            let mut spins = 0u32;
            while regs.status() != 0 && spins < 1_000_000 {
                spins += 1;
                core::hint::spin_loop();
            }
            regs.set_status(STATUS_ACKNOWLEDGE);
            regs.set_status(STATUS_ACKNOWLEDGE | STATUS_DRIVER);
            mmio_w32(common, COMMON_DFSELECT, 0);
            let lo = mmio_r32(common, COMMON_DF);
            mmio_w32(common, COMMON_DFSELECT, 1);
            let hi = mmio_r32(common, COMMON_DF);
            if hi & F_HI_VERSION_1 == 0 {
                regs.set_status(STATUS_FAILED);
                return Err(InitError::FeaturesRejected);
            }
            mmio_w32(common, COMMON_GFSELECT, 0);
            mmio_w32(common, COMMON_GF, lo & (F_MAC | F_STATUS));
            mmio_w32(common, COMMON_GFSELECT, 1);
            mmio_w32(common, COMMON_GF, F_HI_VERSION_1);
            regs.set_status(STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK);
            if regs.status() & STATUS_FEATURES_OK == 0 {
                regs.set_status(STATUS_FAILED);
                return Err(InitError::FeaturesRejected);
            }
            if mmio_r16(common, COMMON_NUM_QUEUES) < 2 {
                regs.set_status(STATUS_FAILED);
                return Err(InitError::QueueUnavailable);
            }
        }
        // (`regs` is `Copy`: the status register is the same in every copy.)
        let fail = move |e| {
            unsafe { regs.set_status(STATUS_FAILED) };
            e
        };
        let mut queues = [None, None];
        for (i, slot) in queues.iter_mut().enumerate() {
            let (q, noff) = unsafe { Self::setup_modern_queue(common, i as u16, virt_to_phys) }.map_err(fail)?;
            if let Regs::Modern { notify, .. } = &mut regs {
                let off = u64::from(noff) * u64::from(caps.notify_mult);
                if off + 2 > u64::from(caps.notify.length.max(2)) {
                    return Err(fail(InitError::QueueUnavailable));
                }
                notify[i] = unsafe { notify_base.add(off as usize) } as *mut u16;
            }
            *slot = Some(q);
        }
        let [Some(rx_q), Some(tx_q)] = queues else {
            return Err(fail(InitError::QueueUnavailable));
        };
        unsafe { Self::finish(pci, regs, rx_q, tx_q, NET_HDR_V1_LEN, virt_to_phys) }.map_err(fail)
    }

    /// Post the RX buffers, set up TX, read the MAC and go `DRIVER_OK`.
    unsafe fn finish(
        pci: PciVirtioNet,
        regs: Regs,
        rx_q: Queue,
        tx_q: Queue,
        hdr_len: usize,
        virt_to_phys: fn(u64) -> Option<u64>,
    ) -> Result<Self, InitError> {
        let rx_count = RX_BUFS.min(rx_q.size as usize) as u16;
        let rx_bufs = Region::new(rx_count as usize * BUF_SIZE, PAGE).ok_or(InitError::OutOfMemory)?;
        let mut rx = RxRing {
            q: rx_q,
            bufs: rx_bufs,
            hdr_len,
            count: rx_count,
            frames: 0,
            bytes: 0,
        };
        for i in 0..rx_count {
            let va = unsafe { rx.bufs.ptr.add(i as usize * BUF_SIZE) };
            let pa = virt_to_phys(va as u64).ok_or(InitError::NotContiguous)?;
            rx.q.set_desc(i, pa, BUF_SIZE as u32, VRING_DESC_F_WRITE);
            rx.q.push_avail(i);
        }
        rx.q.publish();

        let tx_count = TX_BUFS.min(tx_q.size as usize);
        let tx_bufs = Region::new(tx_count * BUF_SIZE, PAGE).ok_or(InitError::OutOfMemory)?;
        let mut tx = TxRing {
            q: tx_q,
            bufs: tx_bufs,
            phys: [0; TX_BUFS],
            free: Vec::with_capacity(tx_count),
            hdr_len,
            frames: 0,
            bytes: 0,
        };
        for i in 0..tx_count {
            let va = unsafe { tx.bufs.ptr.add(i * BUF_SIZE) };
            tx.phys[i] = virt_to_phys(va as u64).ok_or(InitError::NotContiguous)?;
            tx.free.push((tx_count - 1 - i) as u16);
        }

        let mut mac = [0u8; 6];
        for (i, b) in mac.iter_mut().enumerate() {
            *b = unsafe { regs.config8(i) };
        }
        let ok = if matches!(regs, Regs::Modern { .. }) {
            STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DRIVER_OK
        } else {
            STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_DRIVER_OK
        };
        unsafe { regs.set_status(ok) };
        let mut dev = Self {
            regs,
            pci,
            mac,
            rx,
            tx,
            kicks: 0,
            waits: 0,
        };
        dev.flush();
        Ok(dev)
    }

    unsafe fn setup_legacy_queue(
        io: u16,
        index: u16,
        virt_to_phys: fn(u64) -> Option<u64>,
    ) -> Result<Queue, InitError> {
        unsafe { outw(io + REG_QUEUE_SELECT, index) };
        let size = unsafe { inw(io + REG_QUEUE_SIZE) };
        if size == 0 || !size.is_power_of_two() {
            return Err(InitError::QueueUnavailable);
        }
        let q = Queue::new(size, virt_to_phys).ok_or(InitError::NotContiguous)?;
        unsafe { outl(io + REG_QUEUE_PFN, (q.phys / PAGE as u64) as u32) };
        Ok(q)
    }

    /// Size, place and enable modern queue `index`; returns it with its
    /// `queue_notify_off`.
    unsafe fn setup_modern_queue(
        common: *mut u8,
        index: u16,
        virt_to_phys: fn(u64) -> Option<u64>,
    ) -> Result<(Queue, u16), InitError> {
        unsafe { mmio_w16(common, COMMON_Q_SELECT, index) };
        let max = unsafe { mmio_r16(common, COMMON_Q_SIZE) };
        if max == 0 {
            return Err(InitError::QueueUnavailable);
        }
        let size = if max.is_power_of_two() { max.min(MODERN_QUEUE_SIZE) } else { max };
        let q = Queue::new(size, virt_to_phys).ok_or(InitError::NotContiguous)?;
        unsafe {
            mmio_w16(common, COMMON_Q_SIZE, size);
            mmio_w64(common, COMMON_Q_DESC, q.phys);
            mmio_w64(common, COMMON_Q_AVAIL, q.phys + q.layout.avail_off as u64);
            mmio_w64(common, COMMON_Q_USED, q.phys + q.layout.used_off as u64);
            let noff = mmio_r16(common, COMMON_Q_NOFF);
            mmio_w16(common, COMMON_Q_ENABLE, 1);
            Ok((q, noff))
        }
    }

    pub fn stats(&self) -> DriverStats {
        DriverStats {
            rx_frames: self.rx.frames,
            tx_frames: self.tx.frames,
            rx_bytes: self.rx.bytes,
            tx_bytes: self.tx.bytes,
            kicks: self.kicks,
            waits: self.waits,
        }
    }

    pub fn mac(&self) -> [u8; 6] {
        self.mac
    }

    pub fn pci(&self) -> PciVirtioNet {
        self.pci
    }

    /// Link status (`VIRTIO_NET_S_LINK_UP`); `true` when not reported.
    pub fn link_up(&self) -> bool {
        unsafe { self.regs.config16(6) & 1 != 0 }
    }

    /// Ring the doorbell of every queue with newly published buffers.
    pub fn flush(&mut self) {
        if self.rx.q.kick {
            self.rx.q.kick = false;
            fence(Ordering::SeqCst);
            if self.rx.q.used_flags() & VRING_USED_F_NO_NOTIFY == 0 {
                unsafe { self.regs.notify(0) };
                self.kicks += 1;
            }
        }
        if self.tx.q.kick {
            self.tx.q.kick = false;
            fence(Ordering::SeqCst);
            if self.tx.q.used_flags() & VRING_USED_F_NO_NOTIFY == 0 {
                unsafe { self.regs.notify(1) };
                self.kicks += 1;
            }
        }
    }

    /// Idle hint: one `ISR` read (a PIO / MMIO exit under a hypervisor,
    /// which lets the VMM deliver frames); acknowledges any pending
    /// interrupt.
    pub fn wait(&mut self) {
        self.flush();
        self.waits += 1;
        unsafe {
            let _ = self.regs.isr();
        }
    }

    /// `true` when a received frame is waiting in the used ring.
    pub fn rx_pending(&self) -> bool {
        self.rx.q.used_idx() != self.rx.q.last_used
    }

    /// Read the VMM-provisioned trust-anchor blob (see [`PROV_MAGIC`]):
    /// at the top of a 256-byte legacy `BAR0`, or of a 256-byte modern
    /// device-configuration structure.
    pub fn provisioned_trust_anchors(&self) -> Option<Vec<u8>> {
        let read = |off: u16| -> u32 {
            match self.regs {
                Regs::Legacy { io } => unsafe { inl(io + off) },
                Regs::Modern { device, .. } => unsafe { mmio_r32(device, off as usize) },
            }
        };
        let window = match self.regs {
            Regs::Legacy { .. } => self.pci.io_len,
            Regs::Modern { device_len, .. } => device_len,
        };
        if window < 0x100 || read(PROV_MAGIC) != PROV_MAGIC_VALUE {
            return None;
        }
        let len = read(PROV_LEN) as usize;
        if len == 0 || len > PROV_MAX_LEN {
            return None;
        }
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let w = read(PROV_DATA).to_le_bytes();
            let n = (len - out.len()).min(4);
            out.extend_from_slice(&w[..n]);
        }
        Some(out)
    }
}

pub struct VirtioRxToken<'a> {
    rx: &'a mut RxRing,
    id: u16,
    len: usize,
}

pub struct VirtioTxToken<'a> {
    tx: &'a mut TxRing,
}

impl phy::RxToken for VirtioRxToken<'_> {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        let hdr = self.rx.hdr_len;
        let frame = unsafe {
            core::slice::from_raw_parts(
                self.rx.bufs.ptr.add(self.id as usize * BUF_SIZE + hdr),
                self.len.saturating_sub(hdr).min(BUF_SIZE - hdr),
            )
        };
        self.rx.frames += 1;
        self.rx.bytes += frame.len() as u64;
        let r = f(frame);
        // Hand the buffer straight back to the device.
        self.rx.q.push_avail(self.id);
        self.rx.q.publish();
        r
    }
}

impl phy::TxToken for VirtioTxToken<'_> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let hdr = self.tx.hdr_len;
        let len = len.min(BUF_SIZE - hdr);
        let id = self
            .tx
            .free
            .pop()
            .expect("transmit() checked a free buffer");
        let buf = unsafe {
            core::slice::from_raw_parts_mut(self.tx.bufs.ptr.add(id as usize * BUF_SIZE), hdr + len)
        };
        buf[..hdr].fill(0);
        let r = f(&mut buf[hdr..]);
        self.tx
            .q
            .set_desc(id, self.tx.phys[id as usize], (hdr + len) as u32, 0);
        self.tx.q.push_avail(id);
        self.tx.q.publish();
        self.tx.frames += 1;
        self.tx.bytes += len as u64;
        r
    }
}

impl phy::Device for VirtioNet {
    type RxToken<'a>
        = VirtioRxToken<'a>
    where
        Self: 'a;
    type TxToken<'a>
        = VirtioTxToken<'a>
    where
        Self: 'a;

    fn receive(&mut self, _timestamp: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        self.tx.reclaim();
        if self.tx.free.is_empty() {
            // smoltcp may answer every received frame; keep one TX buffer.
            return None;
        }
        let (id, len) = self.rx.q.pop_used()?;
        if id >= u32::from(self.rx.count) {
            return None;
        }
        Some((
            VirtioRxToken {
                rx: &mut self.rx,
                id: id as u16,
                len: len as usize,
            },
            VirtioTxToken { tx: &mut self.tx },
        ))
    }

    fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TxToken<'_>> {
        self.tx.reclaim();
        if self.tx.free.is_empty() {
            return None;
        }
        Some(VirtioTxToken { tx: &mut self.tx })
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = MTU;
        caps.max_burst_size = Some(self.rx.count as usize);
        caps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_queue_layout_matches_virtio_0_9_5() {
        // QEMU's legacy virtio-net queues have 256 entries.
        let l = QueueLayout::new(256);
        assert_eq!(l.avail_off, 4096);
        assert_eq!(l.used_off, 8192);
        assert_eq!(l.total, 8192 + 4096);
        let small = QueueLayout::new(64);
        assert_eq!(small.avail_off, 1024);
        assert_eq!(small.used_off, 4096);
        assert_eq!(small.total, 8192);
    }

    #[test]
    fn pci_config_address_encoding() {
        let a = PciAddress {
            bus: 0,
            dev: 3,
            func: 0,
        };
        assert_eq!(a.config_address(0x10), 0x8000_1810);
        let b = PciAddress {
            bus: 1,
            dev: 31,
            func: 7,
        };
        assert_eq!(b.config_address(0x3e), 0x8001_ff3c);
    }
}
