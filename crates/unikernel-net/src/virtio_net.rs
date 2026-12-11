//! Poll-mode PCI `virtio-net` driver (legacy / transitional `0x1AF4:0x1000`).
//!
//! The device is found by scanning PCI configuration space through the
//! `0xCF8`/`0xCFC` mechanism and programmed through its legacy I/O `BAR0`
//! (virtio 0.9.5 register layout), which QEMU's default transitional
//! `-device virtio-net-pci` and the `unikernel-vmm` emulator both expose.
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
pub const STATUS_FAILED: u8 = 128;

pub const F_MAC: u32 = 1 << 5;
pub const F_STATUS: u32 = 1 << 16;

pub const VRING_DESC_F_NEXT: u16 = 1;
pub const VRING_DESC_F_WRITE: u16 = 2;
pub const VRING_AVAIL_F_NO_INTERRUPT: u16 = 1;
pub const VRING_USED_F_NO_NOTIFY: u16 = 1;

/// Legacy `virtio_net_hdr` without `VIRTIO_NET_F_MRG_RXBUF` / `VERSION_1`.
pub const NET_HDR_LEN: usize = 10;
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

/// A probed transitional virtio-net function with an I/O `BAR0`.
#[derive(Clone, Copy, Debug)]
pub struct PciVirtioNet {
    pub addr: PciAddress,
    pub io_base: u16,
    /// Decoded `BAR0` size in bytes (`0x100` on `unikernel-vmm`).
    pub io_len: u32,
}

/// Scan PCI buses `0..max_bus` for a transitional virtio-net function and
/// enable its I/O decoding and bus mastering.
///
/// # Safety
/// Performs raw port I/O; Ring 0 only, and only on a platform that emulates
/// PCI configuration mechanism #1.
pub unsafe fn probe(max_bus: u8) -> Option<PciVirtioNet> {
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
                if (id & 0xffff) as u16 != VIRTIO_VENDOR
                    || (id >> 16) as u16 != VIRTIO_NET_TRANSITIONAL
                {
                    continue;
                }
                let bar0 = unsafe { a.read32(0x10) };
                if bar0 & 1 == 0 {
                    continue; // modern-only (memory BAR0): not handled here
                }
                // Size the I/O BAR (decoding disabled while probing).
                let io_len = unsafe {
                    a.write16(0x04, 0);
                    a.write32(0x10, 0xffff_ffff);
                    let mask = a.read32(0x10) & !0x3;
                    a.write32(0x10, bar0);
                    (!mask).wrapping_add(1) & 0xffff
                };
                // Command: I/O space + memory space + bus master.
                unsafe { a.write16(0x04, 0x0007) };
                return Some(PciVirtioNet {
                    addr: a,
                    io_base: (bar0 & 0xfffc) as u16,
                    io_len,
                });
            }
        }
    }
    None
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
    io_base: u16,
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
}

impl VirtioNet {
    /// Reset and bring up `pci` with RX/TX virtqueues.
    ///
    /// # Safety
    /// Ring 0 port I/O on a probed device; `virt_to_phys` must return the
    /// device-visible (DMA) address for heap memory.
    pub unsafe fn new(
        pci: PciVirtioNet,
        virt_to_phys: fn(u64) -> Option<u64>,
    ) -> Result<Self, InitError> {
        let io = pci.io_base;
        unsafe {
            outb(io + REG_STATUS, 0);
            outb(io + REG_STATUS, STATUS_ACKNOWLEDGE);
            outb(io + REG_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER);
            let offered = inl(io + REG_DEVICE_FEATURES);
            outl(io + REG_GUEST_FEATURES, offered & (F_MAC | F_STATUS));
        }
        let fail = |e| {
            unsafe { outb(io + REG_STATUS, STATUS_FAILED) };
            e
        };
        let rx_q = unsafe { Self::setup_queue(io, 0, virt_to_phys) }.map_err(fail)?;
        let tx_q = unsafe { Self::setup_queue(io, 1, virt_to_phys) }.map_err(fail)?;

        let rx_count = RX_BUFS.min(rx_q.size as usize) as u16;
        let rx_bufs = Region::new(rx_count as usize * BUF_SIZE, PAGE)
            .ok_or(InitError::OutOfMemory)
            .map_err(fail)?;
        let mut rx = RxRing {
            q: rx_q,
            bufs: rx_bufs,
            hdr_len: NET_HDR_LEN,
            count: rx_count,
            frames: 0,
            bytes: 0,
        };
        for i in 0..rx_count {
            let va = unsafe { rx.bufs.ptr.add(i as usize * BUF_SIZE) };
            let pa = virt_to_phys(va as u64)
                .ok_or(InitError::NotContiguous)
                .map_err(fail)?;
            rx.q.set_desc(i, pa, BUF_SIZE as u32, VRING_DESC_F_WRITE);
            rx.q.push_avail(i);
        }
        rx.q.publish();

        let tx_count = TX_BUFS.min(tx_q.size as usize);
        let tx_bufs = Region::new(tx_count * BUF_SIZE, PAGE)
            .ok_or(InitError::OutOfMemory)
            .map_err(fail)?;
        let mut tx = TxRing {
            q: tx_q,
            bufs: tx_bufs,
            phys: [0; TX_BUFS],
            free: Vec::with_capacity(tx_count),
            hdr_len: NET_HDR_LEN,
            frames: 0,
            bytes: 0,
        };
        for i in 0..tx_count {
            let va = unsafe { tx.bufs.ptr.add(i * BUF_SIZE) };
            tx.phys[i] = virt_to_phys(va as u64)
                .ok_or(InitError::NotContiguous)
                .map_err(fail)?;
            tx.free.push((tx_count - 1 - i) as u16);
        }

        let mut mac = [0u8; 6];
        for (i, b) in mac.iter_mut().enumerate() {
            *b = unsafe { inb(io + REG_CONFIG + i as u16) };
        }
        unsafe {
            outb(
                io + REG_STATUS,
                STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_DRIVER_OK,
            )
        };
        let mut dev = Self {
            io_base: io,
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

    unsafe fn setup_queue(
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
        unsafe { inw(self.io_base + REG_CONFIG + 6) & 1 != 0 }
    }

    /// Ring the doorbell of every queue with newly published buffers.
    pub fn flush(&mut self) {
        if self.rx.q.kick {
            self.rx.q.kick = false;
            fence(Ordering::SeqCst);
            if self.rx.q.used_flags() & VRING_USED_F_NO_NOTIFY == 0 {
                unsafe { outw(self.io_base + REG_QUEUE_NOTIFY, 0) };
                self.kicks += 1;
            }
        }
        if self.tx.q.kick {
            self.tx.q.kick = false;
            fence(Ordering::SeqCst);
            if self.tx.q.used_flags() & VRING_USED_F_NO_NOTIFY == 0 {
                unsafe { outw(self.io_base + REG_QUEUE_NOTIFY, 1) };
                self.kicks += 1;
            }
        }
    }

    /// Idle hint: one `ISR` read (a PIO exit under a hypervisor, which lets
    /// the VMM deliver frames); acknowledges any pending interrupt.
    pub fn wait(&mut self) {
        self.flush();
        self.waits += 1;
        unsafe {
            let _ = inb(self.io_base + REG_ISR);
        }
    }

    /// `true` when a received frame is waiting in the used ring.
    pub fn rx_pending(&self) -> bool {
        self.rx.q.used_idx() != self.rx.q.last_used
    }

    /// Read the VMM-provisioned trust-anchor blob (see [`PROV_MAGIC`]).
    pub fn provisioned_trust_anchors(&self) -> Option<Vec<u8>> {
        if self.pci.io_len < 0x100 {
            return None;
        }
        let io = self.io_base;
        unsafe {
            if inl(io + PROV_MAGIC) != PROV_MAGIC_VALUE {
                return None;
            }
            let len = inl(io + PROV_LEN) as usize;
            if len == 0 || len > PROV_MAX_LEN {
                return None;
            }
            let mut out = Vec::with_capacity(len);
            while out.len() < len {
                let w = inl(io + PROV_DATA).to_le_bytes();
                let n = (len - out.len()).min(4);
                out.extend_from_slice(&w[..n]);
            }
            Some(out)
        }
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
