//! Non-blocking client sockets for `node:net` / `node:tls`: plain TCP,
//! direct TLS, and in-place STARTTLS upgrades (PostgreSQL `SSLRequest`,
//! SMTP/IMAP `STARTTLS`, Redis `tls.connect({ socket })`).
//!
//! The table is polled by the kernel between JS turns; every call is
//! non-blocking except name resolution (DNS answers come from the local
//! switch). Events are appended to a caller-owned queue, so the caller can
//! release the stack before handing them to JS (callbacks may write again).
//!
//! Bounds: [`MAX_SOCKETS`] JS-visible sockets (they share the stack's
//! socket pool with `fetch()`), [`MAX_TX_BYTES`] of unsent bytes per socket,
//! [`RX_PER_POLL`] bytes received per socket per poll.

use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use smoltcp::iface::SocketHandle;
use smoltcp::socket::tcp::State;
use smoltcp::wire::{IpAddress, Ipv4Address};

use crate::http_client::{TlsClient, TlsStream};
use crate::stack::{NetDevice, NetError, NetStack};

/// JS-visible sockets open at once.
pub const MAX_SOCKETS: usize = 8;
/// Unsent bytes accepted per socket before `write` reports failure.
pub const MAX_TX_BYTES: usize = 8 << 20;
/// Bytes received per socket per poll (bounds one event batch).
pub const RX_PER_POLL: usize = 256 << 10;
const CONNECT_TIMEOUT_US: u64 = 30_000_000;
const DNS_TIMEOUT_US: u64 = 5_000_000;
/// Graceful-close budget after `destroy` with bytes still in flight.
const LINGER_US: u64 = 2_000_000;

/// One socket notification (`node:net` `EV_*`).
#[derive(Debug, PartialEq, Eq)]
pub enum SocketEvent {
    Connected {
        local: (Ipv4Address, u16),
        remote: (Ipv4Address, u16),
    },
    TlsUpgraded {
        alpn: Option<Vec<u8>>,
    },
    Data(Vec<u8>),
    Eof,
    /// Terminal: the socket is gone after this event.
    Error {
        code: &'static str,
        message: String,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SocketStats {
    pub opened: u64,
    pub tls_full: u64,
    pub tls_resumed: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub errors: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Connecting,
    Handshaking,
    Open,
    /// Destroyed by JS; flushing and closing in the background.
    Lingering,
}

struct Slot {
    id: u64,
    h: SocketHandle,
    phase: Phase,
    deadline: u64,
    remote: (Ipv4Address, u16),
    tls: Option<Box<TlsStream>>,
    /// The TLS session belongs to `connect` (report `Connected` when done)
    /// rather than to a STARTTLS upgrade (`TlsUpgraded`).
    direct_tls: bool,
    tx: Vec<u8>,
    /// `tx[..raw_prefix]` was queued before a STARTTLS upgrade and goes out
    /// in plaintext ahead of the handshake.
    raw_prefix: usize,
    end: bool,
    fin_sent: bool,
    eof_sent: bool,
}

/// The socket table (one per [`crate::Ring0Net`]).
#[derive(Default)]
pub struct SocketTable {
    slots: Vec<Slot>,
    next_id: u64,
    pub stats: SocketStats,
}

/// `(code, message)` for a refused operation (Node.js `err.code`).
pub type SockError = (&'static str, String);

fn tls_error_code(e: &NetError) -> &'static str {
    match e {
        NetError::Tls(rustls::Error::InvalidCertificate(c)) => match c {
            rustls::CertificateError::NotValidForName
            | rustls::CertificateError::NotValidForNameContext { .. } => {
                "ERR_TLS_CERT_ALTNAME_INVALID"
            }
            rustls::CertificateError::Expired
            | rustls::CertificateError::ExpiredContext { .. } => "CERT_HAS_EXPIRED",
            rustls::CertificateError::UnknownIssuer => "UNABLE_TO_VERIFY_LEAF_SIGNATURE",
            _ => "ERR_TLS_CERT_INVALID",
        },
        NetError::Tls(_) => "ERR_SSL_HANDSHAKE_FAILURE",
        NetError::Timeout => "ETIMEDOUT",
        _ => "ECONNRESET",
    }
}

impl SocketTable {
    pub const fn new() -> Self {
        Self {
            slots: Vec::new(),
            next_id: 0,
            stats: SocketStats {
                opened: 0,
                tls_full: 0,
                tls_resumed: 0,
                bytes_in: 0,
                bytes_out: 0,
                errors: 0,
            },
        }
    }

    /// JS-visible (not lingering) sockets.
    pub fn active(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| s.phase != Phase::Lingering)
            .count()
    }

    /// Any socket at all, including background closes.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    fn index(&self, id: u64) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| s.id == id && s.phase != Phase::Lingering)
    }

    /// Start a connection to `host:port`; with `sni`, a TLS client handshake
    /// follows the TCP connect. Returns the socket id.
    pub fn connect<D: NetDevice>(
        &mut self,
        s: &mut NetStack<D>,
        tls: Option<&TlsClient>,
        host: &str,
        port: u16,
        sni: Option<&str>,
    ) -> Result<u64, SockError> {
        if self.active() >= MAX_SOCKETS {
            return Err(("EMFILE", "Too many open sockets".to_string()));
        }
        let stream = match sni {
            Some(name) => {
                let client = tls.ok_or_else(|| ("ENOTSUP", "TLS is unavailable".to_string()))?;
                Some(Box::new(
                    TlsStream::for_socket(client, name)
                        .map_err(|_| ("ERR_INVALID_ARG_VALUE", alloc::format!("invalid servername {name}")))?,
                ))
            }
            None => None,
        };
        let deadline = s.now_us().saturating_add(DNS_TIMEOUT_US);
        let ip = s.resolve(host, deadline).map_err(|e| match e {
            NetError::NotConfigured => ("ENETUNREACH", alloc::format!("connect ENETUNREACH {host}:{port}")),
            NetError::Timeout => ("ETIMEDOUT", alloc::format!("getaddrinfo ETIMEDOUT {host}")),
            _ => ("ENOTFOUND", alloc::format!("getaddrinfo ENOTFOUND {host}")),
        })?;
        let h = s.tcp_connect_start(ip, port, deadline).map_err(|e| match e {
            NetError::SocketLimit => ("EMFILE", "Too many open sockets".to_string()),
            _ => ("ECONNREFUSED", alloc::format!("connect ECONNREFUSED {ip}:{port}")),
        })?;
        self.next_id += 1;
        let id = self.next_id;
        self.stats.opened += 1;
        self.slots.push(Slot {
            id,
            h,
            phase: Phase::Connecting,
            deadline: s.now_us().saturating_add(CONNECT_TIMEOUT_US),
            remote: (ip, port),
            direct_tls: stream.is_some(),
            tls: stream,
            tx: Vec::new(),
            raw_prefix: 0,
            end: false,
            fin_sent: false,
            eof_sent: false,
        });
        Ok(id)
    }

    /// Queue `data` (sent as far as the window allows right away).
    pub fn write<D: NetDevice>(&mut self, s: &mut NetStack<D>, id: u64, data: &[u8]) -> bool {
        let Some(i) = self.index(id) else {
            return false;
        };
        let slot = &mut self.slots[i];
        if slot.end || slot.tx.len() + data.len() > MAX_TX_BYTES {
            return false;
        }
        let mut data = data;
        if slot.phase == Phase::Open && slot.tls.is_none() && slot.tx.is_empty() {
            // Straight into the socket buffer: no intermediate copy.
            let sock = s.tcp(slot.h);
            if !sock.may_send() {
                return false;
            }
            let n = sock.send_slice(data).unwrap_or(0);
            self.stats.bytes_out += n as u64;
            data = &data[n..];
        }
        slot.tx.extend_from_slice(data);
        if slot.phase == Phase::Open
            && let Some(t) = slot.tls.as_mut()
        {
            let before = slot.tx.len();
            if t.pump(s, slot.h, &mut slot.tx, false).is_err() {
                return false;
            }
            self.stats.bytes_out += (before - slot.tx.len()) as u64;
        }
        s.poll();
        true
    }

    /// Half-close after the queued bytes (`close_notify` + FIN for TLS);
    /// takes effect on the next [`poll`](Self::poll).
    pub fn end(&mut self, id: u64) {
        if let Some(i) = self.index(id) {
            self.slots[i].end = true;
        }
    }

    /// Detach `id` from JS. Unread input aborts (RST, as a kernel would);
    /// otherwise queued bytes are flushed and the socket closes gracefully
    /// in the background for at most [`LINGER_US`].
    pub fn destroy<D: NetDevice>(&mut self, s: &mut NetStack<D>, id: u64) {
        let Some(i) = self.index(id) else {
            return;
        };
        let now = s.now_us();
        let slot = &mut self.slots[i];
        let sock = s.tcp(slot.h);
        let unread = sock.can_recv();
        let idle = slot.tx.is_empty() && slot.tls.as_ref().is_none_or(|t| !t.has_pending_output());
        if unread || slot.phase == Phase::Connecting || (idle && !sock.is_open()) {
            let h = slot.h;
            self.slots.remove(i);
            s.tcp_release(h);
            return;
        }
        slot.phase = Phase::Lingering;
        slot.end = true;
        slot.deadline = now.saturating_add(LINGER_US);
    }

    /// Upgrade an open plain socket to TLS in place (STARTTLS). Plaintext
    /// queued before the call is sent first; `TlsUpgraded` follows the
    /// handshake.
    pub fn upgrade_tls(&mut self, tls: Option<&TlsClient>, id: u64, sni: &str) -> Result<(), SockError> {
        let client = tls.ok_or_else(|| ("ENOTSUP", "TLS is unavailable".to_string()))?;
        let i = self
            .index(id)
            .ok_or_else(|| ("EBADF", "socket is closed".to_string()))?;
        let slot = &mut self.slots[i];
        if slot.phase != Phase::Open || slot.tls.is_some() || slot.end {
            return Err(("EINVAL", "socket cannot be upgraded".to_string()));
        }
        let name = if sni.is_empty() {
            alloc::format!("{}", slot.remote.0)
        } else {
            sni.to_string()
        };
        let stream = TlsStream::for_socket(client, &name)
            .map_err(|_| ("ERR_INVALID_ARG_VALUE", alloc::format!("invalid servername {name}")))?;
        slot.tls = Some(Box::new(stream));
        slot.raw_prefix = slot.tx.len();
        slot.direct_tls = false;
        slot.phase = Phase::Handshaking;
        slot.deadline = u64::MAX;
        Ok(())
    }

    /// Advance every socket; appends events and returns the number of
    /// JS-visible sockets still open.
    pub fn poll<D: NetDevice>(&mut self, s: &mut NetStack<D>, out: &mut Vec<(u64, SocketEvent)>) -> usize {
        let mut i = 0;
        while i < self.slots.len() {
            if self.step(s, i, out) {
                i += 1;
            } else {
                let h = self.slots.remove(i).h;
                s.tcp_release(h);
            }
        }
        self.active()
    }

    /// Drop every socket (snapshot restore: the host side is gone).
    pub fn reset<D: NetDevice>(&mut self, s: &mut NetStack<D>) {
        for slot in self.slots.drain(..) {
            s.tcp_release(slot.h);
        }
    }

    /// One state-machine step; `false` = remove the slot.
    fn step<D: NetDevice>(&mut self, s: &mut NetStack<D>, i: usize, out: &mut Vec<(u64, SocketEvent)>) -> bool {
        let now = s.now_us();
        let stats = &mut self.stats;
        let slot = &mut self.slots[i];
        let id = slot.id;
        let fail = |out: &mut Vec<(u64, SocketEvent)>, stats: &mut SocketStats, code: &'static str, message: String| {
            stats.errors += 1;
            out.push((id, SocketEvent::Error { code, message }));
            false
        };
        if slot.phase == Phase::Connecting {
            match s.tcp(slot.h).state() {
                State::Established => {
                    if slot.tls.is_some() {
                        slot.phase = Phase::Handshaking;
                    } else {
                        slot.phase = Phase::Open;
                        out.push((id, connected(s, slot)));
                    }
                }
                State::Closed | State::TimeWait => {
                    let (ip, port) = slot.remote;
                    return fail(out, stats, "ECONNREFUSED", alloc::format!("connect ECONNREFUSED {ip}:{port}"));
                }
                _ if now > slot.deadline => {
                    let (ip, port) = slot.remote;
                    return fail(out, stats, "ETIMEDOUT", alloc::format!("connect ETIMEDOUT {ip}:{port}"));
                }
                _ => return true,
            }
        }
        if slot.phase == Phase::Handshaking {
            // Plaintext queued before a STARTTLS upgrade goes out first.
            if slot.raw_prefix > 0 {
                let sock = s.tcp(slot.h);
                if let Ok(n) = sock.send_slice(&slot.tx[..slot.raw_prefix]) {
                    stats.bytes_out += n as u64;
                    slot.tx.drain(..n);
                    slot.raw_prefix -= n;
                }
                if slot.raw_prefix > 0 {
                    return true;
                }
            }
            let t = slot.tls.as_mut().expect("handshaking socket has TLS");
            let mut none = Vec::new();
            if let Err(e) = t.pump(s, slot.h, &mut none, false) {
                return fail(out, stats, tls_error_code(&e), alloc::format!("{e}"));
            }
            if !t.is_established() {
                return true;
            }
            if t.resumed() {
                stats.tls_resumed += 1;
            } else {
                stats.tls_full += 1;
            }
            slot.phase = Phase::Open;
            if slot.direct_tls {
                let ev = connected(s, slot);
                out.push((id, ev));
            } else {
                let alpn = slot.tls.as_ref().and_then(|t| t.alpn().map(<[u8]>::to_vec));
                out.push((id, SocketEvent::TlsUpgraded { alpn }));
            }
        }
        let lingering = slot.phase == Phase::Lingering;
        // Transmit + receive.
        if let Some(t) = slot.tls.as_mut() {
            let before = slot.tx.len();
            let r = t.pump(s, slot.h, &mut slot.tx, slot.end);
            stats.bytes_out += (before - slot.tx.len()) as u64;
            if let Err(e) = r {
                if lingering {
                    return false;
                }
                return fail(out, stats, tls_error_code(&e), alloc::format!("{e}"));
            }
            let mut data = Vec::new();
            if t.take_plain(&mut data) > 0 {
                stats.bytes_in += data.len() as u64;
                if !lingering {
                    out.push((id, SocketEvent::Data(data)));
                }
            }
            if t.peer_closed() && !slot.eof_sent {
                slot.eof_sent = true;
                if !lingering {
                    out.push((id, SocketEvent::Eof));
                }
            }
        } else {
            let sock = s.tcp(slot.h);
            if !slot.tx.is_empty()
                && sock.may_send()
                && let Ok(n) = sock.send_slice(&slot.tx)
            {
                stats.bytes_out += n as u64;
                slot.tx.drain(..n);
            }
            let mut got = 0usize;
            while sock.can_recv() && got < RX_PER_POLL {
                let mut data = Vec::new();
                let r = sock.recv(|b| {
                    let n = b.len().min(RX_PER_POLL - got);
                    data.extend_from_slice(&b[..n]);
                    (n, n)
                });
                match r {
                    Ok(n) if n > 0 => {
                        got += n;
                        stats.bytes_in += n as u64;
                        if !lingering {
                            out.push((id, SocketEvent::Data(data)));
                        }
                    }
                    _ => break,
                }
            }
            if !sock.may_recv() && !sock.can_recv() && !slot.eof_sent {
                let reset = sock.state() == State::Closed && !slot.fin_sent;
                slot.eof_sent = true;
                if !lingering {
                    if reset {
                        return fail(out, stats, "ECONNRESET", "read ECONNRESET".to_string());
                    }
                    out.push((id, SocketEvent::Eof));
                }
            }
        }
        // Half-close once everything queued is in the socket.
        let flushed = slot.tx.is_empty() && slot.tls.as_ref().is_none_or(|t| !t.has_pending_output());
        if slot.end && flushed && !slot.fin_sent {
            s.tcp(slot.h).close();
            slot.fin_sent = true;
        }
        if lingering {
            let st = s.tcp(slot.h).state();
            let done = matches!(st, State::Closed | State::TimeWait | State::FinWait2)
                || (slot.fin_sent && st == State::LastAck);
            if done || now > slot.deadline {
                return false;
            }
        }
        true
    }
}

fn connected<D: NetDevice>(s: &mut NetStack<D>, slot: &Slot) -> SocketEvent {
    let local = s
        .tcp(slot.h)
        .local_endpoint()
        .map(|e| {
            let ip = match e.addr {
                IpAddress::Ipv4(v4) => v4,
                #[allow(unreachable_patterns)]
                _ => Ipv4Address::UNSPECIFIED,
            };
            (ip, e.port)
        })
        .unwrap_or((Ipv4Address::UNSPECIFIED, 0));
    SocketEvent::Connected {
        local,
        remote: slot.remote,
    }
}
