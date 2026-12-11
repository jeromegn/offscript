//! Unprivileged user-mode `virtio-net` device + Ethernet/IPv4 switch for
//! `FLAG_RING0_NET` guests (Track BM-3).
//!
//! The guest's Ring-0 driver (`offscript-unikernel-net`) talks to a
//! transitional virtio-net PCI function through legacy port I/O; every access
//! is a KVM `IoIn` / `IoOut` exit that [`run_cwasm_once`](crate::run_cwasm_once)
//! forwards here when [`RunRequest::virtio_net`](crate::RunRequest) is set.
//! No TAP device, bridge or `CAP_NET_ADMIN` is needed. Real Ethernet frames
//! from the guest are terminated by a small host-side switch:
//!
//! - **PCI**: configuration mechanism #1 (`0xCF8`/`0xCFC`) with one device at
//!   `00:03.0` (`1af4:1000`, class `0x020000`) and a 256-byte I/O `BAR0` at
//!   [`IO_BASE`].
//! - **virtio**: legacy register block, two split virtqueues (RX = 0,
//!   TX = 1) of [`QUEUE_SIZE`] entries, the 10-byte `virtio_net_hdr`, and the
//!   Offscript trust-anchor window at `BAR0 + 0xF0` (`"OFTA"`).
//! - **ARP** for every address of `10.0.2.0/24` except the guest's
//!   (answered with [`GATEWAY_MAC`]).
//! - **DNS** (UDP `10.0.2.3:53`): `A` records from [`VirtioNetEmulator::add_host`];
//!   everything else is `NXDOMAIN`.
//! - **TCP** NAT to host sockets: guest connections to
//!   [`VirtioNetEmulator::forward`] targets (or any port of the gateway
//!   `10.0.2.2`, mapped to `127.0.0.1`) are relayed over a host `TcpStream`;
//!   [`VirtioNetEmulator::listen_inbound`] binds a loopback `TcpListener`
//!   whose connections are opened *into* the guest (a SYN from the gateway).
//!
//! The link is lossless and in-order, so the TCP endpoint never retransmits:
//! it honours the guest's advertised window and MSS, advertises its own
//! window from the bytes it still has to hand to the host socket, and does not
//! negotiate window scaling or SACK. Frames waiting for guest RX buffers are
//! queued (bounded by the TCP windows).
//!
//! The guest's idle hint is a read of the virtio `ISR` register: the device
//! then services host sockets and, if nothing is pending, blocks in `poll(2)`
//! for at most [`IDLE_POLL_MS`].

use std::collections::{HashMap, VecDeque};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use offscript_unikernel_abi::{HC_HOST_CALL, HC_YIELD_ASYNC};

pub const PCI_CONFIG_ADDRESS: u16 = 0xcf8;
pub const PCI_CONFIG_DATA: u16 = 0xcfc;
/// Legacy virtio-pci I/O `BAR0` (256 bytes).
pub const IO_BASE: u16 = 0xc000;
pub const IO_LEN: u16 = 0x100;
/// PCI device number of the NIC on bus 0.
pub const PCI_DEVICE: u8 = 3;
pub const QUEUE_SIZE: u16 = 256;
pub const IDLE_POLL_MS: i32 = 1;

pub const GUEST_MAC: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
pub const GATEWAY_MAC: [u8; 6] = [0x52, 0x55, 0x0a, 0x00, 0x02, 0x02];
pub const GATEWAY_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
pub const DNS_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 3);
pub const DEFAULT_GUEST_IP: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);
const SUBNET: [u8; 3] = [10, 0, 2];

const NET_HDR_LEN: usize = 10;
const MAX_FRAME: usize = 1514;
/// Our advertised MSS (Ethernet MTU 1500 − IPv4 − TCP headers).
const OUR_MSS: u16 = 1460;
/// Receive window we advertise (no window scaling).
const OUR_WINDOW: usize = 65535;
/// Upper bound on frames waiting for guest RX buffers.
const MAX_PENDING_RX: usize = 4096;
const SYN_RETRY: Duration = Duration::from_millis(5);
const SYN_RETRY_LIMIT: u32 = 2000;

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
const DESC_F_NEXT: u16 = 1;
const DESC_F_WRITE: u16 = 2;

/// Counters for assertions and benchmarks.
#[derive(Clone, Copy, Debug, Default)]
pub struct EmulatorStats {
    /// Port-I/O exits handled by the device (PCI + virtio registers).
    pub pio_exits: u64,
    pub queue_notifies: u64,
    pub isr_reads: u64,
    /// Ethernet frames transmitted by the guest / delivered to it.
    pub tx_frames: u64,
    pub rx_frames: u64,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub dns_queries: u64,
    pub tcp_outbound: u64,
    pub tcp_inbound: u64,
    pub tcp_resets: u64,
    /// `HC_HOST_CALL` / `HC_YIELD_ASYNC` hypercalls seen while attached.
    pub host_calls: u64,
    pub yields: u64,
}

#[derive(Default)]
struct Counters {
    pio_exits: AtomicU64,
    queue_notifies: AtomicU64,
    isr_reads: AtomicU64,
    tx_frames: AtomicU64,
    rx_frames: AtomicU64,
    tx_bytes: AtomicU64,
    rx_bytes: AtomicU64,
    dns_queries: AtomicU64,
    tcp_outbound: AtomicU64,
    tcp_inbound: AtomicU64,
    tcp_resets: AtomicU64,
    host_calls: AtomicU64,
    yields: AtomicU64,
}

fn bump(c: &AtomicU64, n: u64) {
    c.fetch_add(n, Ordering::Relaxed);
}

/// The device + switch. `Sync`: the vCPU thread drives it through
/// `&VirtioNetEmulator` while a test thread configures it or requests
/// shutdown.
pub struct VirtioNetEmulator {
    inner: Mutex<Inner>,
    shutdown: AtomicBool,
    counters: Counters,
}

impl Default for VirtioNetEmulator {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtioNetEmulator {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::new()),
            shutdown: AtomicBool::new(false),
            counters: Counters::default(),
        }
    }

    /// Answer DNS `A` queries for `name` with `ip`.
    pub fn add_host(&self, name: &str, ip: Ipv4Addr) {
        self.lock().sw.hosts.insert(name.to_ascii_lowercase(), ip);
    }

    /// Relay guest TCP connections to `ip:port` to the host address `target`.
    pub fn forward(&self, ip: Ipv4Addr, port: u16, target: SocketAddr) {
        self.lock().sw.forwards.insert((ip, port), target);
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
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        l.set_nonblocking(true)?;
        let addr = l.local_addr()?;
        self.lock().sw.listeners.push((l, guest_port));
        Ok(addr)
    }

    /// Ask the guest to stop (the VMM sets `FLAG_SHUTDOWN` on its next
    /// device exit).
    pub fn request_shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
    }

    pub fn shutdown_requested(&self) -> bool {
        self.shutdown.load(Ordering::Acquire)
    }

    /// `true` for ports this device decodes.
    pub fn handles_port(port: u16) -> bool {
        (PCI_CONFIG_ADDRESS..=PCI_CONFIG_DATA + 3).contains(&port)
            || (IO_BASE..IO_BASE + IO_LEN).contains(&port)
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
        EmulatorStats {
            pio_exits: l(&c.pio_exits),
            queue_notifies: l(&c.queue_notifies),
            isr_reads: l(&c.isr_reads),
            tx_frames: l(&c.tx_frames),
            rx_frames: l(&c.rx_frames),
            tx_bytes: l(&c.tx_bytes),
            rx_bytes: l(&c.rx_bytes),
            dns_queries: l(&c.dns_queries),
            tcp_outbound: l(&c.tcp_outbound),
            tcp_inbound: l(&c.tcp_inbound),
            tcp_resets: l(&c.tcp_resets),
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
        } else if (IO_BASE..IO_BASE + IO_LEN).contains(&port) {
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
        let mut buf = [0u8; 4];
        let n = data.len().min(4);
        buf[..n].copy_from_slice(&data[..n]);
        let v = u32::from_le_bytes(buf);
        let mut g = self.lock();
        if port == PCI_CONFIG_ADDRESS && data.len() == 4 {
            g.pci_addr = v;
        } else if (PCI_CONFIG_DATA..PCI_CONFIG_DATA + 4).contains(&port) {
            g.pci_write(port - PCI_CONFIG_DATA, data.len(), v);
        } else if (IO_BASE..IO_BASE + IO_LEN).contains(&port) {
            let mut m = Mem {
                bytes: mem,
                gpa: mem_gpa,
            };
            g.reg_write(port - IO_BASE, v, &mut m, &self.counters);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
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

#[derive(Clone, Copy, Default)]
struct Vq {
    /// Guest page frame of the ring (0 = not configured).
    pfn: u32,
    last_avail: u16,
}

impl Vq {
    fn desc(&self) -> u64 {
        u64::from(self.pfn) << 12
    }
    fn avail(&self) -> u64 {
        self.desc() + 16 * u64::from(QUEUE_SIZE)
    }
    fn used(&self) -> u64 {
        (self.avail() + 6 + 2 * u64::from(QUEUE_SIZE)).next_multiple_of(4096)
    }

    /// Next available descriptor head, if any.
    fn pop(&mut self, m: &Mem<'_>) -> Option<u16> {
        if self.pfn == 0 {
            return None;
        }
        let idx = m.r16(self.avail() + 2)?;
        if idx == self.last_avail {
            return None;
        }
        let slot = u64::from(self.last_avail % QUEUE_SIZE);
        let head = m.r16(self.avail() + 4 + 2 * slot)?;
        self.last_avail = self.last_avail.wrapping_add(1);
        Some(head)
    }

    /// `(addr, len, flags, next)` of descriptor `i`.
    fn desc_at(&self, m: &Mem<'_>, i: u16) -> Option<(u64, u32, u16, u16)> {
        let b = m.slice(self.desc() + 16 * u64::from(i % QUEUE_SIZE), 16)?;
        Some((
            u64::from_le_bytes(b[0..8].try_into().ok()?),
            u32::from_le_bytes(b[8..12].try_into().ok()?),
            u16::from_le_bytes([b[12], b[13]]),
            u16::from_le_bytes([b[14], b[15]]),
        ))
    }

    fn push_used(&self, m: &mut Mem<'_>, head: u16, len: u32) {
        let used = self.used();
        let Some(idx) = m.r16(used + 2) else { return };
        let slot = used + 4 + 8 * u64::from(idx % QUEUE_SIZE);
        m.w32(slot, u32::from(head));
        m.w32(slot + 4, len);
        // Ring entry before index (the guest reads the index first).
        std::sync::atomic::fence(Ordering::Release);
        m.w16(used + 2, idx.wrapping_add(1));
    }
}

// ---------------------------------------------------------------------------
// Device registers
// ---------------------------------------------------------------------------

struct Inner {
    pci_addr: u32,
    pci_command: u16,
    bar_sizing: bool,
    guest_features: u32,
    status: u8,
    queue_sel: u16,
    queues: [Vq; 2],
    isr: u8,
    prov: Vec<u8>,
    prov_pos: usize,
    sw: Switch,
}

impl Inner {
    fn new() -> Self {
        Self {
            pci_addr: 0,
            pci_command: 0,
            bar_sizing: false,
            guest_features: 0,
            status: 0,
            queue_sel: 0,
            queues: [Vq::default(); 2],
            isr: 0,
            prov: Vec::new(),
            prov_pos: 0,
            sw: Switch::new(),
        }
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
        match reg {
            0x00 => (0x1000 << 16) | 0x1af4,
            0x04 => u32::from(self.pci_command),
            0x08 => 0x0200_0000, // class: network / ethernet, revision 0
            0x10 if self.bar_sizing => !(u32::from(IO_LEN) - 1) | 1,
            0x10 => u32::from(IO_BASE) | 1,
            0x2c => (1 << 16) | 0x1af4, // subsystem: virtio network device
            0x3c => 0x0000_010b,        // INTA#, line 11 (unused: polled driver)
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
            (0x10, 0, 4) => self.bar_sizing = v == u32::MAX,
            _ => {}
        }
    }

    fn reg_read(&mut self, off: u16, width: usize) -> u32 {
        match off {
            REG_DEVICE_FEATURES => F_MAC | F_STATUS,
            REG_GUEST_FEATURES => self.guest_features,
            REG_QUEUE_PFN => self
                .queues
                .get(self.queue_sel as usize)
                .map_or(0, |q| q.pfn),
            REG_QUEUE_SIZE => {
                if (self.queue_sel as usize) < self.queues.len() {
                    u32::from(QUEUE_SIZE)
                } else {
                    0
                }
            }
            REG_QUEUE_SELECT => u32::from(self.queue_sel),
            REG_STATUS => u32::from(self.status),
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
            o if (REG_CONFIG..REG_CONFIG + 8).contains(&o) => {
                // MAC (6 bytes) then `status` (u16, LINK_UP = 1).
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
                let s = usize::from(o - REG_CONFIG);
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
                    *q = Vq {
                        pfn: v,
                        last_avail: 0,
                    };
                }
            }
            REG_QUEUE_SELECT => self.queue_sel = v as u16,
            REG_QUEUE_NOTIFY => {
                bump(&c.queue_notifies, 1);
                if v as u16 == 1 {
                    self.process_tx(m, c);
                }
                self.sw.pump(c);
                self.deliver_rx(m, c);
            }
            REG_STATUS => {
                self.status = v as u8;
                if self.status == 0 {
                    self.queues = [Vq::default(); 2];
                    self.guest_features = 0;
                    self.isr = 0;
                }
            }
            _ => {}
        }
    }

    /// Drain the TX queue into the switch.
    fn process_tx(&mut self, m: &mut Mem<'_>, c: &Counters) {
        let mut q = self.queues[1];
        let mut frame = Vec::with_capacity(NET_HDR_LEN + MAX_FRAME);
        while let Some(head) = q.pop(m) {
            frame.clear();
            let mut i = head;
            for _ in 0..QUEUE_SIZE {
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
            if frame.len() > NET_HDR_LEN {
                bump(&c.tx_frames, 1);
                bump(&c.tx_bytes, (frame.len() - NET_HDR_LEN) as u64);
                self.sw.handle_frame(&frame[NET_HDR_LEN..], c);
            }
        }
        self.queues[1] = q;
    }

    /// Copy queued frames into posted RX buffers.
    fn deliver_rx(&mut self, m: &mut Mem<'_>, c: &Counters) {
        let mut q = self.queues[0];
        while !self.sw.rx.is_empty() {
            let Some(head) = q.pop(m) else { break };
            let frame = self.sw.rx.pop_front().unwrap_or_default();
            let hdr = [0u8; NET_HDR_LEN];
            let mut src: [&[u8]; 2] = [&hdr, &frame];
            let mut written = 0usize;
            let mut i = head;
            for _ in 0..QUEUE_SIZE {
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

    /// The guest has nothing to do: service host sockets (blocking briefly
    /// when idle) and hand over whatever arrived.
    fn idle(&mut self, m: &mut Mem<'_>, c: &Counters) {
        if self.sw.rx.is_empty() && !self.sw.pump(c) {
            self.sw.wait(IDLE_POLL_MS);
            self.sw.pump(c);
        }
        self.deliver_rx(m, c);
    }
}

// ---------------------------------------------------------------------------
// Ethernet / IPv4 switch
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TcpState {
    /// Inbound: we sent SYN to the guest.
    SynSent,
    /// Outbound: we answered the guest's SYN.
    SynReceived,
    Established,
}

struct Conn {
    guest_port: u16,
    remote_ip: Ipv4Addr,
    remote_port: u16,
    sock: TcpStream,
    state: TcpState,
    iss: u32,
    snd_una: u32,
    snd_nxt: u32,
    rcv_nxt: u32,
    guest_wnd: u32,
    guest_mss: usize,
    to_host: Vec<u8>,
    host_eof: bool,
    host_wr_shut: bool,
    fin_sent: bool,
    guest_fin: bool,
    syn_retry_at: Option<Instant>,
    syn_retries: u32,
    dead: bool,
}

struct Switch {
    guest_ip: Ipv4Addr,
    hosts: HashMap<String, Ipv4Addr>,
    forwards: HashMap<(Ipv4Addr, u16), SocketAddr>,
    listeners: Vec<(TcpListener, u16)>,
    conns: Vec<Conn>,
    rx: VecDeque<Vec<u8>>,
    ip_id: u16,
    next_port: u16,
    isn: u32,
    scratch: Vec<u8>,
}

impl Switch {
    fn new() -> Self {
        let seed = Instant::now().elapsed().subsec_nanos() ^ std::process::id();
        Self {
            guest_ip: DEFAULT_GUEST_IP,
            hosts: HashMap::new(),
            forwards: HashMap::new(),
            listeners: Vec::new(),
            conns: Vec::new(),
            rx: VecDeque::new(),
            ip_id: 1,
            next_port: 40000,
            isn: seed.wrapping_mul(2654435761),
            scratch: vec![0; 64 << 10],
        }
    }

    fn handle_frame(&mut self, f: &[u8], c: &Counters) {
        if f.len() < 14 {
            return;
        }
        match u16::from_be_bytes([f[12], f[13]]) {
            0x0806 => self.handle_arp(&f[14..]),
            0x0800 => self.handle_ipv4(&f[14..], c),
            _ => {}
        }
    }

    fn handle_arp(&mut self, a: &[u8]) {
        if a.len() < 28 || u16::from_be_bytes([a[6], a[7]]) != 1 {
            return;
        }
        let sha: [u8; 6] = a[8..14].try_into().unwrap();
        let spa = Ipv4Addr::new(a[14], a[15], a[16], a[17]);
        let tpa = [a[24], a[25], a[26], a[27]];
        if !spa.is_unspecified() {
            self.guest_ip = spa;
        }
        if tpa[..3] != SUBNET || Ipv4Addr::from(tpa) == self.guest_ip {
            return;
        }
        let mut p = Vec::with_capacity(28);
        p.extend_from_slice(&[0, 1, 8, 0, 6, 4, 0, 2]);
        p.extend_from_slice(&GATEWAY_MAC);
        p.extend_from_slice(&tpa);
        p.extend_from_slice(&sha);
        p.extend_from_slice(&spa.octets());
        self.emit(sha, 0x0806, &p);
    }

    fn handle_ipv4(&mut self, p: &[u8], c: &Counters) {
        if p.len() < 20 || p[0] >> 4 != 4 {
            return;
        }
        let ihl = usize::from(p[0] & 0xf) * 4;
        let total = usize::from(u16::from_be_bytes([p[2], p[3]])).min(p.len());
        if ihl < 20 || total < ihl || u16::from_be_bytes([p[6], p[7]]) & 0x3fff != 0 {
            return; // malformed or fragmented
        }
        let src = Ipv4Addr::new(p[12], p[13], p[14], p[15]);
        let dst = Ipv4Addr::new(p[16], p[17], p[18], p[19]);
        if !src.is_unspecified() {
            self.guest_ip = src;
        }
        let payload = &p[ihl..total];
        match p[9] {
            17 => self.handle_udp(dst, payload, c),
            6 => self.handle_tcp(dst, payload, c),
            _ => {}
        }
    }

    fn handle_udp(&mut self, dst: Ipv4Addr, u: &[u8], c: &Counters) {
        if u.len() < 8 {
            return;
        }
        let sport = u16::from_be_bytes([u[0], u[1]]);
        let dport = u16::from_be_bytes([u[2], u[3]]);
        if dst != DNS_IP || dport != 53 {
            return;
        }
        bump(&c.dns_queries, 1);
        if let Some(reply) = self.dns_reply(&u[8..]) {
            self.send_udp(DNS_IP, 53, sport, &reply);
        }
    }

    fn dns_reply(&self, q: &[u8]) -> Option<Vec<u8>> {
        if q.len() < 12 || u16::from_be_bytes([q[4], q[5]]) != 1 {
            return None;
        }
        let mut i = 12;
        let mut name = String::new();
        loop {
            let len = usize::from(*q.get(i)?);
            i += 1;
            if len == 0 {
                break;
            }
            if len > 63 {
                return None;
            }
            if !name.is_empty() {
                name.push('.');
            }
            name.push_str(&String::from_utf8_lossy(q.get(i..i + len)?).to_ascii_lowercase());
            i += len;
        }
        let qtype = u16::from_be_bytes([*q.get(i)?, *q.get(i + 1)?]);
        let question = &q[12..i + 4];
        let known = self.hosts.get(&name).copied();
        let answer = known.filter(|_| qtype == 1);
        let rcode = if known.is_some() { 0 } else { 3 };
        let mut r = Vec::with_capacity(12 + question.len() + 16);
        r.extend_from_slice(&q[0..2]);
        r.extend_from_slice(&(0x8180u16 | rcode).to_be_bytes());
        r.extend_from_slice(&1u16.to_be_bytes());
        r.extend_from_slice(&u16::from(answer.is_some()).to_be_bytes());
        r.extend_from_slice(&[0, 0, 0, 0]);
        r.extend_from_slice(question);
        if let Some(ip) = answer {
            r.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1]);
            r.extend_from_slice(&60u32.to_be_bytes());
            r.extend_from_slice(&4u16.to_be_bytes());
            r.extend_from_slice(&ip.octets());
        }
        Some(r)
    }

    fn handle_tcp(&mut self, dst: Ipv4Addr, t: &[u8], c: &Counters) {
        if t.len() < 20 {
            return;
        }
        let sport = u16::from_be_bytes([t[0], t[1]]);
        let dport = u16::from_be_bytes([t[2], t[3]]);
        let seq = u32::from_be_bytes(t[4..8].try_into().unwrap());
        let ack = u32::from_be_bytes(t[8..12].try_into().unwrap());
        let off = usize::from(t[12] >> 4) * 4;
        let flags = t[13];
        let wnd = u32::from(u16::from_be_bytes([t[14], t[15]]));
        if off < 20 || off > t.len() {
            return;
        }
        let (syn, ackf, fin, rst) = (
            flags & 0x02 != 0,
            flags & 0x10 != 0,
            flags & 0x01 != 0,
            flags & 0x04 != 0,
        );
        let mss = parse_mss(&t[20..off]);
        let data = &t[off..];

        let Some(ci) = self
            .conns
            .iter()
            .position(|k| k.guest_port == sport && k.remote_ip == dst && k.remote_port == dport)
        else {
            if syn && !ackf && !rst {
                self.open_outbound(dst, dport, sport, seq, wnd, mss, c);
            } else if !rst {
                bump(&c.tcp_resets, 1);
                let (s, a, fl) = if ackf {
                    (ack, 0, 0x04)
                } else {
                    (
                        0,
                        seq.wrapping_add(data.len() as u32 + u32::from(syn) + u32::from(fin)),
                        0x14,
                    )
                };
                self.send_tcp_raw(dst, dport, sport, s, a, fl, 0, &[], &[]);
            }
            return;
        };

        if rst {
            let k = &mut self.conns[ci];
            if k.state == TcpState::SynSent {
                // Guest not listening yet: retry the inbound SYN shortly.
                k.syn_retry_at = Some(Instant::now() + SYN_RETRY);
            } else {
                k.dead = true;
                let _ = k.sock.shutdown(Shutdown::Both);
            }
            return;
        }

        match self.conns[ci].state {
            TcpState::SynSent => {
                let k = &mut self.conns[ci];
                if syn && ackf && ack == k.snd_nxt {
                    k.rcv_nxt = seq.wrapping_add(1);
                    k.snd_una = ack;
                    k.guest_wnd = wnd;
                    k.guest_mss = mss.unwrap_or(536);
                    k.state = TcpState::Established;
                    k.syn_retry_at = None;
                    self.send_ack(ci);
                }
                return;
            }
            TcpState::SynReceived if syn && !ackf => {
                // Retransmitted SYN: repeat our SYN-ACK.
                let k = &self.conns[ci];
                let (g, r, rp, iss, rn) =
                    (k.guest_port, k.remote_ip, k.remote_port, k.iss, k.rcv_nxt);
                self.send_tcp_raw(
                    r,
                    rp,
                    g,
                    iss,
                    rn,
                    0x12,
                    OUR_WINDOW as u16,
                    &mss_option(),
                    &[],
                );
                return;
            }
            _ => {}
        }

        let mut need_ack = false;
        {
            let k = &mut self.conns[ci];
            if ackf {
                if k.state == TcpState::SynReceived && ack == k.snd_nxt {
                    k.state = TcpState::Established;
                }
                if seq_le(k.snd_una, ack) && seq_le(ack, k.snd_nxt) {
                    k.snd_una = ack;
                }
                k.guest_wnd = wnd;
            }
            if !data.is_empty() || fin {
                if seq == k.rcv_nxt {
                    if !data.is_empty() && !k.guest_fin {
                        k.to_host.extend_from_slice(data);
                        k.rcv_nxt = k.rcv_nxt.wrapping_add(data.len() as u32);
                    }
                    if fin && !k.guest_fin {
                        k.guest_fin = true;
                        k.rcv_nxt = k.rcv_nxt.wrapping_add(1);
                    }
                }
                // In-order or not, (re-)acknowledge what we have.
                need_ack = true;
            }
        }
        self.flush_to_host(ci, c);
        if need_ack {
            self.send_ack(ci);
        }
        self.reap();
    }

    #[allow(clippy::too_many_arguments)]
    fn open_outbound(
        &mut self,
        dst: Ipv4Addr,
        dport: u16,
        sport: u16,
        seq: u32,
        wnd: u32,
        mss: Option<usize>,
        c: &Counters,
    ) {
        let target = self.forwards.get(&(dst, dport)).copied().or_else(|| {
            (dst == GATEWAY_IP).then(|| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), dport))
        });
        let sock = target.and_then(|t| TcpStream::connect_timeout(&t, Duration::from_secs(2)).ok());
        let Some(sock) = sock else {
            bump(&c.tcp_resets, 1);
            self.send_tcp_raw(dst, dport, sport, 0, seq.wrapping_add(1), 0x14, 0, &[], &[]);
            return;
        };
        let _ = sock.set_nonblocking(true);
        let _ = sock.set_nodelay(true);
        bump(&c.tcp_outbound, 1);
        let iss = self.next_isn();
        self.conns.push(Conn {
            guest_port: sport,
            remote_ip: dst,
            remote_port: dport,
            sock,
            state: TcpState::SynReceived,
            iss,
            snd_una: iss,
            snd_nxt: iss.wrapping_add(1),
            rcv_nxt: seq.wrapping_add(1),
            guest_wnd: wnd,
            guest_mss: mss.unwrap_or(536),
            to_host: Vec::new(),
            host_eof: false,
            host_wr_shut: false,
            fin_sent: false,
            guest_fin: false,
            syn_retry_at: None,
            syn_retries: 0,
            dead: false,
        });
        self.send_tcp_raw(
            dst,
            dport,
            sport,
            iss,
            seq.wrapping_add(1),
            0x12,
            OUR_WINDOW as u16,
            &mss_option(),
            &[],
        );
    }

    fn next_isn(&mut self) -> u32 {
        self.isn = self
            .isn
            .wrapping_add(64_000)
            .wrapping_mul(1_103_515_245)
            .wrapping_add(12_345);
        self.isn
    }

    /// Service listeners, SYN retries, host sockets. Returns whether any
    /// frame was produced or any connection made progress.
    fn pump(&mut self, c: &Counters) -> bool {
        let before = self.rx.len();
        let mut progressed = false;
        // Accept inbound connections.
        let mut accepted = Vec::new();
        for (l, port) in &self.listeners {
            while let Ok((s, _)) = l.accept() {
                accepted.push((s, *port));
            }
        }
        for (sock, guest_port) in accepted {
            let _ = sock.set_nonblocking(true);
            let _ = sock.set_nodelay(true);
            bump(&c.tcp_inbound, 1);
            let iss = self.next_isn();
            let remote_port = self.next_port;
            self.next_port = if self.next_port >= 60999 {
                40000
            } else {
                self.next_port + 1
            };
            self.conns.push(Conn {
                guest_port,
                remote_ip: GATEWAY_IP,
                remote_port,
                sock,
                state: TcpState::SynSent,
                iss,
                snd_una: iss,
                snd_nxt: iss.wrapping_add(1),
                rcv_nxt: 0,
                guest_wnd: 0,
                guest_mss: 536,
                to_host: Vec::new(),
                host_eof: false,
                host_wr_shut: false,
                fin_sent: false,
                guest_fin: false,
                syn_retry_at: Some(Instant::now()),
                syn_retries: 0,
                dead: false,
            });
        }
        let now = Instant::now();
        for i in 0..self.conns.len() {
            if self.conns[i].dead {
                continue;
            }
            // (Re)send inbound SYNs.
            if self.conns[i].state == TcpState::SynSent {
                let k = &mut self.conns[i];
                if k.syn_retry_at.is_some_and(|t| t <= now) {
                    k.syn_retries += 1;
                    if k.syn_retries > SYN_RETRY_LIMIT {
                        k.dead = true;
                        continue;
                    }
                    k.syn_retry_at = Some(now + SYN_RETRY * 20);
                    let (r, rp, g, iss) = (k.remote_ip, k.remote_port, k.guest_port, k.iss);
                    self.send_tcp_raw(
                        r,
                        rp,
                        g,
                        iss,
                        0,
                        0x02,
                        OUR_WINDOW as u16,
                        &mss_option(),
                        &[],
                    );
                }
                continue;
            }
            progressed |= self.flush_to_host(i, c);
            if self.conns[i].state != TcpState::Established {
                continue;
            }
            progressed |= self.pull_from_host(i, c);
        }
        self.reap();
        progressed || self.rx.len() != before
    }

    /// Write buffered guest bytes to the host socket; half-close after the
    /// guest's FIN.
    fn flush_to_host(&mut self, i: usize, c: &Counters) -> bool {
        let k = &mut self.conns[i];
        let mut progressed = false;
        while !k.to_host.is_empty() {
            match k.sock.write(&k.to_host) {
                Ok(0) => break,
                Ok(n) => {
                    k.to_host.drain(..n);
                    progressed = true;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    k.dead = true;
                    let (r, rp, g, s, a) = (
                        k.remote_ip,
                        k.remote_port,
                        k.guest_port,
                        k.snd_nxt,
                        k.rcv_nxt,
                    );
                    bump(&c.tcp_resets, 1);
                    self.send_tcp_raw(r, rp, g, s, a, 0x14, 0, &[], &[]);
                    return true;
                }
            }
        }
        if k.to_host.capacity() > OUR_WINDOW && k.to_host.is_empty() {
            k.to_host = Vec::new();
        }
        if k.guest_fin && k.to_host.is_empty() && !k.host_wr_shut {
            let _ = k.sock.shutdown(Shutdown::Write);
            k.host_wr_shut = true;
            progressed = true;
        }
        if progressed && !k.dead {
            // Window update.
            self.send_ack(i);
        }
        progressed
    }

    /// Read host bytes into segments while the guest's window allows.
    fn pull_from_host(&mut self, i: usize, c: &Counters) -> bool {
        let mut progressed = false;
        loop {
            let k = &mut self.conns[i];
            if k.host_eof || k.dead {
                break;
            }
            let in_flight = k.snd_nxt.wrapping_sub(k.snd_una);
            let room = k.guest_wnd.saturating_sub(in_flight) as usize;
            let n = room
                .min(k.guest_mss)
                .min(OUR_MSS as usize)
                .min(self.scratch.len());
            if n == 0 {
                break;
            }
            match k.sock.read(&mut self.scratch[..n]) {
                Ok(0) => {
                    k.host_eof = true;
                    progressed = true;
                }
                Ok(got) => {
                    let (r, rp, g, s, a) = (
                        k.remote_ip,
                        k.remote_port,
                        k.guest_port,
                        k.snd_nxt,
                        k.rcv_nxt,
                    );
                    k.snd_nxt = k.snd_nxt.wrapping_add(got as u32);
                    let wnd = Self::window(k);
                    let data = std::mem::take(&mut self.scratch);
                    self.send_tcp_raw(r, rp, g, s, a, 0x18, wnd, &[], &data[..got]);
                    self.scratch = data;
                    progressed = true;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    k.dead = true;
                    let (r, rp, g, s, a) = (
                        k.remote_ip,
                        k.remote_port,
                        k.guest_port,
                        k.snd_nxt,
                        k.rcv_nxt,
                    );
                    bump(&c.tcp_resets, 1);
                    self.send_tcp_raw(r, rp, g, s, a, 0x14, 0, &[], &[]);
                    return true;
                }
            }
        }
        let k = &mut self.conns[i];
        if k.host_eof && !k.fin_sent && !k.dead {
            let (r, rp, g, s, a) = (
                k.remote_ip,
                k.remote_port,
                k.guest_port,
                k.snd_nxt,
                k.rcv_nxt,
            );
            k.snd_nxt = k.snd_nxt.wrapping_add(1);
            k.fin_sent = true;
            let wnd = Self::window(k);
            self.send_tcp_raw(r, rp, g, s, a, 0x11, wnd, &[], &[]);
            progressed = true;
        }
        progressed
    }

    fn window(k: &Conn) -> u16 {
        OUR_WINDOW.saturating_sub(k.to_host.len()) as u16
    }

    fn send_ack(&mut self, i: usize) {
        let k = &self.conns[i];
        let (r, rp, g, s, a, w) = (
            k.remote_ip,
            k.remote_port,
            k.guest_port,
            k.snd_nxt,
            k.rcv_nxt,
            Self::window(k),
        );
        self.send_tcp_raw(r, rp, g, s, a, 0x10, w, &[], &[]);
    }

    /// Drop connections that are fully closed (or failed).
    fn reap(&mut self) {
        self.conns.retain(|k| {
            let closed =
                k.fin_sent && k.guest_fin && k.snd_una == k.snd_nxt && k.to_host.is_empty();
            !(k.dead || closed)
        });
    }

    /// Block until a host socket is ready or `timeout_ms` passes.
    fn wait(&self, timeout_ms: i32) {
        let mut fds: Vec<libc::pollfd> =
            Vec::with_capacity(self.listeners.len() + self.conns.len());
        for (l, _) in &self.listeners {
            fds.push(libc::pollfd {
                fd: l.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
        for k in &self.conns {
            if k.state != TcpState::Established || k.dead {
                continue;
            }
            let mut ev = 0;
            let room = k
                .guest_wnd
                .saturating_sub(k.snd_nxt.wrapping_sub(k.snd_una));
            if !k.host_eof && room > 0 {
                ev |= libc::POLLIN;
            }
            if !k.to_host.is_empty() {
                ev |= libc::POLLOUT;
            }
            if ev != 0 {
                fds.push(libc::pollfd {
                    fd: k.sock.as_raw_fd(),
                    events: ev,
                    revents: 0,
                });
            }
        }
        if fds.is_empty() {
            std::thread::sleep(Duration::from_millis(timeout_ms as u64));
            return;
        }
        // SAFETY: `fds` is a valid, exclusively borrowed `pollfd` array.
        unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) };
    }

    #[allow(clippy::too_many_arguments)]
    fn send_tcp_raw(
        &mut self,
        src: Ipv4Addr,
        sport: u16,
        dport: u16,
        seq: u32,
        ack: u32,
        flags: u8,
        wnd: u16,
        opts: &[u8],
        data: &[u8],
    ) {
        let hl = 20 + opts.len();
        let mut t = Vec::with_capacity(hl + data.len());
        t.extend_from_slice(&sport.to_be_bytes());
        t.extend_from_slice(&dport.to_be_bytes());
        t.extend_from_slice(&seq.to_be_bytes());
        t.extend_from_slice(&ack.to_be_bytes());
        t.push(((hl / 4) as u8) << 4);
        t.push(flags);
        t.extend_from_slice(&wnd.to_be_bytes());
        t.extend_from_slice(&[0, 0, 0, 0]);
        t.extend_from_slice(opts);
        t.extend_from_slice(data);
        let sum = l4_checksum(src, self.guest_ip, 6, &t);
        t[16..18].copy_from_slice(&sum.to_be_bytes());
        self.send_ipv4(src, 6, &t);
    }

    fn send_udp(&mut self, src: Ipv4Addr, sport: u16, dport: u16, data: &[u8]) {
        let mut u = Vec::with_capacity(8 + data.len());
        u.extend_from_slice(&sport.to_be_bytes());
        u.extend_from_slice(&dport.to_be_bytes());
        u.extend_from_slice(&((8 + data.len()) as u16).to_be_bytes());
        u.extend_from_slice(&[0, 0]);
        u.extend_from_slice(data);
        let sum = match l4_checksum(src, self.guest_ip, 17, &u) {
            0 => 0xffff,
            s => s,
        };
        u[6..8].copy_from_slice(&sum.to_be_bytes());
        self.send_ipv4(src, 17, &u);
    }

    fn send_ipv4(&mut self, src: Ipv4Addr, proto: u8, payload: &[u8]) {
        let mut p = Vec::with_capacity(20 + payload.len());
        p.extend_from_slice(&[0x45, 0]);
        p.extend_from_slice(&((20 + payload.len()) as u16).to_be_bytes());
        p.extend_from_slice(&self.ip_id.to_be_bytes());
        self.ip_id = self.ip_id.wrapping_add(1);
        p.extend_from_slice(&[0x40, 0, 64, proto, 0, 0]);
        p.extend_from_slice(&src.octets());
        p.extend_from_slice(&self.guest_ip.octets());
        let sum = !fold(sum_words(&p, 0));
        p[10..12].copy_from_slice(&sum.to_be_bytes());
        p.extend_from_slice(payload);
        self.emit(GUEST_MAC, 0x0800, &p);
    }

    fn emit(&mut self, dst: [u8; 6], ethertype: u16, payload: &[u8]) {
        if self.rx.len() >= MAX_PENDING_RX {
            return;
        }
        let mut f = Vec::with_capacity(14 + payload.len());
        f.extend_from_slice(&dst);
        f.extend_from_slice(&GATEWAY_MAC);
        f.extend_from_slice(&ethertype.to_be_bytes());
        f.extend_from_slice(payload);
        self.rx.push_back(f);
    }
}

fn seq_le(a: u32, b: u32) -> bool {
    (b.wrapping_sub(a) as i32) >= 0
}

fn mss_option() -> [u8; 4] {
    let m = OUR_MSS.to_be_bytes();
    [2, 4, m[0], m[1]]
}

fn parse_mss(mut o: &[u8]) -> Option<usize> {
    while let Some(&kind) = o.first() {
        match kind {
            0 => break,
            1 => o = &o[1..],
            _ => {
                let len = usize::from(*o.get(1)?);
                if len < 2 || len > o.len() {
                    break;
                }
                if kind == 2 && len == 4 {
                    return Some(usize::from(u16::from_be_bytes([o[2], o[3]])));
                }
                o = &o[len..];
            }
        }
    }
    None
}

fn sum_words(b: &[u8], mut acc: u32) -> u32 {
    let mut chunks = b.chunks_exact(2);
    for w in &mut chunks {
        acc = acc.wrapping_add(u32::from(u16::from_be_bytes([w[0], w[1]])));
    }
    if let [last] = chunks.remainder() {
        acc = acc.wrapping_add(u32::from(*last) << 8);
    }
    acc
}

fn fold(mut acc: u32) -> u16 {
    while acc >> 16 != 0 {
        acc = (acc & 0xffff) + (acc >> 16);
    }
    acc as u16
}

fn l4_checksum(src: Ipv4Addr, dst: Ipv4Addr, proto: u8, seg: &[u8]) -> u16 {
    let mut acc = sum_words(&src.octets(), 0);
    acc = sum_words(&dst.octets(), acc);
    acc = acc
        .wrapping_add(u32::from(proto))
        .wrapping_add(seg.len() as u32);
    !fold(sum_words(seg, acc))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_matches_rfc1071_example() {
        // RFC 1071 §3 sample: 0x0001 0xf203 0xf4f5 0xf6f7 -> sum 0xddf2.
        assert_eq!(
            fold(sum_words(
                &[0x00, 0x01, 0xf2, 0x03, 0xf4, 0xf5, 0xf6, 0xf7],
                0
            )),
            0xddf2
        );
    }

    #[test]
    fn dns_answers_known_names_and_nxdomain() {
        let mut sw = Switch::new();
        sw.hosts
            .insert("api.test.local".into(), Ipv4Addr::new(10, 0, 2, 100));
        let mut q = vec![0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        for l in ["API", "test", "local"] {
            q.push(l.len() as u8);
            q.extend_from_slice(l.as_bytes());
        }
        q.extend_from_slice(&[0, 0, 1, 0, 1]);
        let r = sw.dns_reply(&q).unwrap();
        assert_eq!(&r[0..2], &[0x12, 0x34]);
        assert_eq!(u16::from_be_bytes([r[6], r[7]]), 1);
        assert_eq!(&r[r.len() - 4..], &[10, 0, 2, 100]);
        q[13] = b'x';
        let r = sw.dns_reply(&q).unwrap();
        assert_eq!(r[3] & 0xf, 3);
    }

    #[test]
    fn pci_probe_sees_one_virtio_net_function() {
        let mut d = Inner::new();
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
}
