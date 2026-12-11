//! Unprivileged user-mode `virtio-net` device for `FLAG_RING0_NET` guests
//! (Track BM-3 / DW-4).
//!
//! The guest's Ring-0 driver (`offscript-unikernel-net`) talks to a
//! virtio-net PCI function; every register access is a KVM port-I/O or MMIO
//! exit that [`run_cwasm_once`](crate::run_cwasm_once) forwards here when
//! [`RunRequest::virtio_net`](crate::RunRequest) is set. No TAP device,
//! bridge or `CAP_NET_ADMIN` is needed: frames go to a pluggable
//! [`NetBackend`] (by default the user-mode [`UserSwitchBackend`]).
//!
//! - **PCI**: configuration mechanism #1 (`0xCF8`/`0xCFC`) with one function
//!   at `00:03.0`, class `0x020000`.
//! - **Transports** ([`Transport`]):
//!   - `Legacy` (default): `1af4:1000`, 256-byte I/O `BAR0` at [`IO_BASE`],
//!     virtio 0.9.5 registers, 10-byte `virtio_net_hdr`;
//!   - `Modern`: `1af4:1041`, revision 1, no I/O BAR; the virtio 1.0
//!     `COMMON`/`NOTIFY`/`ISR`/`DEVICE` vendor capabilities in a 64-bit
//!     memory `BAR4` at [`MODERN_BAR_GPA`] (common `+0x0000`, ISR
//!     `+0x1000`, device `+0x2000`, notify `+0x3000` with multiplier 4);
//!     `VIRTIO_F_VERSION_1` is required, 64-bit queue addresses, queue sizes
//!     chosen by the driver (≤ [`QUEUE_SIZE`]), 12-byte `virtio_net_hdr_v1`;
//!   - `Transitional`: both at once (`1af4:1000`); the driver picks.
//! - Two split virtqueues (RX = 0, TX = 1) and the Offscript trust-anchor
//!   window (`"OFTA"`) at `BAR0 + 0xF0` (legacy) / device config `+ 0xF0`
//!   (modern).
//!
//! The guest's idle hint is a read of the `ISR` register: the device then
//! services the backend and, if nothing is pending, lets it block for at
//! most [`IDLE_POLL_MS`].

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use offscript_unikernel_abi::{HC_HOST_CALL, HC_YIELD_ASYNC};

pub use crate::net_backend::{
    BackendStats, EgressPolicy, NetBackend, PacketCaptureBackend, UserSwitchBackend,
};

pub const PCI_CONFIG_ADDRESS: u16 = 0xcf8;
pub const PCI_CONFIG_DATA: u16 = 0xcfc;
/// Legacy virtio-pci I/O `BAR0` (256 bytes).
pub const IO_BASE: u16 = 0xc000;
pub const IO_LEN: u16 = 0x100;
/// Modern virtio-pci memory `BAR4` (just above the NVMe `BAR0` at
/// `0xFE00_0000`).
pub const MODERN_BAR_GPA: u64 = 0xfe01_0000;
pub const MODERN_BAR_LEN: u64 = 0x4000;
const MODERN_COMMON: u64 = 0x0000;
const MODERN_ISR: u64 = 0x1000;
const MODERN_DEVICE: u64 = 0x2000;
const MODERN_NOTIFY: u64 = 0x3000;
const NOTIFY_MULT: u32 = 4;
/// PCI device number of the NIC on bus 0.
pub const PCI_DEVICE: u8 = 3;
/// Maximum (legacy: fixed) queue size.
pub const QUEUE_SIZE: u16 = 256;
pub const IDLE_POLL_MS: i32 = 1;

pub const GUEST_MAC: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
pub const GATEWAY_MAC: [u8; 6] = [0x52, 0x55, 0x0a, 0x00, 0x02, 0x02];
pub const GATEWAY_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
pub const DNS_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 3);
pub const DEFAULT_GUEST_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);

const NET_HDR_LEN: usize = 10;
const NET_HDR_V1_LEN: usize = 12;
const MAX_FRAME: usize = 1514;

// Legacy virtio-pci register offsets.
const REG_DEVICE_FEATURES: u16 = 0x00;
const REG_GUEST_FEATURES: u16 = 0x04;
const REG_QUEUE_PFN: u16 = 0x08;
const REG_QUEUE_SIZE: u16 = 0x0c;
const REG_QUEUE_SELECT: u16 = 0x0e;
const REG_QUEUE_NOTIFY: u16 = 0x10;
const REG_STATUS: u16 = 0x12;
const REG_ISR: u16 = 0x13;
const REG_CONFIG: u16 = 0x14;
const PROV_MAGIC: u16 = 0xf0;
const PROV_LEN: u16 = 0xf4;
const PROV_DATA: u16 = 0xf8;
const F_MAC: u32 = 1 << 5;
const F_STATUS: u32 = 1 << 16;
/// `VIRTIO_F_VERSION_1` in the high feature word.
const F_HI_VERSION_1: u32 = 1;
const STATUS_FEATURES_OK: u8 = 8;
const DESC_F_NEXT: u16 = 1;
const DESC_F_WRITE: u16 = 2;

/// PCI personality of the device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transport {
    /// `1af4:1000`, legacy I/O `BAR0` only.
    #[default]
    Legacy,
    /// `1af4:1041`, virtio 1.0 memory `BAR4` only.
    Modern,
    /// `1af4:1000` with both.
    Transitional,
}

impl Transport {
    fn has_legacy(self) -> bool {
        self != Transport::Modern
    }
    fn has_modern(self) -> bool {
        self != Transport::Legacy
    }
}

/// Counters for assertions and benchmarks.
#[derive(Clone, Copy, Debug, Default)]
pub struct EmulatorStats {
    /// Port-I/O exits handled by the device (PCI + virtio registers).
    pub pio_exits: u64,
    /// MMIO exits handled by the device (modern transport).
    pub mmio_exits: u64,
    pub queue_notifies: u64,
    pub isr_reads: u64,
    /// The driver negotiated `VIRTIO_F_VERSION_1` (modern transport).
    pub version_1: bool,
    /// Ethernet frames transmitted by the guest / delivered to it.
    pub tx_frames: u64,
    pub rx_frames: u64,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub dns_queries: u64,
    pub dns_denied: u64,
    pub tcp_outbound: u64,
    pub tcp_inbound: u64,
    pub tcp_resets: u64,
    pub tcp_denied: u64,
    /// Relayed connections currently holding a host socket.
    pub host_sockets: u64,
    pub sockets_reset: u64,
    /// `HC_HOST_CALL` / `HC_YIELD_ASYNC` hypercalls seen while attached.
    pub host_calls: u64,
    pub yields: u64,
}

#[derive(Default)]
struct Counters {
    pio_exits: AtomicU64,
    mmio_exits: AtomicU64,
    queue_notifies: AtomicU64,
    isr_reads: AtomicU64,
    tx_frames: AtomicU64,
    rx_frames: AtomicU64,
    tx_bytes: AtomicU64,
    rx_bytes: AtomicU64,
    host_calls: AtomicU64,
    yields: AtomicU64,
}

fn bump(c: &AtomicU64, n: u64) {
    c.fetch_add(n, Ordering::Relaxed);
}

/// The device. `Sync`: the vCPU thread drives it through
/// `&VirtioNetEmulator` while a test thread configures it or requests
/// shutdown.
pub struct VirtioNetEmulator {
    inner: Mutex<Inner>,
    transport: Transport,
    /// Current modern `BAR4` base (guest-programmable).
    bar4: AtomicU64,
    shutdown: AtomicBool,
    counters: Counters,
}

impl Default for VirtioNetEmulator {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtioNetEmulator {
    /// Legacy transport over a permissive [`UserSwitchBackend`]
    /// ([`EgressPolicy::allow_all_for_tests`]).
    pub fn new() -> Self {
        Self::with_backend(
            Transport::Legacy,
            Box::new(UserSwitchBackend::new(EgressPolicy::allow_all_for_tests())),
        )
    }

    /// `transport` over a [`UserSwitchBackend`] enforcing `policy`.
    pub fn with_policy(transport: Transport, policy: EgressPolicy) -> Self {
        Self::with_backend(transport, Box::new(UserSwitchBackend::new(policy)))
    }

    /// `transport` over any backend.
    pub fn with_backend(transport: Transport, backend: Box<dyn NetBackend>) -> Self {
        Self {
            inner: Mutex::new(Inner::new(transport, backend)),
            transport,
            bar4: AtomicU64::new(MODERN_BAR_GPA),
            shutdown: AtomicBool::new(false),
            counters: Counters::default(),
        }
    }

    pub fn transport(&self) -> Transport {
        self.transport
    }

    fn with_switch<R>(&self, f: impl FnOnce(&mut UserSwitchBackend) -> R) -> Option<R> {
        self.lock().backend.user_switch().map(f)
    }

    /// Answer DNS `A` queries for `name` with `ip` (built-in switch only).
    pub fn add_host(&self, name: &str, ip: Ipv4Addr) {
        self.with_switch(|s| s.add_host(name, ip));
    }

    /// Relay guest TCP connections to `ip:port` to the host address `target`
    /// (built-in switch only).
    pub fn forward(&self, ip: Ipv4Addr, port: u16, target: SocketAddr) {
        self.with_switch(|s| s.forward(ip, port, target));
    }

    /// Replace the built-in switch's egress policy.
    pub fn set_policy(&self, policy: EgressPolicy) {
        self.with_switch(|s| s.set_policy(policy));
    }

    /// Provision an extra DER trust anchor for the guest TLS client.
    pub fn add_trust_anchor(&self, der: &[u8]) {
        let mut g = self.lock();
        g.prov.extend_from_slice(&(der.len() as u32).to_le_bytes());
        g.prov.extend_from_slice(der);
    }

    /// Bind a loopback listener whose connections are relayed to the guest's
    /// TCP `guest_port`; returns the host address to connect to.
    pub fn listen_inbound(&self, guest_port: u16) -> io::Result<SocketAddr> {
        self.with_switch(|s| s.listen_inbound(guest_port))
            .unwrap_or_else(|| Err(io::Error::other("backend has no user-mode switch")))
    }

    /// Close every relayed host connection now (the guest sees resets);
    /// returns the number closed.
    pub fn reset_connections(&self) -> usize {
        self.lock().backend.reset_connections()
    }

    /// Prepare for a VM snapshot: drop relayed connections and every frame
    /// in flight (host sockets cannot be captured).
    pub fn quiesce_for_snapshot(&self) -> usize {
        let mut g = self.lock();
        g.pending_rx = None;
        g.backend.quiesce_for_snapshot()
    }

    /// Ask the guest to stop (the VMM sets `FLAG_SHUTDOWN` on its next
    /// device exit).
    pub fn request_shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
    }

    pub fn shutdown_requested(&self) -> bool {
        self.shutdown.load(Ordering::Acquire)
    }

    /// `true` for ports this device decodes (any transport: PCI
    /// configuration plus the legacy BAR, which a modern-only device leaves
    /// unclaimed).
    pub fn handles_port(port: u16) -> bool {
        (PCI_CONFIG_ADDRESS..=PCI_CONFIG_DATA + 3).contains(&port)
            || (IO_BASE..IO_BASE + IO_LEN).contains(&port)
    }

    /// `true` for guest-physical addresses inside the modern `BAR4`.
    pub fn handles_mmio(&self, addr: u64) -> bool {
        let base = self.bar4.load(Ordering::Relaxed);
        self.transport.has_modern() && addr >= base && addr < base + MODERN_BAR_LEN
    }

    /// Account one hypercall exit observed while this device is attached.
    pub fn note_hypercall(&self, port: u16) {
        match port {
            HC_HOST_CALL => bump(&self.counters.host_calls, 1),
            HC_YIELD_ASYNC => bump(&self.counters.yields, 1),
            _ => {}
        }
    }

    pub fn stats(&self) -> EmulatorStats {
        let c = &self.counters;
        let l = |a: &AtomicU64| a.load(Ordering::Relaxed);
        let (b, version_1) = {
            let g = self.lock();
            (g.backend.stats(), g.version_1())
        };
        EmulatorStats {
            pio_exits: l(&c.pio_exits),
            mmio_exits: l(&c.mmio_exits),
            queue_notifies: l(&c.queue_notifies),
            isr_reads: l(&c.isr_reads),
            version_1,
            tx_frames: l(&c.tx_frames),
            rx_frames: l(&c.rx_frames),
            tx_bytes: l(&c.tx_bytes),
            rx_bytes: l(&c.rx_bytes),
            dns_queries: b.dns_queries,
            dns_denied: b.dns_denied,
            tcp_outbound: b.tcp_outbound,
            tcp_inbound: b.tcp_inbound,
            tcp_resets: b.tcp_resets,
            tcp_denied: b.tcp_denied,
            host_sockets: b.host_sockets,
            sockets_reset: b.sockets_reset,
            host_calls: l(&c.host_calls),
            yields: l(&c.yields),
        }
    }

    /// Guest `IN` from `port`; `mem` is guest RAM starting at `mem_gpa`.
    pub fn pio_in(&self, port: u16, data: &mut [u8], mem: &mut [u8], mem_gpa: u64) {
        bump(&self.counters.pio_exits, 1);
        let mut g = self.lock();
        let v = if (PCI_CONFIG_DATA..PCI_CONFIG_DATA + 4).contains(&port) {
            g.pci_read(port - PCI_CONFIG_DATA, data.len())
        } else if port == PCI_CONFIG_ADDRESS {
            g.pci_addr
        } else if self.transport.has_legacy() && (IO_BASE..IO_BASE + IO_LEN).contains(&port) {
            let off = port - IO_BASE;
            if off == REG_ISR {
                bump(&self.counters.isr_reads, 1);
                let mut m = Mem {
                    bytes: mem,
                    gpa: mem_gpa,
                };
                g.idle(&mut m, &self.counters);
                std::mem::take(&mut g.isr) as u32
            } else {
                g.reg_read(off, data.len())
            }
        } else {
            u32::MAX
        };
        let bytes = v.to_le_bytes();
        let n = data.len().min(4);
        data[..n].copy_from_slice(&bytes[..n]);
    }

    /// Guest `OUT` to `port`.
    pub fn pio_out(&self, port: u16, data: &[u8], mem: &mut [u8], mem_gpa: u64) {
        bump(&self.counters.pio_exits, 1);
        let v = le32(data);
        let mut g = self.lock();
        if port == PCI_CONFIG_ADDRESS && data.len() == 4 {
            g.pci_addr = v;
        } else if (PCI_CONFIG_DATA..PCI_CONFIG_DATA + 4).contains(&port) {
            g.pci_write(port - PCI_CONFIG_DATA, data.len(), v);
            if let Some(base) = g.bar4_base() {
                self.bar4.store(base, Ordering::Relaxed);
            }
        } else if self.transport.has_legacy() && (IO_BASE..IO_BASE + IO_LEN).contains(&port) {
            let mut m = Mem {
                bytes: mem,
                gpa: mem_gpa,
            };
            g.reg_write(port - IO_BASE, v, &mut m, &self.counters);
        }
    }

    /// Guest read of `data.len()` bytes at `addr` (inside the modern BAR);
    /// `false` if the address is not ours.
    pub fn mmio_read(&self, addr: u64, data: &mut [u8], mem: &mut [u8], mem_gpa: u64) -> bool {
        if !self.handles_mmio(addr) {
            return false;
        }
        bump(&self.counters.mmio_exits, 1);
        let off = addr - self.bar4.load(Ordering::Relaxed);
        let mut g = self.lock();
        let v: u64 = match off {
            o if o < MODERN_ISR => g.common_read(o as usize, data.len()),
            o if o == MODERN_ISR => {
                bump(&self.counters.isr_reads, 1);
                let mut m = Mem {
                    bytes: mem,
                    gpa: mem_gpa,
                };
                g.idle(&mut m, &self.counters);
                u64::from(std::mem::take(&mut g.isr))
            }
            o if (MODERN_DEVICE..MODERN_DEVICE + 0x100).contains(&o) => {
                u64::from(g.config_read((o - MODERN_DEVICE) as u16, data.len()))
            }
            _ => 0,
        };
        let bytes = v.to_le_bytes();
        let n = data.len().min(8);
        data[..n].copy_from_slice(&bytes[..n]);
        true
    }

    /// Guest write at `addr` (inside the modern BAR); `false` if not ours.
    pub fn mmio_write(&self, addr: u64, data: &[u8], mem: &mut [u8], mem_gpa: u64) -> bool {
        if !self.handles_mmio(addr) {
            return false;
        }
        bump(&self.counters.mmio_exits, 1);
        let off = addr - self.bar4.load(Ordering::Relaxed);
        let mut buf = [0u8; 8];
        let n = data.len().min(8);
        buf[..n].copy_from_slice(&data[..n]);
        let v = u64::from_le_bytes(buf);
        let mut g = self.lock();
        let mut m = Mem {
            bytes: mem,
            gpa: mem_gpa,
        };
        match off {
            o if o < MODERN_ISR => g.common_write(o as usize, data.len(), v),
            o if (MODERN_NOTIFY..MODERN_NOTIFY + 0x1000).contains(&o) => {
                let queue = ((o - MODERN_NOTIFY) / u64::from(NOTIFY_MULT)) as u16;
                g.notify(queue, &mut m, &self.counters);
            }
            _ => {}
        }
        true
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn le32(data: &[u8]) -> u32 {
    let mut buf = [0u8; 4];
    let n = data.len().min(4);
    buf[..n].copy_from_slice(&data[..n]);
    u32::from_le_bytes(buf)
}

// ---------------------------------------------------------------------------
// Guest memory + virtqueues
// ---------------------------------------------------------------------------

struct Mem<'a> {
    bytes: &'a mut [u8],
    gpa: u64,
}

impl Mem<'_> {
    fn range(&self, gpa: u64, len: usize) -> Option<std::ops::Range<usize>> {
        let off = usize::try_from(gpa.checked_sub(self.gpa)?).ok()?;
        let end = off.checked_add(len)?;
        (end <= self.bytes.len()).then_some(off..end)
    }
    fn slice(&self, gpa: u64, len: usize) -> Option<&[u8]> {
        self.range(gpa, len).map(|r| &self.bytes[r])
    }
    fn slice_mut(&mut self, gpa: u64, len: usize) -> Option<&mut [u8]> {
        self.range(gpa, len).map(|r| &mut self.bytes[r])
    }
    fn r16(&self, gpa: u64) -> Option<u16> {
        self.slice(gpa, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn w16(&mut self, gpa: u64, v: u16) {
        if let Some(b) = self.slice_mut(gpa, 2) {
            b.copy_from_slice(&v.to_le_bytes());
        }
    }
    fn w32(&mut self, gpa: u64, v: u32) {
        if let Some(b) = self.slice_mut(gpa, 4) {
            b.copy_from_slice(&v.to_le_bytes());
        }
    }
}

/// One split virtqueue (legacy: placed by `QUEUE_PFN`; modern: three
/// 64-bit addresses and a driver-chosen size).
#[derive(Clone, Copy)]
struct Vq {
    desc: u64,
    avail: u64,
    used: u64,
    size: u16,
    enabled: bool,
    last_avail: u16,
}

impl Default for Vq {
    fn default() -> Self {
        Self {
            desc: 0,
            avail: 0,
            used: 0,
            size: QUEUE_SIZE,
            enabled: false,
            last_avail: 0,
        }
    }
}

impl Vq {
    /// Legacy layout at guest page frame `pfn` (`0` = disable).
    fn legacy(pfn: u32) -> Self {
        let desc = u64::from(pfn) << 12;
        let avail = desc + 16 * u64::from(QUEUE_SIZE);
        Self {
            desc,
            avail,
            used: (avail + 6 + 2 * u64::from(QUEUE_SIZE)).next_multiple_of(4096),
            size: QUEUE_SIZE,
            enabled: pfn != 0,
            last_avail: 0,
        }
    }

    /// Next available descriptor head, if any.
    fn pop(&mut self, m: &Mem<'_>) -> Option<u16> {
        if !self.enabled || self.size == 0 {
            return None;
        }
        let idx = m.r16(self.avail + 2)?;
        if idx == self.last_avail {
            return None;
        }
        let slot = u64::from(self.last_avail % self.size);
        let head = m.r16(self.avail + 4 + 2 * slot)?;
        self.last_avail = self.last_avail.wrapping_add(1);
        Some(head)
    }

    /// `(addr, len, flags, next)` of descriptor `i`.
    fn desc_at(&self, m: &Mem<'_>, i: u16) -> Option<(u64, u32, u16, u16)> {
        let b = m.slice(self.desc + 16 * u64::from(i % self.size), 16)?;
        Some((
            u64::from_le_bytes(b[0..8].try_into().ok()?),
            u32::from_le_bytes(b[8..12].try_into().ok()?),
            u16::from_le_bytes([b[12], b[13]]),
            u16::from_le_bytes([b[14], b[15]]),
        ))
    }

    fn push_used(&self, m: &mut Mem<'_>, head: u16, len: u32) {
        let Some(idx) = m.r16(self.used + 2) else { return };
        let slot = self.used + 4 + 8 * u64::from(idx % self.size);
        m.w32(slot, u32::from(head));
        m.w32(slot + 4, len);
        // Ring entry before index (the guest reads the index first).
        std::sync::atomic::fence(Ordering::Release);
        m.w16(self.used + 2, idx.wrapping_add(1));
    }
}

// ---------------------------------------------------------------------------
// Device registers
// ---------------------------------------------------------------------------

struct Inner {
    transport: Transport,
    pci_addr: u32,
    pci_command: u16,
    bar0_sizing: bool,
    bar4_sizing: [bool; 2],
    bar4: u64,
    guest_features: u32,
    /// Modern: feature select registers and the high driver word.
    dfselect: u32,
    gfselect: u32,
    guest_features_hi: u32,
    status: u8,
    queue_sel: u16,
    queues: [Vq; 2],
    isr: u8,
    prov: Vec<u8>,
    prov_pos: usize,
    backend: Box<dyn NetBackend>,
    /// A frame that found no posted RX buffer yet.
    pending_rx: Option<Vec<u8>>,
}

impl Inner {
    fn new(transport: Transport, backend: Box<dyn NetBackend>) -> Self {
        Self {
            transport,
            pci_addr: 0,
            pci_command: 0,
            bar0_sizing: false,
            bar4_sizing: [false; 2],
            bar4: MODERN_BAR_GPA,
            guest_features: 0,
            dfselect: 0,
            gfselect: 0,
            guest_features_hi: 0,
            status: 0,
            queue_sel: 0,
            queues: [Vq::default(); 2],
            isr: 0,
            prov: Vec::new(),
            prov_pos: 0,
            backend,
            pending_rx: None,
        }
    }

    fn version_1(&self) -> bool {
        self.guest_features_hi & F_HI_VERSION_1 != 0 && self.status & STATUS_FEATURES_OK != 0
    }

    fn hdr_len(&self) -> usize {
        if self.version_1() { NET_HDR_V1_LEN } else { NET_HDR_LEN }
    }

    fn bar4_base(&self) -> Option<u64> {
        self.transport.has_modern().then_some(self.bar4)
    }

    fn selected_ours(&self) -> Option<u8> {
        let a = self.pci_addr;
        let (enable, bus, dev, func) = (
            a >> 31 != 0,
            (a >> 16) & 0xff,
            (a >> 11) & 0x1f,
            (a >> 8) & 7,
        );
        (enable && bus == 0 && dev == u32::from(PCI_DEVICE) && func == 0)
            .then_some((a & 0xfc) as u8)
    }

    fn cfg_dword(&self, reg: u8) -> u32 {
        let modern = self.transport.has_modern();
        let device_id: u32 = if self.transport == Transport::Modern { 0x1041 } else { 0x1000 };
        match reg {
            0x00 => (device_id << 16) | 0x1af4,
            // Status bit 4: capability list (modern capabilities).
            0x04 => u32::from(self.pci_command) | if modern { 1 << 20 } else { 0 },
            // Class: network / ethernet; revision 1 for a modern-only device.
            0x08 => 0x0200_0000 | u32::from(self.transport == Transport::Modern),
            0x10 if !self.transport.has_legacy() => 0,
            0x10 if self.bar0_sizing => !(u32::from(IO_LEN) - 1) | 1,
            0x10 => u32::from(IO_BASE) | 1,
            0x20 if modern && self.bar4_sizing[0] => !(MODERN_BAR_LEN as u32 - 1) | 0b100,
            0x20 if modern => (self.bar4 as u32 & !0xf) | 0b100,
            0x24 if modern && self.bar4_sizing[1] => u32::MAX,
            0x24 if modern => (self.bar4 >> 32) as u32,
            0x2c => {
                let sub = if self.transport == Transport::Modern { 0x1100 } else { 1 };
                (sub << 16) | 0x1af4
            }
            0x34 if modern => 0x40,
            0x3c => 0x0000_010b, // INTA#, line 11 (unused: polled driver)
            r if modern && (0x40..0x84).contains(&r) => modern_cap_dword(r),
            _ => 0,
        }
    }

    fn pci_read(&self, lane: u16, width: usize) -> u32 {
        let Some(reg) = self.selected_ours() else {
            return u32::MAX;
        };
        let v = self.cfg_dword(reg) >> (8 * u32::from(lane));
        match width {
            1 => v & 0xff,
            2 => v & 0xffff,
            _ => v,
        }
    }

    fn pci_write(&mut self, lane: u16, width: usize, v: u32) {
        let Some(reg) = self.selected_ours() else {
            return;
        };
        match (reg, lane, width) {
            (0x04, 0, 2 | 4) => self.pci_command = v as u16,
            (0x10, 0, 4) => self.bar0_sizing = v == u32::MAX,
            (0x20, 0, 4) if self.transport.has_modern() => {
                self.bar4_sizing[0] = v == u32::MAX;
                if v != u32::MAX {
                    self.bar4 = (self.bar4 & !0xffff_ffff) | u64::from(v & !0xf);
                }
            }
            (0x24, 0, 4) if self.transport.has_modern() => {
                self.bar4_sizing[1] = v == u32::MAX;
                if v != u32::MAX {
                    self.bar4 = (self.bar4 & 0xffff_ffff) | (u64::from(v) << 32);
                }
            }
            _ => {}
        }
    }

    fn reset(&mut self) {
        self.queues = [Vq::default(); 2];
        self.guest_features = 0;
        self.guest_features_hi = 0;
        self.isr = 0;
    }

    /// Legacy I/O `BAR0` registers.
    fn reg_read(&mut self, off: u16, width: usize) -> u32 {
        match off {
            REG_DEVICE_FEATURES => F_MAC | F_STATUS,
            REG_GUEST_FEATURES => self.guest_features,
            REG_QUEUE_PFN => self
                .queues
                .get(self.queue_sel as usize)
                .map_or(0, |q| (q.desc >> 12) as u32),
            REG_QUEUE_SIZE => {
                if (self.queue_sel as usize) < self.queues.len() {
                    u32::from(QUEUE_SIZE)
                } else {
                    0
                }
            }
            REG_QUEUE_SELECT => u32::from(self.queue_sel),
            REG_STATUS => u32::from(self.status),
            o @ (PROV_MAGIC | PROV_LEN | PROV_DATA) => self.config_read(o, width),
            o if (REG_CONFIG..REG_CONFIG + 8).contains(&o) => self.config_read(o - REG_CONFIG, width),
            _ => 0,
        }
    }

    /// Device-specific configuration at offset `coff` (`0xF0..0xFC` is the
    /// `OFTA` trust-anchor window: `BAR0 + 0xF0` on the legacy transport,
    /// device config `+ 0xF0` on the modern one): MAC, then `status`
    /// (`LINK_UP`).
    fn config_read(&mut self, coff: u16, width: usize) -> u32 {
        match coff {
            PROV_MAGIC if !self.prov.is_empty() => u32::from_le_bytes(*b"OFTA"),
            PROV_LEN => {
                self.prov_pos = 0;
                self.prov.len() as u32
            }
            PROV_DATA => {
                let mut w = [0u8; 4];
                let end = (self.prov_pos + 4).min(self.prov.len());
                if self.prov_pos < end {
                    w[..end - self.prov_pos].copy_from_slice(&self.prov[self.prov_pos..end]);
                }
                self.prov_pos = end;
                u32::from_le_bytes(w)
            }
            _ if coff < 8 => {
                let cfg = [
                    GUEST_MAC[0],
                    GUEST_MAC[1],
                    GUEST_MAC[2],
                    GUEST_MAC[3],
                    GUEST_MAC[4],
                    GUEST_MAC[5],
                    1,
                    0,
                ];
                let s = usize::from(coff);
                let mut v = 0u32;
                for i in 0..width.min(4) {
                    v |= u32::from(*cfg.get(s + i).unwrap_or(&0)) << (8 * i);
                }
                v
            }
            _ => 0,
        }
    }

    fn reg_write(&mut self, off: u16, v: u32, m: &mut Mem<'_>, c: &Counters) {
        match off {
            REG_GUEST_FEATURES => self.guest_features = v,
            REG_QUEUE_PFN => {
                if let Some(q) = self.queues.get_mut(self.queue_sel as usize) {
                    *q = Vq::legacy(v);
                }
            }
            REG_QUEUE_SELECT => self.queue_sel = v as u16,
            REG_QUEUE_NOTIFY => self.notify(v as u16, m, c),
            REG_STATUS => {
                self.status = v as u8;
                if self.status == 0 {
                    self.reset();
                }
            }
            _ => {}
        }
    }

    /// `virtio_pci_common_cfg` read (`off` < 0x38).
    fn common_read(&self, off: usize, width: usize) -> u64 {
        let q = self.queues.get(self.queue_sel as usize);
        let v: u64 = match off {
            0x00 => u64::from(self.dfselect),
            0x04 => u64::from(match self.dfselect {
                0 => F_MAC | F_STATUS,
                1 => F_HI_VERSION_1,
                _ => 0,
            }),
            0x08 => u64::from(self.gfselect),
            0x0c => u64::from(match self.gfselect {
                0 => self.guest_features,
                1 => self.guest_features_hi,
                _ => 0,
            }),
            0x10 => 0xffff, // msix_config: VIRTIO_MSI_NO_VECTOR
            0x12 => 2,      // num_queues
            0x14 => u64::from(self.status),
            0x15 => 0, // config_generation
            0x16 => u64::from(self.queue_sel),
            0x18 => q.map_or(0, |q| u64::from(q.size)),
            0x1a => 0xffff,
            0x1c => q.map_or(0, |q| u64::from(q.enabled)),
            0x1e => u64::from(self.queue_sel), // queue_notify_off
            0x20 => q.map_or(0, |q| q.desc),
            0x24 => q.map_or(0, |q| q.desc >> 32),
            0x28 => q.map_or(0, |q| q.avail),
            0x2c => q.map_or(0, |q| q.avail >> 32),
            0x30 => q.map_or(0, |q| q.used),
            0x34 => q.map_or(0, |q| q.used >> 32),
            _ => 0,
        };
        match width {
            1 => v & 0xff,
            2 => v & 0xffff,
            4 => v & 0xffff_ffff,
            _ => v,
        }
    }

    fn common_write(&mut self, off: usize, width: usize, v: u64) {
        let sel = self.queue_sel as usize;
        let lo = |old: u64| (old & !0xffff_ffff) | (v & 0xffff_ffff);
        let hi = |old: u64| (old & 0xffff_ffff) | (v << 32);
        let full = |old: u64| if width == 8 { v } else { lo(old) };
        match off {
            0x00 => self.dfselect = v as u32,
            0x08 => self.gfselect = v as u32,
            0x0c => match self.gfselect {
                0 => self.guest_features = v as u32 & (F_MAC | F_STATUS),
                1 => self.guest_features_hi = v as u32 & F_HI_VERSION_1,
                _ => {}
            },
            0x14 => {
                let mut s = v as u8;
                // FEATURES_OK only sticks with VERSION_1 (a modern device).
                if s & STATUS_FEATURES_OK != 0 && self.guest_features_hi & F_HI_VERSION_1 == 0 {
                    s &= !STATUS_FEATURES_OK;
                }
                self.status = s;
                if s == 0 {
                    self.reset();
                }
            }
            0x16 => self.queue_sel = v as u16,
            0x18 => {
                if let Some(q) = self.queues.get_mut(sel) {
                    let n = v as u16;
                    if n > 0 && n <= QUEUE_SIZE {
                        q.size = n;
                    }
                }
            }
            0x1c => {
                if let Some(q) = self.queues.get_mut(sel) {
                    q.enabled = v & 1 != 0;
                    q.last_avail = 0;
                }
            }
            0x20 | 0x24 | 0x28 | 0x2c | 0x30 | 0x34 => {
                if let Some(q) = self.queues.get_mut(sel) {
                    let field = match off & !7 {
                        0x20 => &mut q.desc,
                        0x28 => &mut q.avail,
                        _ => &mut q.used,
                    };
                    *field = if off & 4 != 0 { hi(*field) } else { full(*field) };
                }
            }
            _ => {}
        }
    }

    fn notify(&mut self, queue: u16, m: &mut Mem<'_>, c: &Counters) {
        bump(&c.queue_notifies, 1);
        if queue == 1 {
            self.process_tx(m, c);
        }
        self.backend.poll_idle(Duration::ZERO);
        self.deliver_rx(m, c);
    }

    /// Drain the TX queue into the backend.
    fn process_tx(&mut self, m: &mut Mem<'_>, c: &Counters) {
        let hdr = self.hdr_len();
        let mut q = self.queues[1];
        let mut frame = Vec::with_capacity(hdr + MAX_FRAME);
        while let Some(head) = q.pop(m) {
            frame.clear();
            let mut i = head;
            for _ in 0..q.size {
                let Some((addr, len, flags, next)) = q.desc_at(m, i) else {
                    break;
                };
                if let Some(b) = m.slice(addr, len as usize) {
                    frame.extend_from_slice(b);
                }
                if flags & DESC_F_NEXT == 0 {
                    break;
                }
                i = next;
            }
            q.push_used(m, head, 0);
            if frame.len() > hdr {
                bump(&c.tx_frames, 1);
                bump(&c.tx_bytes, (frame.len() - hdr) as u64);
                self.backend.poll_tx_frame(&frame[hdr..]);
            }
        }
        self.queues[1] = q;
    }

    /// Copy backend frames into posted RX buffers.
    fn deliver_rx(&mut self, m: &mut Mem<'_>, c: &Counters) {
        let hdr_len = self.hdr_len();
        // `virtio_net_hdr_v1.num_buffers` = 1 (no MRG_RXBUF).
        let mut hdr = [0u8; NET_HDR_V1_LEN];
        hdr[10] = 1;
        let hdr = &hdr[..hdr_len];
        let mut q = self.queues[0];
        loop {
            let Some(frame) = self.pending_rx.take().or_else(|| self.backend.poll_rx_frame()) else {
                break;
            };
            let Some(head) = q.pop(m) else {
                self.pending_rx = Some(frame);
                break;
            };
            let mut src: [&[u8]; 2] = [hdr, &frame];
            let mut written = 0usize;
            let mut i = head;
            for _ in 0..q.size {
                let Some((addr, len, flags, next)) = q.desc_at(m, i) else {
                    break;
                };
                if flags & DESC_F_WRITE != 0 {
                    let mut room = len as usize;
                    let mut at = addr;
                    while room > 0 && !(src[0].is_empty() && src[1].is_empty()) {
                        let part = if src[0].is_empty() { 1 } else { 0 };
                        let n = room.min(src[part].len());
                        if let Some(dst) = m.slice_mut(at, n) {
                            dst.copy_from_slice(&src[part][..n]);
                        }
                        src[part] = &src[part][n..];
                        at += n as u64;
                        room -= n;
                        written += n;
                    }
                }
                if flags & DESC_F_NEXT == 0 {
                    break;
                }
                i = next;
            }
            q.push_used(m, head, written as u32);
            self.isr |= 1;
            bump(&c.rx_frames, 1);
            bump(&c.rx_bytes, frame.len() as u64);
        }
        self.queues[0] = q;
    }

    /// The guest has nothing to do: service the backend (blocking briefly
    /// when idle) and hand over whatever arrived.
    fn idle(&mut self, m: &mut Mem<'_>, c: &Counters) {
        if self.pending_rx.is_none() {
            self.backend
                .poll_idle(Duration::from_millis(IDLE_POLL_MS as u64));
        }
        self.deliver_rx(m, c);
    }
}

/// Virtio 1.0 vendor capabilities at config `0x40..0x84` (all in `BAR4`).
fn modern_cap_dword(reg: u8) -> u32 {
    // (cap offset, next, length, cfg_type, bar offset, bar length)
    const CAPS: [(u8, u8, u8, u8, u32, u32); 4] = [
        (0x40, 0x50, 16, 1, MODERN_COMMON as u32, 0x38),
        (0x50, 0x64, 20, 2, MODERN_NOTIFY as u32, 0x1000),
        (0x64, 0x74, 16, 3, MODERN_ISR as u32, 4),
        (0x74, 0x00, 16, 4, MODERN_DEVICE as u32, 0x100),
    ];
    for (at, next, len, ty, off, blen) in CAPS {
        if reg < at || reg >= at + len {
            continue;
        }
        return match reg - at {
            0 => 0x09 | (u32::from(next) << 8) | (u32::from(len) << 16) | (u32::from(ty) << 24),
            4 => 4, // bar
            8 => off,
            12 => blen,
            16 => NOTIFY_MULT,
            _ => 0,
        };
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pci_probe_sees_one_virtio_net_function() {
        let mut d = Inner::new(Transport::Legacy, Box::new(UserSwitchBackend::default()));
        d.pci_addr = 0x8000_0000 | (u32::from(PCI_DEVICE) << 11);
        assert_eq!(d.pci_read(0, 4), 0x1000_1af4);
        assert_eq!(d.pci_read(2, 2), 0x1000);
        d.pci_addr |= 0x10;
        assert_eq!(d.pci_read(0, 4), u32::from(IO_BASE) | 1);
        d.pci_write(0, 4, u32::MAX);
        assert_eq!(d.pci_read(0, 4), 0xffff_ff01);
        d.pci_write(0, 4, u32::from(IO_BASE) | 1);
        assert_eq!(d.pci_read(0, 4), u32::from(IO_BASE) | 1);
        d.pci_addr = 0x8000_0000 | (4 << 11);
        assert_eq!(d.pci_read(0, 4), u32::MAX);
        assert!(
            VirtioNetEmulator::handles_port(0xcfe)
                && VirtioNetEmulator::handles_port(IO_BASE + 0x13)
        );
        assert!(!VirtioNetEmulator::handles_port(0x3f8));
    }

    #[test]
    fn modern_function_exposes_virtio_1_capabilities() {
        let mut d = Inner::new(Transport::Modern, Box::new(UserSwitchBackend::default()));
        let base = 0x8000_0000 | (u32::from(PCI_DEVICE) << 11);
        let rd = |d: &mut Inner, reg: u32| {
            d.pci_addr = base | reg;
            d.pci_read(0, 4)
        };
        assert_eq!(rd(&mut d, 0), 0x1041_1af4);
        assert_ne!(rd(&mut d, 0x04) & (1 << 20), 0, "capability list");
        assert_eq!(rd(&mut d, 0x10), 0, "no legacy BAR0");
        assert_eq!(rd(&mut d, 0x20), MODERN_BAR_GPA as u32 | 0b100);
        // Walk the capability list as a driver would.
        let mut ptr = rd(&mut d, 0x34) & 0xfc;
        let mut seen = Vec::new();
        while ptr != 0 {
            let head = rd(&mut d, ptr);
            assert_eq!(head & 0xff, 0x09);
            let ty = head >> 24;
            seen.push((ty, rd(&mut d, ptr + 4) & 0xff, rd(&mut d, ptr + 8)));
            if ty == 2 {
                assert_eq!(rd(&mut d, ptr + 16), NOTIFY_MULT);
            }
            ptr = (head >> 8) & 0xfc;
        }
        assert_eq!(
            seen,
            [(1, 4, 0), (2, 4, 0x3000), (3, 4, 0x1000), (4, 4, 0x2000)]
        );
        // BAR sizing, then relocation.
        d.pci_addr = base | 0x20;
        d.pci_write(0, 4, u32::MAX);
        assert_eq!(d.pci_read(0, 4), !(MODERN_BAR_LEN as u32 - 1) | 0b100);
        d.pci_write(0, 4, 0xfe02_0000);
        assert_eq!(d.bar4, 0xfe02_0000);
        // FEATURES_OK only with VERSION_1.
        d.common_write(0x14, 1, u64::from(STATUS_FEATURES_OK | 3));
        assert_eq!(d.common_read(0x14, 1) as u8 & STATUS_FEATURES_OK, 0);
        d.common_write(0x08, 4, 1);
        d.common_write(0x0c, 4, 1);
        d.common_write(0x14, 1, u64::from(STATUS_FEATURES_OK | 3));
        assert!(d.version_1());
        assert_eq!(d.hdr_len(), NET_HDR_V1_LEN);
        // 64-bit queue addresses in two halves.
        d.common_write(0x16, 2, 1);
        d.common_write(0x18, 2, 64);
        d.common_write(0x20, 4, 0x2345_6000);
        d.common_write(0x24, 4, 0x1);
        assert_eq!(d.queues[1].desc, 0x1_2345_6000);
        assert_eq!(d.queues[1].size, 64);
        assert_eq!(d.common_read(0x1e, 2), 1);
    }
}
