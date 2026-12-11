//! Concrete Ring-0 stack: the probed `virtio-net` device, `smoltcp`, the
//! `rustls` client and the inbound HTTP/1.1 server behind one non-generic
//! API.
//!
//! Everything generic over [`NetDevice`](crate::NetDevice) is monomorphized
//! *here*, so it is compiled under this crate's build profile (size-optimized,
//! no overflow checks) and its constant data stays out of the kernel crate's
//! hot `.data` pages.

use alloc::vec::Vec;

use crate::http_client::{self, FetchTimings, Request, Response, TlsClient};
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
}

pub struct Ring0Net {
    stack: NetStack<VirtioNet>,
    /// `None` without AES-NI (HTTPS then fails as a network error).
    tls: Option<TlsClient>,
    server: Option<HttpServer>,
}

impl Ring0Net {
    /// Probe PCI buses `0..max_bus` for a transitional virtio-net function
    /// and bring the stack up on it.
    ///
    /// # Safety
    /// Ring 0 port I/O on a platform emulating PCI configuration mechanism #1.
    #[inline(never)]
    pub unsafe fn probe(
        max_bus: u8,
        config: NetConfig,
        platform: Platform,
        seed: u64,
    ) -> Option<Self> {
        let pci = unsafe { virtio_net::probe(max_bus) }?;
        let dev = unsafe { VirtioNet::new(pci, platform.virt_to_phys) }.ok()?;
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
        })
    }

    pub fn config(&self) -> &NetConfig {
        &self.stack.config
    }

    pub fn now_us(&self) -> u64 {
        self.stack.now_us()
    }

    /// One outbound request, run to completion (following redirects).
    #[inline(never)]
    pub fn fetch(
        &mut self,
        req: &Request<'_>,
        timeout_us: u64,
        timings: &mut FetchTimings,
    ) -> Result<Response, NetError> {
        http_client::fetch(&mut self.stack, self.tls.as_ref(), req, timeout_us, timings)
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
