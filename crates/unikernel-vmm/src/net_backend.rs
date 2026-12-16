//! Pluggable virtual-network backends for [`VirtioNetEmulator`]
//! (`FLAG_RING0_NET` guests), egress policy, and the snapshot contract.
//!
//! The emulator moves Ethernet frames between the guest's virtqueues and a
//! [`NetBackend`]; everything behind the wire is the backend's:
//!
//! - [`UserSwitchBackend`] (the default): an unprivileged user-mode switch
//!   (ARP, DNS on `10.0.2.3`, TCP terminated and relayed over host
//!   `TcpStream`s, inbound listeners) that enforces an [`EgressPolicy`].
//! - [`PacketCaptureBackend`]: wraps another backend and records a bounded
//!   log of frames in both directions (tests, debugging).
//! - Embedders can implement [`NetBackend`] themselves (e.g. a TAP device, a
//!   per-tenant proxy, or an in-process service mesh).
//!
//! **Egress policy.** [`EgressPolicy::public_internet_only`] refuses every
//! destination in loopback, link-local (cloud metadata), private, CGNAT,
//! multicast and reserved space unless an `allow_*` rule names it. It is
//! checked against the *host-side* address a connection would really reach
//! (after forwards and the gateway's loopback mapping), and DNS answers are
//! filtered the same way (no rebinding to internal addresses): a denied
//! lookup is `NXDOMAIN`, a denied SYN is answered with a TCP `RST` (the guest
//! sees `ECONNREFUSED`; `fetch()` rejects with a `TypeError`). Names allowed
//! with [`EgressPolicy::allow_dns_name`] also allow connections to the
//! addresses answered for them.
//!
//! **Snapshots.** Host sockets cannot be captured in a VM snapshot:
//! [`NetBackend::quiesce_for_snapshot`] drops every relayed connection and
//! queued frame before the snapshot is taken, and
//! [`NetBackend::reset_connections`] closes them on a live guest (sending it
//! `RST`s). The guest kernel discards its own connections, keep-alive pool
//! and TLS session tickets when it observes a new `resume_generation`.
//!
//! [`VirtioNetEmulator`]: crate::virtio_net_emu::VirtioNetEmulator

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::virtio_net_emu::{GUEST_MAC, GATEWAY_MAC, GATEWAY_IP, DNS_IP, DEFAULT_GUEST_IP};

const SUBNET: [u8; 3] = [10, 0, 2];
const MAX_FRAME: usize = 1514;
/// Our advertised MSS (Ethernet MTU 1500 − IPv4 − TCP headers).
const OUR_MSS: u16 = 1460;
/// Receive window we advertise (no window scaling).
const OUR_WINDOW: usize = 65535;
/// Upper bound on frames waiting for guest RX buffers.
const MAX_PENDING_RX: usize = 4096;
const SYN_RETRY: Duration = Duration::from_millis(5);
const SYN_RETRY_LIMIT: u32 = 2000;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

// ---------------------------------------------------------------------------
// Egress policy
// ---------------------------------------------------------------------------

/// Ranges [`EgressPolicy::public_internet_only`] refuses by default.
pub const BLOCKED_RANGES: &[(Ipv4Addr, u8)] = &[
    (Ipv4Addr::new(0, 0, 0, 0), 8),
    (Ipv4Addr::new(10, 0, 0, 0), 8),
    (Ipv4Addr::new(100, 64, 0, 0), 10),
    (Ipv4Addr::new(127, 0, 0, 0), 8),
    (Ipv4Addr::new(169, 254, 0, 0), 16),
    (Ipv4Addr::new(172, 16, 0, 0), 12),
    (Ipv4Addr::new(192, 0, 0, 0), 24),
    (Ipv4Addr::new(192, 168, 0, 0), 16),
    (Ipv4Addr::new(198, 18, 0, 0), 15),
    (Ipv4Addr::new(224, 0, 0, 0), 4),
    (Ipv4Addr::new(240, 0, 0, 0), 4),
];

fn in_cidr(ip: Ipv4Addr, net: Ipv4Addr, prefix: u8) -> bool {
    let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - u32::from(prefix.min(32))) };
    u32::from(ip) & mask == u32::from(net) & mask
}

/// Which destinations guest traffic may reach.
#[derive(Clone, Debug)]
pub struct EgressPolicy {
    allow_all: bool,
    cidrs: Vec<(Ipv4Addr, u8)>,
    host_ports: Vec<(Ipv4Addr, u16)>,
    /// Lower-case names; a leading `*.` matches any subdomain.
    dns_names: Vec<String>,
}

impl Default for EgressPolicy {
    fn default() -> Self {
        Self::public_internet_only()
    }
}

impl EgressPolicy {
    /// Public unicast destinations only (see [`BLOCKED_RANGES`]).
    pub fn public_internet_only() -> Self {
        Self {
            allow_all: false,
            cidrs: Vec::new(),
            host_ports: Vec::new(),
            dns_names: Vec::new(),
        }
    }

    /// Everything, including the host's loopback (tests and trusted guests).
    pub fn allow_all_for_tests() -> Self {
        Self {
            allow_all: true,
            ..Self::public_internet_only()
        }
    }

    /// Allow `net/prefix` (guest-visible or host-side address).
    pub fn allow_cidr(mut self, net: Ipv4Addr, prefix: u8) -> Self {
        self.cidrs.push((net, prefix.min(32)));
        self
    }

    /// Allow one `ip:port` (guest-visible or host-side address).
    pub fn allow_host_port(mut self, ip: Ipv4Addr, port: u16) -> Self {
        self.host_ports.push((ip, port));
        self
    }

    /// Allow resolving `name` (`*.example.com` for subdomains) and
    /// connecting to the addresses answered for it.
    pub fn allow_dns_name(mut self, name: &str) -> Self {
        self.dns_names.push(name.trim_end_matches('.').to_ascii_lowercase());
        self
    }

    pub fn allows_everything(&self) -> bool {
        self.allow_all
    }

    /// `true` when `name` is explicitly allowed.
    pub fn allows_name(&self, name: &str) -> bool {
        self.allow_all
            || self.dns_names.iter().any(|n| match n.strip_prefix("*.") {
                Some(suffix) => {
                    name.len() > suffix.len() + 1
                        && name.ends_with(suffix)
                        && name.as_bytes()[name.len() - suffix.len() - 1] == b'.'
                }
                None => n == name,
            })
    }

    /// `true` when `ip` is outside [`BLOCKED_RANGES`] or covered by an
    /// `allow_cidr` rule.
    pub fn allows_ip(&self, ip: Ipv4Addr) -> bool {
        self.allow_all
            || self.cidrs.iter().any(|&(n, p)| in_cidr(ip, n, p))
            || !BLOCKED_RANGES.iter().any(|&(n, p)| in_cidr(ip, n, p))
    }

    /// `true` when `ip:port` is allowed by address or by an `allow_host_port`.
    pub fn allows_endpoint(&self, ip: Ipv4Addr, port: u16) -> bool {
        self.allows_ip(ip) || self.host_ports.contains(&(ip, port))
    }
}

// ---------------------------------------------------------------------------
// Backend trait
// ---------------------------------------------------------------------------

/// Backend counters (merged into `EmulatorStats`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackendStats {
    pub dns_queries: u64,
    /// Lookups answered `NXDOMAIN` by the egress policy.
    pub dns_denied: u64,
    pub tcp_outbound: u64,
    pub tcp_inbound: u64,
    pub tcp_resets: u64,
    /// SYNs refused (`RST`) by the egress policy.
    pub tcp_denied: u64,
    /// Relayed connections currently holding a host socket.
    pub host_sockets: u64,
    /// Host sockets closed by `reset_connections` / `quiesce_for_snapshot`.
    pub sockets_reset: u64,
}

/// The far side of the virtual wire. Frames are Ethernet II without the
/// virtio header. Called with the emulator's lock held, from the vCPU
/// thread (or a test thread configuring it).
pub trait NetBackend: Send {
    /// A frame transmitted by the guest.
    fn poll_tx_frame(&mut self, frame: &[u8]);
    /// The next frame for the guest, if any.
    fn poll_rx_frame(&mut self) -> Option<Vec<u8>>;
    /// Service host-side I/O; with nothing ready and `timeout` non-zero,
    /// block for at most `timeout`. Returns `true` on progress (including
    /// frames becoming available).
    fn poll_idle(&mut self, timeout: Duration) -> bool;
    /// Drop every relayed connection and queued frame before a snapshot
    /// (host sockets cannot be captured); returns the sockets closed.
    fn quiesce_for_snapshot(&mut self) -> usize {
        while self.poll_rx_frame().is_some() {}
        self.reset_connections()
    }
    /// Close every relayed connection now (the guest gets `RST`s);
    /// returns the host sockets closed.
    fn reset_connections(&mut self) -> usize;
    fn stats(&self) -> BackendStats {
        BackendStats::default()
    }
    /// The built-in switch behind this backend, for configuration
    /// (`add_host`, `forward`, `listen_inbound`).
    fn user_switch(&mut self) -> Option<&mut UserSwitchBackend> {
        None
    }
}

// ---------------------------------------------------------------------------
// Packet capture
// ---------------------------------------------------------------------------

/// Direction of a captured frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Guest -> network.
    Tx,
    /// Network -> guest.
    Rx,
}

/// Bounded frame log shared with the test / embedder.
pub type CaptureLog = Arc<Mutex<VecDeque<(Direction, Vec<u8>)>>>;

/// Records frames in both directions (the oldest are dropped beyond `cap`).
pub struct PacketCaptureBackend<B: NetBackend> {
    inner: B,
    log: CaptureLog,
    cap: usize,
    /// Frames dropped from the log.
    pub dropped: u64,
}

impl<B: NetBackend> PacketCaptureBackend<B> {
    pub fn new(inner: B, cap: usize) -> (Self, CaptureLog) {
        let log: CaptureLog = Arc::new(Mutex::new(VecDeque::new()));
        (
            Self {
                inner,
                log: log.clone(),
                cap: cap.max(1),
                dropped: 0,
            },
            log,
        )
    }

    fn record(&mut self, dir: Direction, frame: &[u8]) {
        let mut log = self.log.lock().unwrap_or_else(|e| e.into_inner());
        if log.len() >= self.cap {
            log.pop_front();
            self.dropped += 1;
        }
        log.push_back((dir, frame.to_vec()));
    }
}

impl<B: NetBackend> NetBackend for PacketCaptureBackend<B> {
    fn poll_tx_frame(&mut self, frame: &[u8]) {
        self.record(Direction::Tx, frame);
        self.inner.poll_tx_frame(frame);
    }

    fn poll_rx_frame(&mut self) -> Option<Vec<u8>> {
        let f = self.inner.poll_rx_frame()?;
        self.record(Direction::Rx, &f);
        Some(f)
    }

    fn poll_idle(&mut self, timeout: Duration) -> bool {
        self.inner.poll_idle(timeout)
    }

    fn quiesce_for_snapshot(&mut self) -> usize {
        self.inner.quiesce_for_snapshot()
    }

    fn reset_connections(&mut self) -> usize {
        self.inner.reset_connections()
    }

    fn stats(&self) -> BackendStats {
        self.inner.stats()
    }

    fn user_switch(&mut self) -> Option<&mut UserSwitchBackend> {
        self.inner.user_switch()
    }
}

// ---------------------------------------------------------------------------
// User-mode switch
// ---------------------------------------------------------------------------

#[derive(Default)]
struct SwitchCounters {
    dns_queries: AtomicU64,
    dns_denied: AtomicU64,
    tcp_outbound: AtomicU64,
    tcp_inbound: AtomicU64,
    tcp_resets: AtomicU64,
    tcp_denied: AtomicU64,
    sockets_reset: AtomicU64,
}

fn bump(c: &AtomicU64, n: u64) {
    c.fetch_add(n, Ordering::Relaxed);
}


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

/// The default backend: ARP, DNS (`10.0.2.3`), and TCP terminated in
/// user mode and relayed over host sockets, under an [`EgressPolicy`].
///
/// - Guest connections to [`forward`](Self::forward) targets, to the
///   gateway `10.0.2.2` (mapped to the host's `127.0.0.1`), or to addresses
///   outside `10.0.2.0/24` (connected directly) are relayed over a host
///   `TcpStream`; anything else is reset.
/// - [`listen_inbound`](Self::listen_inbound) binds a loopback listener
///   whose connections are opened *into* the guest.
/// - DNS answers come from [`add_host`](Self::add_host), then (with
///   [`resolve_upstream`](Self::resolve_upstream)) the host resolver.
///
/// The link is lossless and in-order, so the TCP endpoint never
/// retransmits: it honours the guest's advertised window and MSS,
/// advertises its own window from the bytes it still has to hand to the
/// host socket, and does not negotiate window scaling or SACK.
pub struct UserSwitchBackend {
    policy: EgressPolicy,
    counters: SwitchCounters,
    upstream_dns: bool,
    /// Addresses answered for explicitly allowed names (connectable).
    dns_allowed: HashSet<Ipv4Addr>,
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

impl UserSwitchBackend {
    /// A switch enforcing `policy`.
    pub fn new(policy: EgressPolicy) -> Self {
        let seed = Instant::now().elapsed().subsec_nanos() ^ std::process::id();
        Self {
            policy,
            counters: SwitchCounters::default(),
            upstream_dns: false,
            dns_allowed: HashSet::new(),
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

    /// Answer DNS `A` queries for `name` with `ip` (subject to the policy).
    pub fn add_host(&mut self, name: &str, ip: Ipv4Addr) {
        self.hosts.insert(name.trim_end_matches('.').to_ascii_lowercase(), ip);
    }

    /// Relay guest TCP connections to `ip:port` to the host address `target`.
    pub fn forward(&mut self, ip: Ipv4Addr, port: u16, target: SocketAddr) {
        self.forwards.insert((ip, port), target);
    }

    /// Bind a loopback listener whose connections are relayed to the
    /// guest's TCP `guest_port`; returns the host address to connect to.
    pub fn listen_inbound(&mut self, guest_port: u16) -> io::Result<SocketAddr> {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        l.set_nonblocking(true)?;
        let addr = l.local_addr()?;
        self.listeners.push((l, guest_port));
        Ok(addr)
    }

    /// Resolve names unknown to [`add_host`](Self::add_host) with the host
    /// resolver (blocking; IPv4 answers only).
    pub fn resolve_upstream(&mut self, on: bool) {
        self.upstream_dns = on;
    }

    pub fn policy(&self) -> &EgressPolicy {
        &self.policy
    }

    pub fn set_policy(&mut self, policy: EgressPolicy) {
        self.policy = policy;
        self.dns_allowed.clear();
    }

    /// The host-side address a guest connection to `dst:port` reaches.
    fn target_of(&self, dst: Ipv4Addr, port: u16) -> Option<SocketAddr> {
        if let Some(&t) = self.forwards.get(&(dst, port)) {
            return Some(t);
        }
        if dst == GATEWAY_IP {
            return Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port));
        }
        // Other virtual-subnet addresses do not exist; the rest is direct.
        (dst.octets()[..3] != SUBNET).then(|| SocketAddr::new(IpAddr::V4(dst), port))
    }

    /// Egress decision for a guest connection to `dst:port` reaching
    /// `target`.
    fn egress_allowed(&self, dst: Ipv4Addr, port: u16, target: SocketAddr) -> bool {
        if self.policy.allows_everything() || self.dns_allowed.contains(&dst) {
            return true;
        }
        let IpAddr::V4(t) = target.ip() else {
            return false;
        };
        // Both the guest-visible and the real address must be acceptable,
        // unless a rule names either one explicitly.
        let explicit = self.policy.host_ports.contains(&(dst, port))
            || self.policy.host_ports.contains(&(t, target.port()))
            || self.policy.cidrs.iter().any(|&(n, p)| in_cidr(t, n, p));
        explicit || (self.policy.allows_ip(t) && (dst.octets()[..3] == SUBNET || self.policy.allows_ip(dst)))
    }

    fn handle_frame(&mut self, f: &[u8]) {
        if f.len() < 14 {
            return;
        }
        match u16::from_be_bytes([f[12], f[13]]) {
            0x0806 => self.handle_arp(&f[14..]),
            0x0800 => self.handle_ipv4(&f[14..]),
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

    fn handle_ipv4(&mut self, p: &[u8]) {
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
            17 => self.handle_udp(dst, payload),
            6 => self.handle_tcp(dst, payload),
            _ => {}
        }
    }

    fn handle_udp(&mut self, dst: Ipv4Addr, u: &[u8]) {
        if u.len() < 8 {
            return;
        }
        let sport = u16::from_be_bytes([u[0], u[1]]);
        let dport = u16::from_be_bytes([u[2], u[3]]);
        if dst != DNS_IP || dport != 53 {
            return;
        }
        bump(&self.counters.dns_queries, 1);
        if let Some(reply) = self.dns_reply(&u[8..]) {
            self.send_udp(DNS_IP, 53, sport, &reply);
        }
    }

    /// Policy-filtered address for `name` (`Err(())` = denied).
    fn lookup(&mut self, name: &str) -> Option<Result<Ipv4Addr, ()>> {
        let ip = match self.hosts.get(name) {
            Some(&ip) => ip,
            None if self.upstream_dns => (name, 0u16)
                .to_socket_addrs()
                .ok()?
                .find_map(|a| match a.ip() {
                    IpAddr::V4(v4) => Some(v4),
                    IpAddr::V6(_) => None,
                })?,
            None => return None,
        };
        if self.policy.allows_name(name) {
            self.dns_allowed.insert(ip);
            return Some(Ok(ip));
        }
        // No rebinding into internal space.
        let target = self.target_of(ip, 0).map(|t| t.ip());
        let ok = match target {
            Some(IpAddr::V4(t)) => {
                self.policy.allows_ip(t) || self.policy.cidrs.iter().any(|&(n, p)| in_cidr(ip, n, p))
            }
            _ => self.policy.allows_ip(ip),
        } && (ip.octets()[..3] == SUBNET || self.policy.allows_ip(ip));
        Some(if ok { Ok(ip) } else { Err(()) })
    }

    fn dns_reply(&mut self, q: &[u8]) -> Option<Vec<u8>> {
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
        let known = match self.lookup(&name) {
            Some(Ok(ip)) => Some(ip),
            Some(Err(())) => {
                bump(&self.counters.dns_denied, 1);
                None
            }
            None => None,
        };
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

    fn handle_tcp(&mut self, dst: Ipv4Addr, t: &[u8]) {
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
                self.open_outbound(dst, dport, sport, seq, wnd, mss);
            } else if !rst {
                bump(&self.counters.tcp_resets, 1);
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
        self.flush_to_host(ci);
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
    ) {
        let target = self.target_of(dst, dport);
        if let Some(t) = target
            && !self.egress_allowed(dst, dport, t)
        {
            bump(&self.counters.tcp_denied, 1);
            bump(&self.counters.tcp_resets, 1);
            self.send_tcp_raw(dst, dport, sport, 0, seq.wrapping_add(1), 0x14, 0, &[], &[]);
            return;
        }
        let sock = target.and_then(|t| TcpStream::connect_timeout(&t, CONNECT_TIMEOUT).ok());
        let Some(sock) = sock else {
            bump(&self.counters.tcp_resets, 1);
            self.send_tcp_raw(dst, dport, sport, 0, seq.wrapping_add(1), 0x14, 0, &[], &[]);
            return;
        };
        let _ = sock.set_nonblocking(true);
        let _ = sock.set_nodelay(true);
        bump(&self.counters.tcp_outbound, 1);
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
    fn pump(&mut self) -> bool {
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
            bump(&self.counters.tcp_inbound, 1);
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
            progressed |= self.flush_to_host(i);
            if self.conns[i].state != TcpState::Established {
                continue;
            }
            progressed |= self.pull_from_host(i);
        }
        self.reap();
        progressed || self.rx.len() != before
    }

    /// Write buffered guest bytes to the host socket; half-close after the
    /// guest's FIN.
    fn flush_to_host(&mut self, i: usize) -> bool {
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
                    bump(&self.counters.tcp_resets, 1);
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
    fn pull_from_host(&mut self, i: usize) -> bool {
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
                    bump(&self.counters.tcp_resets, 1);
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

    /// Close every relayed connection; with `notify`, the guest gets a
    /// `RST` for each.
    fn drop_conns(&mut self, notify: bool) -> usize {
        let conns = std::mem::take(&mut self.conns);
        let n = conns.len();
        for k in conns {
            let _ = k.sock.shutdown(Shutdown::Both);
            if notify && !k.dead {
                bump(&self.counters.tcp_resets, 1);
                self.send_tcp_raw(
                    k.remote_ip,
                    k.remote_port,
                    k.guest_port,
                    k.snd_nxt,
                    k.rcv_nxt,
                    0x14,
                    0,
                    &[],
                    &[],
                );
            }
        }
        bump(&self.counters.sockets_reset, n as u64);
        n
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


impl Default for UserSwitchBackend {
    fn default() -> Self {
        Self::new(EgressPolicy::default())
    }
}

impl NetBackend for UserSwitchBackend {
    fn poll_tx_frame(&mut self, frame: &[u8]) {
        if frame.len() <= MAX_FRAME {
            self.handle_frame(frame);
        }
    }

    fn poll_rx_frame(&mut self) -> Option<Vec<u8>> {
        self.rx.pop_front()
    }

    fn poll_idle(&mut self, timeout: Duration) -> bool {
        if !self.rx.is_empty() {
            self.pump();
            return true;
        }
        if self.pump() {
            return true;
        }
        if timeout.is_zero() {
            return false;
        }
        self.wait(timeout.as_millis().clamp(1, i32::MAX as u128) as i32);
        self.pump()
    }

    fn quiesce_for_snapshot(&mut self) -> usize {
        self.rx.clear();
        self.dns_allowed.clear();
        self.drop_conns(false)
    }

    fn reset_connections(&mut self) -> usize {
        self.drop_conns(true)
    }

    fn stats(&self) -> BackendStats {
        let c = &self.counters;
        let l = |a: &AtomicU64| a.load(Ordering::Relaxed);
        BackendStats {
            dns_queries: l(&c.dns_queries),
            dns_denied: l(&c.dns_denied),
            tcp_outbound: l(&c.tcp_outbound),
            tcp_inbound: l(&c.tcp_inbound),
            tcp_resets: l(&c.tcp_resets),
            tcp_denied: l(&c.tcp_denied),
            host_sockets: self.conns.len() as u64,
            sockets_reset: l(&c.sockets_reset),
        }
    }

    fn user_switch(&mut self) -> Option<&mut UserSwitchBackend> {
        Some(self)
    }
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

    fn query(name: &str) -> Vec<u8> {
        let mut q = vec![0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        for l in name.split('.') {
            q.push(l.len() as u8);
            q.extend_from_slice(l.as_bytes());
        }
        q.extend_from_slice(&[0, 0, 1, 0, 1]);
        q
    }

    #[test]
    fn dns_answers_known_names_and_nxdomain() {
        let mut sw = UserSwitchBackend::new(EgressPolicy::allow_all_for_tests());
        sw.add_host("api.test.local", Ipv4Addr::new(10, 0, 2, 100));
        let r = sw.dns_reply(&query("API.test.local")).unwrap();
        assert_eq!(&r[0..2], &[0x12, 0x34]);
        assert_eq!(u16::from_be_bytes([r[6], r[7]]), 1);
        assert_eq!(&r[r.len() - 4..], &[10, 0, 2, 100]);
        let r = sw.dns_reply(&query("xpi.test.local")).unwrap();
        assert_eq!(r[3] & 0xf, 3);
    }

    #[test]
    fn public_internet_only_blocks_internal_ranges() {
        let p = EgressPolicy::public_internet_only();
        for ip in [
            [127, 0, 0, 1],
            [169, 254, 169, 254],
            [10, 1, 2, 3],
            [172, 16, 0, 1],
            [172, 31, 255, 255],
            [192, 168, 1, 1],
            [100, 64, 0, 1],
            [0, 0, 0, 0],
            [224, 0, 0, 1],
        ] {
            assert!(!p.allows_ip(Ipv4Addr::from(ip)), "{ip:?}");
        }
        for ip in [[1, 1, 1, 1], [8, 8, 8, 8], [172, 32, 0, 1], [93, 184, 216, 34]] {
            assert!(p.allows_ip(Ipv4Addr::from(ip)), "{ip:?}");
        }
        let p = p
            .allow_cidr(Ipv4Addr::new(10, 9, 0, 0), 16)
            .allow_host_port(Ipv4Addr::LOCALHOST, 5432)
            .allow_dns_name("*.svc.internal");
        assert!(p.allows_ip(Ipv4Addr::new(10, 9, 3, 4)));
        assert!(!p.allows_ip(Ipv4Addr::new(10, 8, 3, 4)));
        assert!(p.allows_endpoint(Ipv4Addr::LOCALHOST, 5432));
        assert!(!p.allows_endpoint(Ipv4Addr::LOCALHOST, 5433));
        assert!(p.allows_name("db.svc.internal"));
        assert!(!p.allows_name("svc.internal") && !p.allows_name("xsvc.internal"));
        assert!(EgressPolicy::allow_all_for_tests().allows_ip(Ipv4Addr::LOCALHOST));
    }

    #[test]
    fn denied_lookups_are_nxdomain_and_allowed_names_connect() {
        let policy = EgressPolicy::public_internet_only().allow_dns_name("db.internal");
        let mut sw = UserSwitchBackend::new(policy);
        sw.add_host("metadata.google.internal", Ipv4Addr::new(169, 254, 169, 254));
        sw.add_host("db.internal", Ipv4Addr::new(10, 0, 2, 50));
        sw.add_host("public.example", Ipv4Addr::new(93, 184, 216, 34));
        let lo = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 15432);
        sw.forward(Ipv4Addr::new(10, 0, 2, 50), 5432, lo);
        let r = sw.dns_reply(&query("metadata.google.internal")).unwrap();
        assert_eq!(r[3] & 0xf, 3);
        assert_eq!(sw.stats().dns_denied, 1);
        let r = sw.dns_reply(&query("public.example")).unwrap();
        assert_eq!(r[3] & 0xf, 0);
        // Not resolved yet: the forward to loopback is refused...
        let db = Ipv4Addr::new(10, 0, 2, 50);
        assert!(!sw.egress_allowed(db, 5432, lo));
        // ...until the allowed name answers with it.
        let r = sw.dns_reply(&query("db.internal")).unwrap();
        assert_eq!(&r[r.len() - 4..], &[10, 0, 2, 50]);
        assert!(sw.egress_allowed(db, 5432, lo));
        // The gateway (host loopback) and metadata stay refused.
        let gw = sw.target_of(GATEWAY_IP, 8080).unwrap();
        assert!(!sw.egress_allowed(GATEWAY_IP, 8080, gw));
        let md = Ipv4Addr::new(169, 254, 169, 254);
        assert!(!sw.egress_allowed(md, 80, sw.target_of(md, 80).unwrap()));
        let public = Ipv4Addr::new(93, 184, 216, 34);
        assert!(sw.egress_allowed(public, 443, sw.target_of(public, 443).unwrap()));
    }
}
