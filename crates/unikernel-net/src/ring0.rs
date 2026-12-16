//! Concrete Ring-0 stack: the probed `virtio-net` device, `smoltcp`, the
//! `rustls` client and the inbound HTTP/1.1 server behind one non-generic
//! API.
//!
//! Everything generic over [`NetDevice`](crate::NetDevice) is monomorphized
//! *here*, so it is compiled under this crate's build profile (size-optimized,
//! no overflow checks) and its constant data stays out of the kernel crate's
//! hot `.data` pages.

use alloc::vec::Vec;

use crate::http_client::{self, ConnPool, FetchTimings, Request, Response, TlsClient};
use crate::sockets::{SockError, SocketEvent, SocketTable};
use crate::http_server::{HttpServer, RequestToken};
use crate::stack::{NetConfig, NetError, NetStack};
use crate::tls_provider;
use crate::virtio_net::{self, VirtioNet};

/// Platform hooks supplied by the kernel.
#[derive(Clone, Copy)]
pub struct Platform {
    /// Device-visible (DMA) address of a heap virtual address.
    pub virt_to_phys: fn(u64) -> Option<u64>,
    /// Monotonic microseconds.
    pub clock_us: fn() -> u64,
    /// Wall-clock UNIX seconds (certificate validity).
    pub unix_time_secs: fn() -> u64,
    /// Uncached MMIO mapper (`vm_traps::map_mmio_uc`); `None` restricts the
    /// driver to the legacy I/O transport.
    pub map_mmio_uc: Option<virtio_net::MapMmio>,
    /// Modern virtio-net BAR override (`ControlPage::virtio_net_mmio_gpa`,
    /// `0` = PCI scan).
    pub mmio_override: u64,
}

pub struct Ring0Net {
    stack: NetStack<VirtioNet>,
    /// `None` without AES-NI (HTTPS then fails as a network error).
    tls: Option<TlsClient>,
    server: Option<HttpServer>,
    /// Idle keep-alive `fetch()` connections.
    pool: ConnPool,
    /// `node:net` / `node:tls` sockets.
    sockets: SocketTable,
}

impl Ring0Net {
    /// Probe PCI buses `0..max_bus` for a virtio-net function (modern
    /// virtio 1.0 preferred, legacy I/O fallback) and bring the stack up on
    /// it.
    ///
    /// # Safety
    /// Ring 0 port / MMIO access on a platform emulating PCI configuration
    /// mechanism #1.
    #[inline(never)]
    pub unsafe fn probe(
        max_bus: u8,
        config: NetConfig,
        platform: Platform,
        seed: u64,
    ) -> Option<Self> {
        let pci = unsafe { virtio_net::probe(max_bus, platform.mmio_override) }?;
        let dev = unsafe { VirtioNet::new(pci, platform.virt_to_phys, platform.map_mmio_uc) }.ok()?;
        let mac = dev.mac();
        let anchors = dev.provisioned_trust_anchors();
        let stack = NetStack::new(dev, mac, config, platform.clock_us, seed);
        let tls = if tls_provider::hardware_supported() {
            let extra = anchors
                .as_deref()
                .map(TlsClient::split_anchor_blob)
                .unwrap_or_default();
            TlsClient::new(&extra, platform.unix_time_secs).ok()
        } else {
            None
        };
        Some(Self {
            stack,
            tls,
            server: None,
            pool: ConnPool::new(),
            sockets: SocketTable::new(),
        })
    }

    pub fn config(&self) -> &NetConfig {
        &self.stack.config
    }

    pub fn now_us(&self) -> u64 {
        self.stack.now_us()
    }

    /// `true` on the virtio 1.0 transport.
    pub fn is_modern(&self) -> bool {
        self.stack.device.is_modern()
    }

    /// One outbound request, run to completion (following redirects).
    #[inline(never)]
    pub fn fetch(
        &mut self,
        req: &Request<'_>,
        timeout_us: u64,
        timings: &mut FetchTimings,
    ) -> Result<Response, NetError> {
        http_client::fetch(
            &mut self.stack,
            self.tls.as_ref(),
            &mut self.pool,
            req,
            timeout_us,
            timings,
        )
    }

    /// Keep-alive pool counters.
    pub fn pool(&self) -> &ConnPool {
        &self.pool
    }

    /// Socket table counters.
    pub fn sockets(&self) -> &SocketTable {
        &self.sockets
    }

    /// Forget every connection: pooled `fetch()` connections, `node:net`
    /// sockets and cached TLS sessions (after a snapshot restore the host
    /// side of each is gone, and its peers are other processes' peers).
    #[inline(never)]
    pub fn reset_connections(&mut self) {
        self.pool.clear(&mut self.stack);
        self.sockets.reset(&mut self.stack);
        if let Some(tls) = self.tls.as_ref() {
            tls.sessions().clear();
        }
    }

    /// New TCP / DNS randomness ([`NetStack::reseed`]) after a snapshot
    /// restore, and no TLS resumption tickets shared with the other VMs
    /// restored from it.
    #[inline(never)]
    pub fn reseed(&mut self, seed: u64) {
        self.stack.reseed(seed);
        if let Some(tls) = self.tls.as_ref() {
            tls.sessions().clear();
        }
    }

    /// `node:net.connect` / `tls.connect`: start a connection (`sni` =
    /// TLS from the start). Events follow from [`poll_sockets`](Self::poll_sockets).
    #[inline(never)]
    pub fn socket_connect(&mut self, host: &str, port: u16, sni: Option<&str>) -> Result<u64, SockError> {
        self.sockets
            .connect(&mut self.stack, self.tls.as_ref(), host, port, sni)
    }

    #[inline(never)]
    pub fn socket_write(&mut self, id: u64, data: &[u8]) -> bool {
        self.sockets.write(&mut self.stack, id, data)
    }

    pub fn socket_end(&mut self, id: u64) {
        self.sockets.end(id);
    }

    #[inline(never)]
    pub fn socket_destroy(&mut self, id: u64) {
        self.sockets.destroy(&mut self.stack, id);
    }

    /// STARTTLS: upgrade an open plain socket in place.
    #[inline(never)]
    pub fn socket_upgrade_tls(&mut self, id: u64, sni: &str) -> Result<(), SockError> {
        self.sockets.upgrade_tls(self.tls.as_ref(), id, sni)
    }

    /// Poll the stack and every socket; appends events and returns the
    /// number of JS-visible sockets still open. With nothing ready, idles
    /// the device for at most `idle_max_us`.
    #[inline(never)]
    pub fn poll_sockets(&mut self, out: &mut Vec<(u64, SocketEvent)>, idle_max_us: u64) -> usize {
        if self.sockets.is_empty() {
            return 0;
        }
        self.stack.poll();
        let before = out.len();
        let open = self.sockets.poll(&mut self.stack, out);
        if out.len() == before && idle_max_us > 0 {
            self.stack.idle(idle_max_us);
            self.stack.poll();
            self.sockets.poll(&mut self.stack, out)
        } else {
            open
        }
    }

    /// `true` while any socket (including background closes) exists.
    pub fn has_sockets(&self) -> bool {
        !self.sockets.is_empty()
    }

    /// Start accepting HTTP/1.1 connections on `config().listen_port`.
    #[inline(never)]
    pub fn listen(&mut self) -> Result<(), NetError> {
        if self.server.is_none() {
            let port = self.stack.config.listen_port;
            self.server = Some(HttpServer::new(&mut self.stack, port)?);
        }
        Ok(())
    }

    /// Poll the stack once and return the next complete inbound request
    /// (bridge-framed into `ingress`); idles the device for at most
    /// `idle_max_us` when there is nothing to do.
    #[inline(never)]
    pub fn poll_request(
        &mut self,
        ingress: &mut Vec<u8>,
        idle_max_us: u64,
    ) -> Option<RequestToken> {
        let server = self.server.as_mut()?;
        self.stack.poll();
        let tok = server.poll_request(&mut self.stack, ingress);
        if tok.is_none() && !server.has_pending_output() {
            self.stack.idle(idle_max_us);
        }
        tok
    }

    /// Send the bridge reply (`STATUS\n` + headers + `\n` + body) for `tok`.
    #[inline(never)]
    pub fn respond(&mut self, tok: RequestToken, egress: &[u8]) {
        if let Some(server) = self.server.as_mut() {
            server.respond(&mut self.stack, tok, egress);
        }
    }

    /// Flush queued responses for up to `timeout_us`.
    #[inline(never)]
    pub fn drain(&mut self, timeout_us: u64) {
        let Some(server) = self.server.as_mut() else {
            return;
        };
        let deadline = self.stack.now_us().saturating_add(timeout_us);
        while server.has_pending_output() && self.stack.now_us() < deadline {
            server.flush(&mut self.stack);
            self.stack.idle(1_000);
        }
    }
}
