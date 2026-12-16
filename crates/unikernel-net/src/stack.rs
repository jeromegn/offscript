//! `smoltcp` IPv4 stack over a polled [`NetDevice`]: static or DHCPv4
//! addressing, DNS (A records) with an IPv4-literal / `localhost` fast path
//! and a small bounded cache, and a bounded pool of TCP sockets whose 64 KiB
//! buffers are allocated on first use and reused across connections.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use smoltcp::iface::{Config, Interface, PollResult, SocketHandle, SocketSet};
use smoltcp::phy::TxToken;
use smoltcp::socket::{dhcpv4, dns, tcp};
use smoltcp::time::Instant;
use smoltcp::wire::{
    DnsQueryType, EthernetAddress, HardwareAddress, IpAddress, IpCidr, IpEndpoint, Ipv4Address,
    Ipv4Cidr,
};

use crate::virtio_net::VirtioNet;

/// A polled Ethernet device the stack drives.
pub trait NetDevice: smoltcp::phy::Device {
    /// Push buffered transmit descriptors to the hardware (batched doorbell).
    fn flush(&mut self) {}
    /// Nothing to do until `timeout_us` (or a received frame): give the
    /// platform a chance to deliver frames. Must return promptly.
    fn idle(&mut self, timeout_us: u64);
    /// `true` when a received frame is already queued.
    fn rx_pending(&self) -> bool {
        false
    }
}

impl NetDevice for VirtioNet {
    fn flush(&mut self) {
        VirtioNet::flush(self);
    }

    fn idle(&mut self, _timeout_us: u64) {
        self.wait();
    }

    fn rx_pending(&self) -> bool {
        VirtioNet::rx_pending(self)
    }
}

/// QEMU user-networking defaults (`-netdev user`).
pub const DEFAULT_IPV4: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
pub const DEFAULT_GATEWAY: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);
pub const DEFAULT_DNS: Ipv4Address = Ipv4Address::new(10, 0, 2, 3);
pub const DEFAULT_PREFIX: u8 = 24;
pub const DEFAULT_LISTEN_PORT: u16 = 8080;

/// Per-socket buffer sizes (allocated on first use of a pooled socket).
pub const TCP_RX_BUF: usize = 64 << 10;
pub const TCP_TX_BUF: usize = 64 << 10;
/// Upper bound on simultaneously allocated TCP sockets (client + server).
pub const MAX_TCP_SOCKETS: usize = 16;
/// Closed sockets kept (with their buffers) for reuse.
pub const MAX_IDLE_TCP_SOCKETS: usize = 4;
const DNS_CACHE_ENTRIES: usize = 16;
const DNS_CACHE_TTL_US: u64 = 60_000_000;
/// Bound / lifetime of [`NetStack::prime_neighbor`] bookkeeping (smoltcp's
/// neighbor entries live 60 s).
const ARP_PRIME_ENTRIES: usize = 16;
const ARP_PRIME_TTL_US: u64 = 50_000_000;

/// Interface configuration, normally decoded from the `ControlPage`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetConfig {
    /// `None` = wait for DHCPv4.
    pub address: Option<Ipv4Cidr>,
    pub gateway: Option<Ipv4Address>,
    pub dns: Option<Ipv4Address>,
    pub dhcp: bool,
    pub listen_port: u16,
}

impl NetConfig {
    /// Decode the `ControlPage::net_*` fields (network-byte-order `u32`s).
    /// All-zero (and DHCP off) selects the QEMU user-net defaults
    /// (`10.0.2.15/24`, gateway `10.0.2.2`, DNS `10.0.2.3`).
    pub fn from_control(
        ipv4_be: u32,
        gateway_be: u32,
        dns_be: u32,
        prefix_len: u8,
        use_dhcp: u8,
        listen_port: u16,
    ) -> Self {
        let ip = |v: u32| (v != 0).then(|| Ipv4Address::from(v));
        let listen_port = if listen_port == 0 {
            DEFAULT_LISTEN_PORT
        } else {
            listen_port
        };
        if ipv4_be == 0 && use_dhcp != 0 {
            return Self {
                address: None,
                gateway: ip(gateway_be),
                dns: ip(dns_be),
                dhcp: true,
                listen_port,
            };
        }
        if ipv4_be == 0 {
            return Self {
                address: Some(Ipv4Cidr::new(DEFAULT_IPV4, DEFAULT_PREFIX)),
                gateway: Some(ip(gateway_be).unwrap_or(DEFAULT_GATEWAY)),
                dns: Some(ip(dns_be).unwrap_or(DEFAULT_DNS)),
                dhcp: false,
                listen_port,
            };
        }
        let prefix = if prefix_len == 0 || prefix_len > 32 {
            DEFAULT_PREFIX
        } else {
            prefix_len
        };
        Self {
            address: Some(Ipv4Cidr::new(Ipv4Address::from(ipv4_be), prefix)),
            gateway: ip(gateway_be),
            dns: ip(dns_be),
            dhcp: false,
            listen_port,
        }
    }
}

#[derive(Debug)]
pub enum NetError {
    /// No address yet (DHCP pending) when the deadline expired.
    NotConfigured,
    InvalidUrl,
    UnsupportedScheme,
    Dns,
    ConnectionRefused,
    ConnectionReset,
    Timeout,
    SocketLimit,
    Tls(rustls::Error),
    Http(&'static str),
    TooLarge,
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured => f.write_str("network not configured"),
            Self::InvalidUrl => f.write_str("invalid URL"),
            Self::UnsupportedScheme => f.write_str("unsupported URL scheme"),
            Self::Dns => f.write_str("DNS resolution failed"),
            Self::ConnectionRefused => f.write_str("connection refused"),
            Self::ConnectionReset => f.write_str("connection reset"),
            Self::Timeout => f.write_str("timed out"),
            Self::SocketLimit => f.write_str("too many open sockets"),
            Self::Tls(e) => write!(f, "TLS: {e}"),
            Self::Http(m) => write!(f, "HTTP: {m}"),
            Self::TooLarge => f.write_str("message too large"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StackStats {
    pub polls: u64,
    pub idles: u64,
    pub dns_queries: u64,
    pub dns_fast_path: u64,
    pub dns_cache_hits: u64,
    pub tcp_connects: u64,
    pub tcp_sockets_allocated: u64,
    pub arp_primes: u64,
}

struct DnsCacheEntry {
    name: String,
    addr: Ipv4Address,
    expires_us: u64,
}

pub struct NetStack<D: NetDevice> {
    pub device: D,
    pub iface: Interface,
    pub sockets: SocketSet<'static>,
    dhcp: Option<SocketHandle>,
    dns: SocketHandle,
    address: Option<Ipv4Cidr>,
    gateway: Option<Ipv4Address>,
    dns_server: Option<Ipv4Address>,
    clock_us: fn() -> u64,
    idle_tcp: Vec<SocketHandle>,
    tcp_allocated: usize,
    next_port: u16,
    dns_cache: Vec<DnsCacheEntry>,
    mac: [u8; 6],
    /// Next hops we sent our own ARP request for, with re-arm deadlines.
    arp_primed: Vec<(Ipv4Address, u64)>,
    pub config: NetConfig,
    pub stats: StackStats,
}

impl<D: NetDevice> NetStack<D> {
    /// `clock_us` is a monotonic microsecond clock; `seed` seeds smoltcp's
    /// ISNs / DNS ids / ephemeral ports.
    pub fn new(
        mut device: D,
        mac: [u8; 6],
        config: NetConfig,
        clock_us: fn() -> u64,
        seed: u64,
    ) -> Self {
        let mut cfg = Config::new(HardwareAddress::Ethernet(EthernetAddress(mac)));
        cfg.random_seed = seed;
        let now = Instant::from_micros(clock_us() as i64);
        let iface = Interface::new(cfg, &mut device, now);
        let mut sockets = SocketSet::new(Vec::new());
        let dhcp = config.dhcp.then(|| sockets.add(dhcpv4::Socket::new()));
        let servers: Vec<IpAddress> = config.dns.map(IpAddress::Ipv4).into_iter().collect();
        let dns = sockets.add(dns::Socket::new(&servers, vec![None, None]));
        let mut stack = Self {
            device,
            iface,
            sockets,
            dhcp,
            dns,
            address: None,
            gateway: None,
            dns_server: config.dns,
            clock_us,
            idle_tcp: Vec::new(),
            tcp_allocated: 0,
            next_port: 49152 + (seed % 8192) as u16,
            dns_cache: Vec::new(),
            mac,
            arp_primed: Vec::new(),
            config,
            stats: StackStats::default(),
        };
        if let Some(cidr) = config.address {
            stack.set_address(cidr, config.gateway);
        }
        stack
    }

    /// Replace smoltcp's generator (TCP initial sequence numbers, DNS query
    /// ids) and the ephemeral-port start, as after a snapshot restore: every
    /// VM restored from one snapshot would otherwise continue the same
    /// sequence. smoltcp keeps its generator inside the [`Interface`], so this
    /// rebuilds it and re-applies the address and default route; sockets
    /// (and a DHCP lease) are untouched, neighbors are learned again.
    pub fn reseed(&mut self, seed: u64) {
        let mut cfg = Config::new(HardwareAddress::Ethernet(EthernetAddress(self.mac)));
        cfg.random_seed = seed;
        let now = Instant::from_micros((self.clock_us)() as i64);
        self.iface = Interface::new(cfg, &mut self.device, now);
        self.next_port = 49152 + (seed % 8192) as u16;
        self.arp_primed.clear();
        if let Some(cidr) = self.address {
            self.set_address(cidr, self.gateway);
        }
    }

    fn set_address(&mut self, cidr: Ipv4Cidr, gateway: Option<Ipv4Address>) {
        self.iface.update_ip_addrs(|addrs| {
            addrs.clear();
            let _ = addrs.push(IpCidr::Ipv4(cidr));
        });
        self.iface.routes_mut().remove_default_ipv4_route();
        if let Some(gw) = gateway {
            let _ = self.iface.routes_mut().add_default_ipv4_route(gw);
        }
        self.address = Some(cidr);
        self.gateway = gateway;
    }

    #[inline]
    pub fn now_us(&self) -> u64 {
        (self.clock_us)()
    }

    #[inline]
    pub fn now(&self) -> Instant {
        Instant::from_micros(self.now_us() as i64)
    }

    pub fn address(&self) -> Option<Ipv4Cidr> {
        self.address
    }

    pub fn gateway(&self) -> Option<Ipv4Address> {
        self.gateway
    }

    pub fn is_configured(&self) -> bool {
        self.address.is_some()
    }

    /// Process received frames, timers and pending transmissions once.
    pub fn poll(&mut self) -> bool {
        self.stats.polls += 1;
        let now = self.now();
        let changed = self.iface.poll(now, &mut self.device, &mut self.sockets)
            == PollResult::SocketStateChanged;
        if let Some(h) = self.dhcp {
            self.poll_dhcp(h);
        }
        self.device.flush();
        changed
    }

    fn poll_dhcp(&mut self, h: SocketHandle) {
        let event = match self.sockets.get_mut::<dhcpv4::Socket>(h).poll() {
            None => return,
            Some(dhcpv4::Event::Configured(cfg)) => {
                Some((cfg.address, cfg.router, cfg.dns_servers.first().copied()))
            }
            Some(dhcpv4::Event::Deconfigured) => None,
        };
        match event {
            Some((cidr, router, dns_server)) => {
                self.set_address(cidr, router.or(self.config.gateway));
                if let Some(d) = dns_server.or(self.config.dns) {
                    self.dns_server = Some(d);
                    self.sockets
                        .get_mut::<dns::Socket>(self.dns)
                        .update_servers(&[IpAddress::Ipv4(d)]);
                }
            }
            None => {
                self.iface.update_ip_addrs(|a| a.clear());
                self.iface.routes_mut().remove_default_ipv4_route();
                self.address = None;
            }
        }
    }

    /// Poll until `f` yields a value or `deadline_us` passes, idling the
    /// device whenever no frame is queued.
    pub fn block_until<T>(
        &mut self,
        deadline_us: u64,
        mut f: impl FnMut(&mut Self) -> Option<T>,
    ) -> Option<T> {
        loop {
            self.poll();
            if let Some(v) = f(self) {
                return Some(v);
            }
            let now_us = self.now_us();
            if now_us >= deadline_us {
                return None;
            }
            if !self.device.rx_pending() {
                let delay = self
                    .iface
                    .poll_delay(Instant::from_micros(now_us as i64), &self.sockets)
                    .map_or(u64::MAX, |d| d.total_micros());
                self.stats.idles += 1;
                self.device.idle(delay.min(deadline_us - now_us));
            }
        }
    }

    /// Idle the device until the next smoltcp timer (at most `max_us`)
    /// unless a received frame is already queued.
    pub fn idle(&mut self, max_us: u64) {
        if self.device.rx_pending() {
            return;
        }
        let now = self.now();
        let delay = self
            .iface
            .poll_delay(now, &self.sockets)
            .map_or(u64::MAX, |d| d.total_micros());
        self.stats.idles += 1;
        self.device.idle(delay.min(max_us));
    }

    /// Send our own ARP request for the next hop towards `dst` unless one
    /// went out recently.
    ///
    /// smoltcp's neighbor cache rate-limits discovery *globally* (one ARP
    /// request per second for all addresses), so the first exchange with a
    /// second on-link host (e.g. DNS server, then gateway) would otherwise
    /// stall ~1 s. smoltcp fills its cache from any ARP reply addressed to
    /// us, so pre-resolving here makes the socket's first packet go out
    /// immediately.
    fn prime_neighbor(&mut self, dst: Ipv4Address) {
        let Some(cidr) = self.address else { return };
        let hop = if cidr.contains_addr(&dst) {
            dst
        } else {
            match self.gateway {
                Some(gw) => gw,
                None => return,
            }
        };
        let now = self.now_us();
        self.arp_primed.retain(|&(_, until)| until > now);
        if self.arp_primed.iter().any(|&(ip, _)| ip == hop)
            || self.arp_primed.len() >= ARP_PRIME_ENTRIES
        {
            return;
        }
        let (mac, src) = (self.mac, cidr.address());
        let Some(tx) = self.device.transmit(Instant::from_micros(now as i64)) else {
            return;
        };
        tx.consume(42, |f| {
            f[0..6].fill(0xff);
            f[6..12].copy_from_slice(&mac);
            f[12..14].copy_from_slice(&[0x08, 0x06]);
            f[14..22].copy_from_slice(&[0, 1, 8, 0, 6, 4, 0, 1]);
            f[22..28].copy_from_slice(&mac);
            f[28..32].copy_from_slice(&src.octets());
            f[32..38].fill(0);
            f[38..42].copy_from_slice(&hop.octets());
        });
        self.device.flush();
        self.stats.arp_primes += 1;
        self.arp_primed
            .push((hop, now.saturating_add(ARP_PRIME_TTL_US)));
    }

    /// Resolve `host` to an IPv4 address: dotted-quad literals and
    /// `localhost` (the gateway, i.e. the hypervisor host) skip DNS; other
    /// names query the configured server (A record) through a bounded cache.
    pub fn resolve(&mut self, host: &str, deadline_us: u64) -> Result<Ipv4Address, NetError> {
        if let Ok(ip) = host.parse::<Ipv4Address>() {
            self.stats.dns_fast_path += 1;
            return Ok(ip);
        }
        if host.eq_ignore_ascii_case("localhost") || host.ends_with(".localhost") {
            self.stats.dns_fast_path += 1;
            return self
                .gateway
                .or(self.config.gateway)
                .ok_or(NetError::NotConfigured);
        }
        let now = self.now_us();
        self.dns_cache.retain(|e| e.expires_us > now);
        if let Some(e) = self
            .dns_cache
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(host))
        {
            self.stats.dns_cache_hits += 1;
            return Ok(e.addr);
        }
        if !self.is_configured() || self.dns_server.is_none() {
            self.block_until(deadline_us, |s| {
                (s.is_configured() && s.dns_server.is_some()).then_some(())
            })
            .ok_or(NetError::NotConfigured)?;
        }
        self.stats.dns_queries += 1;
        if let Some(server) = self.dns_server {
            self.prime_neighbor(server);
        }
        let dns = self.dns;
        let query = {
            let cx = self.iface.context();
            self.sockets
                .get_mut::<dns::Socket>(dns)
                .start_query(cx, host, DnsQueryType::A)
                .map_err(|_| NetError::Dns)?
        };
        let result = self.block_until(deadline_us, |s| {
            match s
                .sockets
                .get_mut::<dns::Socket>(dns)
                .get_query_result(query)
            {
                Ok(addrs) => Some(
                    addrs
                        .iter()
                        .find_map(|a| match a {
                            IpAddress::Ipv4(v4) => Some(*v4),
                            #[allow(unreachable_patterns)]
                            _ => None,
                        })
                        .ok_or(NetError::Dns),
                ),
                Err(dns::GetQueryResultError::Pending) => None,
                Err(dns::GetQueryResultError::Failed) => Some(Err(NetError::Dns)),
            }
        });
        let addr = match result {
            Some(r) => r?,
            None => {
                self.sockets.get_mut::<dns::Socket>(dns).cancel_query(query);
                return Err(NetError::Timeout);
            }
        };
        if self.dns_cache.len() >= DNS_CACHE_ENTRIES {
            self.dns_cache.remove(0);
        }
        self.dns_cache.push(DnsCacheEntry {
            name: String::from(host),
            addr,
            expires_us: self.now_us().saturating_add(DNS_CACHE_TTL_US),
        });
        Ok(addr)
    }

    /// A closed TCP socket from the idle pool, or a newly allocated one.
    pub fn tcp_acquire(&mut self) -> Result<SocketHandle, NetError> {
        if let Some(h) = self.idle_tcp.pop() {
            return Ok(h);
        }
        if self.tcp_allocated >= MAX_TCP_SOCKETS {
            return Err(NetError::SocketLimit);
        }
        self.tcp_allocated += 1;
        self.stats.tcp_sockets_allocated += 1;
        let sock = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0u8; TCP_RX_BUF]),
            tcp::SocketBuffer::new(vec![0u8; TCP_TX_BUF]),
        );
        Ok(self.sockets.add(sock))
    }

    /// Return a socket to the pool (aborting it if still open). Sockets
    /// beyond [`MAX_IDLE_TCP_SOCKETS`] are freed with their buffers.
    pub fn tcp_release(&mut self, h: SocketHandle) {
        let sock = self.sockets.get_mut::<tcp::Socket>(h);
        if sock.is_open() {
            sock.abort();
            // Emit the RST now so the peer does not wait for a timeout.
            self.poll();
        }
        if self.idle_tcp.len() < MAX_IDLE_TCP_SOCKETS {
            self.idle_tcp.push(h);
        } else {
            self.sockets.remove(h);
            self.tcp_allocated -= 1;
        }
    }

    /// Gracefully close (FIN) and return the socket to the pool once the
    /// close completes or `deadline_us` passes.
    pub fn tcp_close(&mut self, h: SocketHandle, deadline_us: u64) {
        self.sockets.get_mut::<tcp::Socket>(h).close();
        let _ = self.block_until(deadline_us, |s| {
            let st = s.sockets.get::<tcp::Socket>(h).state();
            matches!(
                st,
                tcp::State::Closed | tcp::State::TimeWait | tcp::State::FinWait2
            )
            .then_some(())
        });
        self.tcp_release(h);
    }

    #[inline]
    pub fn tcp(&mut self, h: SocketHandle) -> &mut tcp::Socket<'static> {
        self.sockets.get_mut::<tcp::Socket>(h)
    }

    fn ephemeral_port(&mut self) -> u16 {
        let p = self.next_port;
        self.next_port = if p >= 65534 { 49152 } else { p + 1 };
        p
    }

    /// Start a TCP connection to `ip:port` without waiting for the
    /// handshake (poll [`tcp::Socket::state`] for `Established`).
    pub fn tcp_connect_start(
        &mut self,
        ip: Ipv4Address,
        port: u16,
        deadline_us: u64,
    ) -> Result<SocketHandle, NetError> {
        if !self.is_configured() {
            self.block_until(deadline_us, |s| s.is_configured().then_some(()))
                .ok_or(NetError::NotConfigured)?;
        }
        let h = self.tcp_acquire()?;
        let local_port = self.ephemeral_port();
        self.stats.tcp_connects += 1;
        self.prime_neighbor(ip);
        let connected = {
            let cx = self.iface.context();
            let sock = self.sockets.get_mut::<tcp::Socket>(h);
            sock.set_nagle_enabled(false);
            sock.connect(cx, IpEndpoint::new(IpAddress::Ipv4(ip), port), local_port)
        };
        if connected.is_err() {
            self.tcp_release(h);
            return Err(NetError::ConnectionRefused);
        }
        // Emit the SYN now.
        self.poll();
        Ok(h)
    }

    /// Open a TCP connection to `ip:port`.
    pub fn tcp_connect(
        &mut self,
        ip: Ipv4Address,
        port: u16,
        deadline_us: u64,
    ) -> Result<SocketHandle, NetError> {
        let h = self.tcp_connect_start(ip, port, deadline_us)?;
        let state = self.block_until(deadline_us, |s| match s.tcp(h).state() {
            tcp::State::Established => Some(Ok(())),
            tcp::State::Closed | tcp::State::TimeWait => Some(Err(NetError::ConnectionRefused)),
            _ => None,
        });
        match state {
            Some(Ok(())) => Ok(h),
            Some(Err(e)) => {
                self.tcp_release(h);
                Err(e)
            }
            None => {
                self.tcp_release(h);
                Err(NetError::Timeout)
            }
        }
    }

    /// Write all of `data` (blocking on the send window).
    pub fn tcp_send_all(
        &mut self,
        h: SocketHandle,
        mut data: &[u8],
        deadline_us: u64,
    ) -> Result<(), NetError> {
        while !data.is_empty() {
            let sock = self.tcp(h);
            if !sock.may_send() {
                return Err(NetError::ConnectionReset);
            }
            if sock.can_send() {
                let n = sock
                    .send_slice(data)
                    .map_err(|_| NetError::ConnectionReset)?;
                data = &data[n..];
                if data.is_empty() {
                    break;
                }
            }
            self.block_until(deadline_us, |s| {
                let sock = s.tcp(h);
                (sock.can_send() || !sock.may_send()).then_some(())
            })
            .ok_or(NetError::Timeout)?;
        }
        // Push the tail out now rather than at the next poll.
        self.poll();
        Ok(())
    }

    /// Append received bytes to `out` (at most `max`); `Ok(0)` = EOF.
    pub fn tcp_recv(
        &mut self,
        h: SocketHandle,
        out: &mut Vec<u8>,
        max: usize,
        deadline_us: u64,
    ) -> Result<usize, NetError> {
        self.block_until(deadline_us, |s| {
            let sock = s.tcp(h);
            if sock.can_recv() {
                let r = sock.recv(|buf| {
                    let n = buf.len().min(max);
                    out.extend_from_slice(&buf[..n]);
                    (n, n)
                });
                return Some(r.map_err(|_| NetError::ConnectionReset));
            }
            (!sock.may_recv()).then_some(Ok(0))
        })
        .unwrap_or(Err(NetError::Timeout))
    }

    /// Receive into `out`; `Ok(0)` = EOF.
    pub fn tcp_recv_slice(
        &mut self,
        h: SocketHandle,
        out: &mut [u8],
        deadline_us: u64,
    ) -> Result<usize, NetError> {
        self.block_until(deadline_us, |s| {
            let sock = s.tcp(h);
            if sock.can_recv() {
                return Some(sock.recv_slice(out).map_err(|_| NetError::ConnectionReset));
            }
            (!sock.may_recv()).then_some(Ok(0))
        })
        .unwrap_or(Err(NetError::Timeout))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_page_defaults_to_qemu_user_net() {
        let c = NetConfig::from_control(0, 0, 0, 0, 0, 0);
        assert_eq!(c.address, Some(Ipv4Cidr::new(DEFAULT_IPV4, 24)));
        assert_eq!(c.gateway, Some(DEFAULT_GATEWAY));
        assert_eq!(c.dns, Some(DEFAULT_DNS));
        assert_eq!(c.listen_port, 8080);
        assert!(!c.dhcp);

        let d = NetConfig::from_control(0, 0, 0, 0, 1, 9000);
        assert!(d.dhcp && d.address.is_none());
        assert_eq!(d.listen_port, 9000);

        let s = NetConfig::from_control(
            u32::from(Ipv4Address::new(192, 168, 7, 9)),
            u32::from(Ipv4Address::new(192, 168, 7, 1)),
            u32::from(Ipv4Address::new(1, 1, 1, 1)),
            16,
            0,
            0,
        );
        assert_eq!(
            s.address,
            Some(Ipv4Cidr::new(Ipv4Address::new(192, 168, 7, 9), 16))
        );
        assert_eq!(s.gateway, Some(Ipv4Address::new(192, 168, 7, 1)));
        assert_eq!(s.dns, Some(Ipv4Address::new(1, 1, 1, 1)));
    }
}
