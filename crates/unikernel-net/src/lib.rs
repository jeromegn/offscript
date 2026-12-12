//! Ring-0 `#![no_std]` networking for Offscript unikernels.
//!
//! - [`virtio_net`]: poll-mode PCI `virtio-net` driver (legacy I/O BAR).
//! - [`stack`]: `smoltcp` IPv4 interface, DHCPv4, DNS, pooled TCP sockets.
//! - [`tls_provider`]: `rustls` `CryptoProvider` on the Ring-0 AES-NI /
//!   SHA-NI kernels, the guest CSPRNG plus `p256`/`p384`/`rsa`.
//! - [`http_client`]: `fetch()` over HTTP/1.1 and HTTPS (TLS 1.3/1.2).
//! - [`http_server`]: inbound HTTP/1.1 keep-alive server for `serve()`.
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod http_client;
pub mod http_server;
pub mod ring0;
pub mod sockets;
pub mod stack;
pub mod tls_provider;
pub mod virtio_net;
pub mod x25519;

pub use http_client::{ConnPool, FetchTimings, PoolStats, Request, Response, TlsClient};
pub use sockets::{SocketEvent, SocketStats, SocketTable};
pub use ring0::{Platform, Ring0Net};
pub use stack::{NetConfig, NetDevice, NetError, NetStack};

#[cfg(test)]
mod tests;
