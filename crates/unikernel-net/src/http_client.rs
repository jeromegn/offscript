//! Ring-0 HTTP/1.1 client (`http://` and `https://`) over the `smoltcp`
//! stack, with TLS through `rustls`' `UnbufferedClientConnection` and the
//! hardware [`crate::tls_provider`].
//!
//! HTTP/1.1 keep-alive through a bounded [`ConnPool`] (at most
//! [`MAX_POOLED_CONNS`] idle `(scheme, host, port)` connections, each idle
//! for at most [`POOL_IDLE_US`]); a request that fails on a reused
//! connection before any response byte arrives is retried once on a fresh
//! connection. `connection: close` from either side is honoured. New TLS
//! connections resume through the shared [`SessionCache`] (TLS 1.3 PSK
//! tickets / TLS 1.2 sessions). Redirects are followed (up to
//! [`MAX_REDIRECTS`]), the header block is bounded at [`MAX_HEADER_BYTES`]
//! and the body at [`MAX_BODY_BYTES`] (`content-length`, `transfer-encoding:
//! chunked`, or read-until-close).

use alloc::borrow::ToOwned;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt::Write as _;

use rustls::client::UnbufferedClientConnection;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::time_provider::TimeProvider;
use rustls::unbuffered::{
    AppDataRecord, ConnectionState, EncodeError, EncryptError, UnbufferedStatus,
};
use rustls::{ClientConfig, RootCertStore};
use smoltcp::iface::SocketHandle;

use crate::stack::{NetDevice, NetError, NetStack};
use crate::tls_provider::SessionCache;

pub const MAX_HEADER_BYTES: usize = 64 << 10;
pub const MAX_BODY_BYTES: usize = 8 << 20;
pub const MAX_REDIRECTS: usize = 20;
/// Default per-fetch deadline.
pub const DEFAULT_TIMEOUT_US: u64 = 30_000_000;
/// Largest TLS record we buffer from the wire (RFC 8446 5.2 + header).
const TLS_RECORD_MAX: usize = 5 + 16384 + 256;
/// Idle keep-alive connections kept by [`ConnPool`] (each holds one pooled
/// smoltcp socket, so this matches `stack::MAX_IDLE_TCP_SOCKETS`).
pub const MAX_POOLED_CONNS: usize = 4;
/// Idle lifetime of a pooled connection (below common server keep-alive
/// timeouts, so the server rarely closes it first).
pub const POOL_IDLE_US: u64 = 15_000_000;
/// Decrypted-plaintext capacity a [`TlsStream`] keeps between reads.
const PLAIN_RETAIN: usize = 64 << 10;

// ---------------------------------------------------------------------------
// URLs
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
}

/// Borrowed view of an absolute `http(s)` URL (as serialized by WHATWG URL).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Url<'a> {
    pub scheme: Scheme,
    pub host: &'a str,
    pub port: u16,
    /// `true` when the URL spelled a non-default port.
    pub explicit_port: bool,
    /// Path + query (`/` when empty); the fragment is dropped.
    pub target: &'a str,
}

impl<'a> Url<'a> {
    pub fn parse(url: &'a str) -> Result<Self, NetError> {
        let (scheme, rest) = url.split_once("://").ok_or(NetError::InvalidUrl)?;
        let scheme = if scheme.eq_ignore_ascii_case("http") {
            Scheme::Http
        } else if scheme.eq_ignore_ascii_case("https") {
            Scheme::Https
        } else {
            return Err(NetError::UnsupportedScheme);
        };
        let rest = rest.split('#').next().unwrap_or("");
        let auth_end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, target) = rest.split_at(auth_end);
        let authority = authority.rsplit('@').next().unwrap_or(authority);
        if authority.starts_with('[') {
            // IPv6 literals: the Ring-0 stack is IPv4-only.
            return Err(NetError::InvalidUrl);
        }
        let default_port = match scheme {
            Scheme::Http => 80,
            Scheme::Https => 443,
        };
        let (host, port, explicit_port) = match authority.rsplit_once(':') {
            Some((h, p)) if !p.is_empty() => {
                let port: u16 = p.parse().map_err(|_| NetError::InvalidUrl)?;
                (h, port, port != default_port)
            }
            Some((h, _)) => (h, default_port, false),
            None => (authority, default_port, false),
        };
        if host.is_empty() {
            return Err(NetError::InvalidUrl);
        }
        let target = if target.is_empty() { "/" } else { target };
        Ok(Self {
            scheme,
            host,
            port,
            explicit_port,
            target,
        })
    }
}

// ---------------------------------------------------------------------------
// TLS client configuration
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Ring0Time(fn() -> u64);

impl TimeProvider for Ring0Time {
    fn current_time(&self) -> Option<UnixTime> {
        let secs = (self.0)();
        (secs != 0).then(|| UnixTime::since_unix_epoch(core::time::Duration::from_secs(secs)))
    }
}

/// Shared `rustls` client configuration: `webpki-roots` plus any extra DER
/// trust anchors, the Ring-0 hardware provider, TLS 1.3 + 1.2, and a bounded
/// [`SessionCache`] shared by `fetch()` (ALPN `http/1.1`) and `node:tls`
/// sockets (no ALPN).
pub struct TlsClient {
    config: Arc<ClientConfig>,
    socket_config: Arc<ClientConfig>,
    sessions: Arc<SessionCache>,
    pub extra_anchors: usize,
}

impl TlsClient {
    /// `unix_time_secs` supplies certificate-validity time.
    pub fn new(extra_anchors_der: &[&[u8]], unix_time_secs: fn() -> u64) -> Result<Self, NetError> {
        let mut roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let mut extra = 0;
        for der in extra_anchors_der {
            roots
                .add(CertificateDer::from(der.to_vec()))
                .map_err(NetError::Tls)?;
            extra += 1;
        }
        let provider = Arc::new(crate::tls_provider::provider());
        let mut config =
            ClientConfig::builder_with_details(provider, Arc::new(Ring0Time(unix_time_secs)))
                .with_safe_default_protocol_versions()
                .map_err(NetError::Tls)?
                .with_root_certificates(roots)
                .with_no_client_auth();
        let sessions = Arc::new(SessionCache::new());
        config.resumption = rustls::client::Resumption::store(sessions.clone());
        let socket_config = Arc::new(config.clone());
        config.alpn_protocols = alloc::vec![b"http/1.1".to_vec()];
        Ok(Self {
            config: Arc::new(config),
            socket_config,
            sessions,
            extra_anchors: extra,
        })
    }

    /// The bounded TLS session cache (tickets survive across connections).
    pub fn sessions(&self) -> &SessionCache {
        &self.sessions
    }

    /// Configuration for `node:tls` sockets (same roots and session cache,
    /// no ALPN).
    pub fn socket_config(&self) -> Arc<ClientConfig> {
        self.socket_config.clone()
    }

    /// Parse a `u32 len (LE) || DER` sequence (the VMM provisioning blob).
    pub fn split_anchor_blob(mut blob: &[u8]) -> Vec<&[u8]> {
        let mut out = Vec::new();
        while blob.len() >= 4 {
            let n = u32::from_le_bytes([blob[0], blob[1], blob[2], blob[3]]) as usize;
            let Some(der) = blob.get(4..4 + n) else { break };
            out.push(der);
            blob = &blob[4 + n..];
        }
        out
    }

    pub fn config(&self) -> Arc<ClientConfig> {
        self.config.clone()
    }
}

// ---------------------------------------------------------------------------
// TLS stream over a smoltcp TCP socket
// ---------------------------------------------------------------------------

enum Goal<'a> {
    Handshake,
    Write(&'a [u8]),
    Read,
}

/// `rustls` unbuffered client driven over one TCP socket. Buffers: one
/// incoming record window (grown to at most two records), one outgoing
/// window, and decrypted application data awaiting the consumer.
///
/// [`TlsStream::handshake`] / [`write_all`](TlsStream::write_all) /
/// [`read`](TlsStream::read) block on the stack (`fetch()`);
/// [`TlsStream::pump`] never blocks (`node:tls` sockets).
pub struct TlsStream {
    conn: UnbufferedClientConnection,
    incoming: Vec<u8>,
    in_used: usize,
    outgoing: Vec<u8>,
    /// Ciphertext `outgoing[out_sent..out_used]` is not yet in the socket.
    out_used: usize,
    out_sent: usize,
    plain: Vec<u8>,
    peer_closed: bool,
    handshake_done: bool,
    close_notify_queued: bool,
}

impl TlsStream {
    pub fn new(client: &TlsClient, host: &str) -> Result<Self, NetError> {
        Self::with_config(client.config(), host)
    }

    /// A stream for a `node:tls` socket (no ALPN).
    pub fn for_socket(client: &TlsClient, host: &str) -> Result<Self, NetError> {
        Self::with_config(client.socket_config(), host)
    }

    fn with_config(config: Arc<ClientConfig>, host: &str) -> Result<Self, NetError> {
        let name = ServerName::try_from(host.to_owned()).map_err(|_| NetError::InvalidUrl)?;
        let conn = UnbufferedClientConnection::new(config, name).map_err(NetError::Tls)?;
        Ok(Self {
            conn,
            incoming: alloc::vec![0u8; TLS_RECORD_MAX],
            in_used: 0,
            outgoing: alloc::vec![0u8; TLS_RECORD_MAX],
            out_used: 0,
            out_sent: 0,
            plain: Vec::new(),
            peer_closed: false,
            handshake_done: false,
            close_notify_queued: false,
        })
    }

    /// `true` once the handshake completed.
    pub fn is_established(&self) -> bool {
        self.handshake_done
    }

    /// `true` after `close_notify` or TCP EOF.
    pub fn peer_closed(&self) -> bool {
        self.peer_closed
    }

    /// `true` when this connection resumed a cached session.
    pub fn resumed(&self) -> bool {
        matches!(
            self.conn.handshake_kind(),
            Some(rustls::HandshakeKind::Resumed)
        )
    }

    /// Negotiated ALPN protocol, if any.
    pub fn alpn(&self) -> Option<&[u8]> {
        self.conn.alpn_protocol()
    }

    /// `true` while ciphertext is waiting for socket room.
    pub fn has_pending_output(&self) -> bool {
        self.out_sent < self.out_used
    }

    /// Move the decrypted bytes out (`out` is replaced when empty, so a
    /// whole response body transfers without a copy).
    pub fn take_plain(&mut self, out: &mut Vec<u8>) -> usize {
        let n = self.plain.len();
        if out.is_empty() {
            core::mem::swap(out, &mut self.plain);
        } else {
            out.extend_from_slice(&self.plain);
        }
        self.plain.clear();
        if self.plain.capacity() > PLAIN_RETAIN {
            self.plain = Vec::new();
        }
        n
    }

    pub fn handshake<D: NetDevice>(
        &mut self,
        s: &mut NetStack<D>,
        h: SocketHandle,
        deadline: u64,
    ) -> Result<(), NetError> {
        self.run(s, h, deadline, Goal::Handshake)
    }

    pub fn write_all<D: NetDevice>(
        &mut self,
        s: &mut NetStack<D>,
        h: SocketHandle,
        data: &[u8],
        deadline: u64,
    ) -> Result<(), NetError> {
        self.run(s, h, deadline, Goal::Write(data))
    }

    /// Move decrypted bytes into `out` (reading more records when none are
    /// buffered); `Ok(0)` = `close_notify` / EOF.
    pub fn read<D: NetDevice>(
        &mut self,
        s: &mut NetStack<D>,
        h: SocketHandle,
        out: &mut Vec<u8>,
        deadline: u64,
    ) -> Result<usize, NetError> {
        if self.plain.is_empty() && !self.peer_closed {
            self.run(s, h, deadline, Goal::Read)?;
        }
        Ok(self.take_plain(out))
    }

    fn flush_out<D: NetDevice>(
        &mut self,
        s: &mut NetStack<D>,
        h: SocketHandle,
        deadline: u64,
    ) -> Result<(), NetError> {
        if self.out_sent < self.out_used {
            s.tcp_send_all(h, &self.outgoing[self.out_sent..self.out_used], deadline)?;
        }
        self.out_used = 0;
        self.out_sent = 0;
        Ok(())
    }

    /// Non-blocking flush; `true` when bytes moved.
    fn flush_nb<D: NetDevice>(&mut self, s: &mut NetStack<D>, h: SocketHandle) -> Result<bool, NetError> {
        if self.out_sent == self.out_used {
            return Ok(false);
        }
        let sock = s.tcp(h);
        if !sock.may_send() {
            return Err(NetError::ConnectionReset);
        }
        let n = sock
            .send_slice(&self.outgoing[self.out_sent..self.out_used])
            .map_err(|_| NetError::ConnectionReset)?;
        self.out_sent += n;
        if self.out_sent == self.out_used {
            self.out_sent = 0;
            self.out_used = 0;
        }
        Ok(n > 0)
    }

    /// Grow the incoming window when full (at most two records).
    fn incoming_room(&mut self) -> Result<(), NetError> {
        if self.in_used == self.incoming.len() {
            if self.incoming.len() >= 2 * TLS_RECORD_MAX {
                return Err(NetError::Tls(rustls::Error::General(
                    "TLS record overflow".to_string(),
                )));
            }
            let grow = self.incoming.len() + TLS_RECORD_MAX;
            self.incoming.resize(grow, 0);
        }
        Ok(())
    }

    fn encrypt_into_out(
        wt: &mut rustls::unbuffered::WriteTraffic<'_, rustls::client::ClientConnectionData>,
        outgoing: &mut Vec<u8>,
        out_used: &mut usize,
        chunk: &[u8],
    ) -> Result<(), NetError> {
        loop {
            match wt.encrypt(chunk, &mut outgoing[*out_used..]) {
                Ok(n) => {
                    *out_used += n;
                    return Ok(());
                }
                Err(EncryptError::InsufficientSize(e)) => {
                    let need = *out_used + e.required_size;
                    outgoing.resize(need, 0);
                }
                Err(EncryptError::EncryptExhausted) => {
                    return Err(NetError::Tls(rustls::Error::EncryptError));
                }
            }
        }
    }

    /// Drive the connection without blocking: send queued ciphertext,
    /// consume whatever the socket holds, decrypt into the plaintext buffer
    /// (see [`take_plain`](Self::take_plain)), and once established encrypt
    /// the front of `tx` (removing what was encrypted). With `close` set and
    /// `tx` empty, queues `close_notify`. Returns `true` on any progress.
    pub fn pump<D: NetDevice>(
        &mut self,
        s: &mut NetStack<D>,
        h: SocketHandle,
        tx: &mut Vec<u8>,
        close: bool,
    ) -> Result<bool, NetError> {
        let mut progress = false;
        loop {
            let mut moved = self.flush_nb(s, h)?;
            // Pull ciphertext.
            self.incoming_room()?;
            let sock = s.tcp(h);
            let mut eof = false;
            if sock.can_recv() {
                let n = sock
                    .recv_slice(&mut self.incoming[self.in_used..])
                    .map_err(|_| NetError::ConnectionReset)?;
                self.in_used += n;
                moved |= n > 0;
            } else if !sock.may_recv() {
                eof = true;
            }
            let mut idle = false;
            let UnbufferedStatus { mut discard, state } = self
                .conn
                .process_tls_records(&mut self.incoming[..self.in_used]);
            match state.map_err(NetError::Tls)? {
                ConnectionState::ReadTraffic(mut st) => {
                    while let Some(rec) = st.next_record() {
                        let AppDataRecord { discard: d, payload } = rec.map_err(NetError::Tls)?;
                        discard += d;
                        self.plain.extend_from_slice(payload);
                    }
                    moved = true;
                }
                ConnectionState::EncodeTlsData(mut st) => {
                    loop {
                        match st.encode(&mut self.outgoing[self.out_used..]) {
                            Ok(n) => {
                                self.out_used += n;
                                break;
                            }
                            Err(EncodeError::InsufficientSize(e)) => {
                                let need = self.out_used + e.required_size;
                                if self.outgoing.len() < need { self.outgoing.resize(need, 0); }
                            }
                            Err(EncodeError::AlreadyEncoded) => break,
                        }
                    }
                    moved = true;
                }
                ConnectionState::TransmitTlsData(st) => {
                    st.done();
                    moved = true;
                }
                ConnectionState::WriteTraffic(mut wt) => {
                    if !self.handshake_done {
                        self.handshake_done = true;
                        moved = true;
                    }
                    // Bound buffered ciphertext to four records.
                    let mut took = 0usize;
                    while took < tx.len() && self.out_used - self.out_sent < 4 * TLS_RECORD_MAX {
                        let end = tx.len().min(took + 16384);
                        Self::encrypt_into_out(&mut wt, &mut self.outgoing, &mut self.out_used, &tx[took..end])?;
                        took = end;
                    }
                    if took > 0 {
                        tx.drain(..took);
                        moved = true;
                    } else if close && tx.is_empty() && !self.close_notify_queued {
                        let need = self.out_used + 64;
                        if self.outgoing.len() < need { self.outgoing.resize(need, 0); }
                        let n = wt
                            .queue_close_notify(&mut self.outgoing[self.out_used..])
                            .map_err(|_| NetError::Tls(rustls::Error::EncryptError))?;
                        self.out_used += n;
                        self.close_notify_queued = true;
                        moved = true;
                    } else {
                        idle = true;
                    }
                }
                ConnectionState::PeerClosed | ConnectionState::Closed => {
                    if !self.peer_closed {
                        self.peer_closed = true;
                        moved = true;
                    }
                    idle = true;
                }
                _ => idle = true,
            }
            if discard > 0 {
                self.incoming.copy_within(discard..self.in_used, 0);
                self.in_used -= discard;
            }
            moved |= self.flush_nb(s, h)?;
            progress |= moved;
            if eof && idle {
                if !self.handshake_done {
                    return Err(NetError::ConnectionReset);
                }
                if !self.peer_closed {
                    // TCP EOF without `close_notify`.
                    self.peer_closed = true;
                    progress = true;
                }
                return Ok(progress);
            }
            if idle && !moved {
                return Ok(progress);
            }
        }
    }

    fn run<D: NetDevice>(
        &mut self,
        s: &mut NetStack<D>,
        h: SocketHandle,
        deadline: u64,
        goal: Goal<'_>,
    ) -> Result<(), NetError> {
        // Bytes of a `Goal::Write` payload already encrypted.
        let mut written = 0usize;
        loop {
            let mut need_input = false;
            let mut done = false;
            let mut transmit = false;
            let UnbufferedStatus { mut discard, state } = self
                .conn
                .process_tls_records(&mut self.incoming[..self.in_used]);
            match state.map_err(NetError::Tls)? {
                ConnectionState::ReadTraffic(mut st) => {
                    while let Some(rec) = st.next_record() {
                        let AppDataRecord {
                            discard: d,
                            payload,
                        } = rec.map_err(NetError::Tls)?;
                        discard += d;
                        if self.plain.len() + payload.len() > MAX_BODY_BYTES + MAX_HEADER_BYTES {
                            return Err(NetError::TooLarge);
                        }
                        self.plain.extend_from_slice(payload);
                    }
                    if matches!(goal, Goal::Read) {
                        done = true;
                    }
                }
                ConnectionState::EncodeTlsData(mut st) => loop {
                    match st.encode(&mut self.outgoing[self.out_used..]) {
                        Ok(n) => {
                            self.out_used += n;
                            break;
                        }
                        Err(EncodeError::InsufficientSize(e)) => {
                            let need = self.out_used + e.required_size;
                            self.outgoing.resize(need, 0);
                        }
                        Err(EncodeError::AlreadyEncoded) => break,
                    }
                },
                ConnectionState::TransmitTlsData(st) => {
                    st.done();
                    transmit = true;
                }
                ConnectionState::BlockedHandshake => need_input = true,
                ConnectionState::WriteTraffic(mut wt) => {
                    self.handshake_done = true;
                    match goal {
                        Goal::Handshake => done = true,
                        Goal::Read => need_input = true,
                        Goal::Write(data) => {
                            // Encrypt up to four records per TCP hand-off so the
                            // outgoing window stays bounded for large uploads.
                            while written < data.len() && self.out_used < 4 * TLS_RECORD_MAX {
                                let chunk = &data[written..data.len().min(written + 16384)];
                                Self::encrypt_into_out(&mut wt, &mut self.outgoing, &mut self.out_used, chunk)?;
                                written += chunk.len();
                            }
                            transmit = true;
                            done = written >= data.len();
                        }
                    }
                }
                ConnectionState::PeerClosed | ConnectionState::Closed => {
                    self.peer_closed = true;
                    done = true;
                }
                _ => need_input = true,
            }
            if discard > 0 {
                self.incoming.copy_within(discard..self.in_used, 0);
                self.in_used -= discard;
            }
            if transmit {
                self.flush_out(s, h, deadline)?;
            }
            if done {
                return Ok(());
            }
            if need_input {
                self.incoming_room()?;
                let n = s.tcp_recv_slice(h, &mut self.incoming[self.in_used..], deadline)?;
                if n == 0 {
                    if matches!(goal, Goal::Read) {
                        // TCP EOF without close_notify: surface what we have.
                        self.peer_closed = true;
                        return Ok(());
                    }
                    return Err(NetError::ConnectionReset);
                }
                self.in_used += n;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Transport + keep-alive pool
// ---------------------------------------------------------------------------

enum Transport {
    Plain,
    Tls(alloc::boxed::Box<TlsStream>),
}

struct Conn {
    handle: SocketHandle,
    transport: Transport,
}

impl Conn {
    fn write<D: NetDevice>(
        &mut self,
        s: &mut NetStack<D>,
        data: &[u8],
        deadline: u64,
    ) -> Result<(), NetError> {
        match &mut self.transport {
            Transport::Plain => s.tcp_send_all(self.handle, data, deadline),
            Transport::Tls(t) => t.write_all(s, self.handle, data, deadline),
        }
    }

    /// Append bytes to `out`; `Ok(0)` = EOF.
    fn read<D: NetDevice>(
        &mut self,
        s: &mut NetStack<D>,
        out: &mut Vec<u8>,
        deadline: u64,
    ) -> Result<usize, NetError> {
        match &mut self.transport {
            Transport::Plain => s.tcp_recv(self.handle, out, usize::MAX, deadline),
            Transport::Tls(t) => t.read(s, self.handle, out, deadline),
        }
    }

    /// `true` when an idle connection is still usable: established, no FIN
    /// and no unsolicited bytes (a late TLS 1.3 `NewSessionTicket` is
    /// absorbed; a `close_notify` or any plaintext disqualifies it).
    fn idle_usable<D: NetDevice>(&mut self, s: &mut NetStack<D>) -> bool {
        let h = self.handle;
        {
            let sock = s.tcp(h);
            if sock.state() != smoltcp::socket::tcp::State::Established || !sock.may_send() {
                return false;
            }
            if !sock.can_recv() {
                return sock.may_recv();
            }
        }
        match &mut self.transport {
            Transport::Plain => false,
            Transport::Tls(t) => {
                let mut none = Vec::new();
                t.pump(s, h, &mut none, false).is_ok()
                    && !t.peer_closed()
                    && t.plain.is_empty()
                    && s.tcp(h).may_recv()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolStats {
    /// Requests served on a pooled connection.
    pub reused: u64,
    /// New TCP connections opened by `fetch()`.
    pub opened: u64,
    /// One-shot retries after a reused connection failed before any
    /// response byte.
    pub retried: u64,
    /// Pooled connections dropped as closed, expired or evicted.
    pub discarded: u64,
    /// TLS handshakes that resumed a cached session / ran in full.
    pub tls_resumed: u64,
    pub tls_full: u64,
}

struct Pooled {
    https: bool,
    host: String,
    port: u16,
    idle_since_us: u64,
    conn: Conn,
}

/// Bounded idle HTTP/1.1 keep-alive connections, most recent last.
#[derive(Default)]
pub struct ConnPool {
    idle: Vec<Pooled>,
    pub stats: PoolStats,
}

impl ConnPool {
    pub const fn new() -> Self {
        Self {
            idle: Vec::new(),
            stats: PoolStats {
                reused: 0,
                opened: 0,
                retried: 0,
                discarded: 0,
                tls_resumed: 0,
                tls_full: 0,
            },
        }
    }

    /// Idle connections currently pooled.
    pub fn len(&self) -> usize {
        self.idle.len()
    }

    pub fn is_empty(&self) -> bool {
        self.idle.is_empty()
    }

    fn take<D: NetDevice>(&mut self, s: &mut NetStack<D>, https: bool, host: &str, port: u16) -> Option<Conn> {
        self.expire(s);
        while let Some(i) = self
            .idle
            .iter()
            .rposition(|p| p.https == https && p.port == port && p.host.eq_ignore_ascii_case(host))
        {
            let mut p = self.idle.remove(i);
            if p.conn.idle_usable(s) {
                return Some(p.conn);
            }
            self.stats.discarded += 1;
            s.tcp_release(p.conn.handle);
        }
        None
    }

    fn put<D: NetDevice>(&mut self, s: &mut NetStack<D>, https: bool, host: &str, port: u16, conn: Conn) {
        if self.idle.len() >= MAX_POOLED_CONNS {
            let old = self.idle.remove(0);
            self.stats.discarded += 1;
            s.tcp_release(old.conn.handle);
        }
        self.idle.push(Pooled {
            https,
            host: host.to_owned(),
            port,
            idle_since_us: s.now_us(),
            conn,
        });
    }

    /// Release connections idle for longer than [`POOL_IDLE_US`].
    pub fn expire<D: NetDevice>(&mut self, s: &mut NetStack<D>) {
        let now = s.now_us();
        let mut i = 0;
        while i < self.idle.len() {
            if now.saturating_sub(self.idle[i].idle_since_us) > POOL_IDLE_US {
                let p = self.idle.remove(i);
                self.stats.discarded += 1;
                s.tcp_release(p.conn.handle);
            } else {
                i += 1;
            }
        }
    }

    /// Release every pooled connection (snapshot restore, socket pressure).
    pub fn clear<D: NetDevice>(&mut self, s: &mut NetStack<D>) {
        for p in self.idle.drain(..) {
            self.stats.discarded += 1;
            s.tcp_release(p.conn.handle);
        }
    }

    /// Forget every pooled connection without touching the stack (its
    /// sockets were already reset).
    pub fn forget(&mut self) {
        self.idle.clear();
    }
}

// ---------------------------------------------------------------------------
// HTTP/1.1
// ---------------------------------------------------------------------------

pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    /// Header (name, value) pairs as given by `fetch()` (already validated).
    pub headers: &'a [(&'a str, &'a str)],
    pub body: Option<&'a [u8]>,
}

#[derive(Debug, Default)]
pub struct Response {
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Final URL after redirects.
    pub url: String,
    pub redirected: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FetchTimings {
    pub dns_us: u64,
    pub connect_us: u64,
    pub tls_us: u64,
    pub total_us: u64,
    /// Requests (including redirect hops) served on pooled connections.
    pub reused_conns: u32,
    /// A new TLS connection resumed a cached session.
    pub tls_resumed: bool,
}

/// Run one `fetch()` to completion (following redirects), reusing and
/// returning keep-alive connections through `pool`.
pub fn fetch<D: NetDevice>(
    s: &mut NetStack<D>,
    tls: Option<&TlsClient>,
    pool: &mut ConnPool,
    req: &Request<'_>,
    timeout_us: u64,
    timings: &mut FetchTimings,
) -> Result<Response, NetError> {
    let t0 = s.now_us();
    let deadline = t0.saturating_add(timeout_us);
    let mut url = req.url.to_owned();
    let mut method = req.method.to_owned();
    let mut body = req.body;
    let mut redirected = false;
    for _ in 0..=MAX_REDIRECTS {
        let mut resp = fetch_once(s, tls, pool, &method, &url, req.headers, body, deadline, timings)?;
        let location = matches!(resp.status, 301 | 302 | 303 | 307 | 308)
            .then(|| header(&resp.headers, "location").map(str::to_owned))
            .flatten();
        let Some(location) = location else {
            resp.url = url;
            resp.redirected = redirected;
            timings.total_us = s.now_us().saturating_sub(t0);
            return Ok(resp);
        };
        url = resolve_reference(&url, &location)?;
        redirected = true;
        // Fetch 4.4 HTTP-redirect fetch step 12.
        if resp.status == 303 && method != "HEAD"
            || matches!(resp.status, 301 | 302) && method == "POST"
        {
            method = "GET".to_owned();
            body = None;
        }
    }
    Err(NetError::Http("too many redirects"))
}

/// Resolve a `Location` value against the current URL (absolute,
/// scheme-relative, absolute-path, or relative-path forms).
pub fn resolve_reference(base: &str, location: &str) -> Result<String, NetError> {
    let location = location.trim();
    if location.contains("://") {
        Url::parse(location)?;
        return Ok(location.to_owned());
    }
    let b = Url::parse(base)?;
    let scheme = match b.scheme {
        Scheme::Http => "http",
        Scheme::Https => "https",
    };
    if let Some(rest) = location.strip_prefix("//") {
        let out = alloc::format!("{scheme}://{rest}");
        Url::parse(&out)?;
        return Ok(out);
    }
    let mut out = String::with_capacity(base.len() + location.len());
    let _ = write!(out, "{scheme}://{}", b.host);
    if b.explicit_port {
        let _ = write!(out, ":{}", b.port);
    }
    if location.starts_with('/') {
        out.push_str(location);
    } else if location.starts_with('?') {
        out.push_str(b.target.split('?').next().unwrap_or("/"));
        out.push_str(location);
    } else {
        let path = b.target.split('?').next().unwrap_or("/");
        let dir = &path[..path.rfind('/').map_or(0, |i| i + 1)];
        out.push_str(if dir.is_empty() { "/" } else { dir });
        out.push_str(location);
    }
    Ok(out)
}

pub fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Per-attempt failure: whether the whole request reached the socket and
/// whether any response byte arrived (retry eligibility).
struct Failure {
    err: NetError,
    wrote_all: bool,
    got_bytes: bool,
}

impl From<NetError> for Failure {
    fn from(err: NetError) -> Self {
        Self {
            err,
            wrote_all: false,
            got_bytes: false,
        }
    }
}

/// RFC 9110 9.2.2 idempotent methods (safe to replay on a fresh connection).
fn idempotent(method: &str) -> bool {
    matches!(method, "GET" | "HEAD" | "OPTIONS" | "TRACE" | "PUT" | "DELETE")
}

#[allow(clippy::too_many_arguments)]
fn fetch_once<D: NetDevice>(
    s: &mut NetStack<D>,
    tls: Option<&TlsClient>,
    pool: &mut ConnPool,
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    deadline: u64,
    timings: &mut FetchTimings,
) -> Result<Response, NetError> {
    let u = Url::parse(url)?;
    let https = u.scheme == Scheme::Https;
    let close_requested = headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("connection") && has_token(v, "close"));
    let mut retried = false;
    loop {
        let (mut conn, reused) = match pool.take(s, https, u.host, u.port) {
            Some(c) => {
                pool.stats.reused += 1;
                timings.reused_conns += 1;
                (c, true)
            }
            None => (open_conn(s, tls, pool, &u, deadline, timings)?, false),
        };
        match exchange(s, &mut conn, method, &u, headers, body, close_requested, deadline) {
            Ok((resp, reusable)) => {
                if reusable {
                    pool.put(s, https, u.host, u.port, conn);
                } else {
                    s.tcp_close(conn.handle, deadline.min(s.now_us() + 1_000_000));
                }
                return Ok(resp);
            }
            Err(f) => {
                s.tcp_release(conn.handle);
                if reused && !retried && !f.got_bytes && (!f.wrote_all || idempotent(method)) {
                    // The server most likely closed the idle connection.
                    retried = true;
                    pool.stats.retried += 1;
                    continue;
                }
                return Err(f.err);
            }
        }
    }
}

/// Connect (and handshake) a fresh connection for `u`.
fn open_conn<D: NetDevice>(
    s: &mut NetStack<D>,
    tls: Option<&TlsClient>,
    pool: &mut ConnPool,
    u: &Url<'_>,
    deadline: u64,
    timings: &mut FetchTimings,
) -> Result<Conn, NetError> {
    let client = if u.scheme == Scheme::Https {
        Some(tls.ok_or(NetError::UnsupportedScheme)?)
    } else {
        None
    };
    let t0 = s.now_us();
    let ip = s.resolve(u.host, deadline)?;
    let t1 = s.now_us();
    timings.dns_us += t1 - t0;
    let handle = match s.tcp_connect(ip, u.port, deadline) {
        Err(NetError::SocketLimit) if !pool.is_empty() => {
            // Idle keep-alive sockets yield to a new connection.
            pool.clear(s);
            s.tcp_connect(ip, u.port, deadline)?
        }
        r => r?,
    };
    pool.stats.opened += 1;
    let t2 = s.now_us();
    timings.connect_us += t2 - t1;
    let mut conn = Conn {
        handle,
        transport: Transport::Plain,
    };
    if let Some(client) = client {
        let r = TlsStream::new(client, u.host).and_then(|mut st| {
            st.handshake(s, handle, deadline)?;
            Ok(st)
        });
        match r {
            Ok(st) => {
                if st.resumed() {
                    pool.stats.tls_resumed += 1;
                    timings.tls_resumed = true;
                } else {
                    pool.stats.tls_full += 1;
                }
                conn.transport = Transport::Tls(alloc::boxed::Box::new(st));
                timings.tls_us += s.now_us() - t2;
            }
            Err(e) => {
                s.tcp_release(handle);
                return Err(e);
            }
        }
    }
    Ok(conn)
}

/// Send one request and read its response; `Ok((resp, reusable))`.
#[allow(clippy::too_many_arguments)]
fn exchange<D: NetDevice>(
    s: &mut NetStack<D>,
    conn: &mut Conn,
    method: &str,
    u: &Url<'_>,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    close_requested: bool,
    deadline: u64,
) -> Result<(Response, bool), Failure> {
    let head = encode_request_head(method, u, headers, body);
    if let Some(b) = body.filter(|b| !b.is_empty() && b.len() <= 16 << 10) {
        // Small bodies ride in the same segment / record as the head.
        let mut both = head;
        both.extend_from_slice(b);
        conn.write(s, &both, deadline)?;
    } else {
        conn.write(s, &head, deadline)?;
        if let Some(b) = body.filter(|b| !b.is_empty()) {
            conn.write(s, b, deadline)?;
        }
    }
    let mut got_bytes = false;
    let r = read_response(s, conn, method == "HEAD", deadline, &mut got_bytes);
    match r {
        Ok((resp, reusable)) => Ok((resp, reusable && !close_requested)),
        Err(err) => Err(Failure {
            err,
            wrote_all: true,
            got_bytes,
        }),
    }
}

/// `true` when the comma-separated header `value` lists `token`.
fn has_token(value: &str, token: &str) -> bool {
    value
        .split(',')
        .any(|t| t.trim().eq_ignore_ascii_case(token))
}

/// Serialize the request line and header block. HTTP/1.1 connections are
/// persistent by default, so `connection` is sent only as `close` when the
/// caller asked for it.
pub fn encode_request_head(
    method: &str,
    u: &Url<'_>,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Vec<u8> {
    let mut out = String::with_capacity(
        128 + headers
            .iter()
            .map(|(k, v)| k.len() + v.len() + 4)
            .sum::<usize>(),
    );
    let _ = write!(out, "{method} {} HTTP/1.1\r\n", u.target);
    let has = |name: &str| headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name));
    if !has("host") {
        if u.explicit_port {
            let _ = write!(out, "host: {}:{}\r\n", u.host, u.port);
        } else {
            let _ = write!(out, "host: {}\r\n", u.host);
        }
    }
    let mut close = false;
    for (k, v) in headers {
        // Connection management and framing are owned by this client.
        if k.eq_ignore_ascii_case("connection") {
            close |= has_token(v, "close");
            continue;
        }
        if ["content-length", "transfer-encoding", "keep-alive"]
            .iter()
            .any(|h| k.eq_ignore_ascii_case(h))
        {
            continue;
        }
        let _ = write!(out, "{k}: {v}\r\n");
    }
    if !has("accept") {
        out.push_str("accept: */*\r\n");
    }
    if !has("user-agent") {
        out.push_str("user-agent: offscript-unikernel\r\n");
    }
    match body {
        Some(b) => {
            let _ = write!(out, "content-length: {}\r\n", b.len());
        }
        None if matches!(method, "POST" | "PUT" | "PATCH") => out.push_str("content-length: 0\r\n"),
        None => {}
    }
    if close {
        out.push_str("connection: close\r\n");
    }
    out.push_str("\r\n");
    out.into_bytes()
}

/// Read one response; `Ok((resp, reusable))` where `reusable` means the
/// connection may carry another request (HTTP/1.1, no `connection: close`,
/// self-delimited body read exactly, nothing left over).
fn read_response<D: NetDevice>(
    s: &mut NetStack<D>,
    conn: &mut Conn,
    head_request: bool,
    deadline: u64,
    got_bytes: &mut bool,
) -> Result<(Response, bool), NetError> {
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    loop {
        // Header block (skipping 1xx interim responses).
        let head_end = loop {
            if let Some(i) = find_head_end(&buf) {
                break i;
            }
            if buf.len() > MAX_HEADER_BYTES {
                return Err(NetError::TooLarge);
            }
            if conn.read(s, &mut buf, deadline)? == 0 {
                return Err(NetError::Http("connection closed before response head"));
            }
            *got_bytes = true;
        };
        *got_bytes = true;
        let http11 = buf.starts_with(b"HTTP/1.1");
        let mut resp = parse_response_head(&buf[..head_end])?;
        buf.drain(..head_end);
        if (100..200).contains(&resp.status) {
            continue;
        }
        let mut reusable = http11
            && !header(&resp.headers, "connection").is_some_and(|v| has_token(v, "close"));
        let no_body = head_request || matches!(resp.status, 204 | 304);
        let chunked = header(&resp.headers, "transfer-encoding").is_some_and(|te| has_token(te, "chunked"));
        let length = header(&resp.headers, "content-length")
            .map(|v| {
                v.trim()
                    .parse::<usize>()
                    .map_err(|_| NetError::Http("bad content-length"))
            })
            .transpose()?;
        if no_body {
            reusable &= buf.is_empty();
        } else if chunked {
            let mut dec = ChunkedDecoder::default();
            let mut pos = 0;
            loop {
                match dec.feed(&buf[pos..], &mut resp.body)? {
                    (n, true) => {
                        reusable &= pos + n == buf.len();
                        break;
                    }
                    (n, false) => pos += n,
                }
                if resp.body.len() > MAX_BODY_BYTES {
                    return Err(NetError::TooLarge);
                }
                buf.drain(..pos);
                pos = 0;
                if conn.read(s, &mut buf, deadline)? == 0 {
                    return Err(NetError::Http("truncated chunked body"));
                }
            }
        } else if let Some(len) = length {
            if len > MAX_BODY_BYTES {
                return Err(NetError::TooLarge);
            }
            resp.body = buf;
            resp.body.reserve(len.saturating_sub(resp.body.len()));
            while resp.body.len() < len {
                if conn.read(s, &mut resp.body, deadline)? == 0 {
                    return Err(NetError::Http("truncated body"));
                }
            }
            reusable &= resp.body.len() == len;
            resp.body.truncate(len);
        } else {
            reusable = false;
            resp.body = buf;
            while conn.read(s, &mut resp.body, deadline)? != 0 {
                if resp.body.len() > MAX_BODY_BYTES {
                    return Err(NetError::TooLarge);
                }
            }
        }
        if let Transport::Tls(t) = &conn.transport {
            reusable &= !t.peer_closed() && t.plain.is_empty();
        }
        return Ok((resp, reusable));
    }
}

/// Index one past the `\r\n\r\n` (or bare `\n\n`) ending the head.
pub fn find_head_end(buf: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i < buf.len() {
        if buf[i] == b'\n' {
            if buf.get(i + 1) == Some(&b'\n') {
                return Some(i + 2);
            }
            if buf.get(i + 1) == Some(&b'\r') && buf.get(i + 2) == Some(&b'\n') {
                return Some(i + 3);
            }
        }
        i += 1;
    }
    None
}

/// Iterate the non-empty lines of a head block (CRLF or LF).
pub fn head_lines(head: &[u8]) -> impl Iterator<Item = &[u8]> {
    head.split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .filter(|l| !l.is_empty())
}

/// Parse `name: value` (trimmed; `None` for malformed lines).
pub fn parse_header_line(line: &[u8]) -> Option<(&str, &str)> {
    let colon = line.iter().position(|&b| b == b':')?;
    let name = core::str::from_utf8(&line[..colon]).ok()?.trim();
    if name.is_empty() || name.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return None;
    }
    let value = core::str::from_utf8(&line[colon + 1..])
        .ok()?
        .trim_matches([' ', '\t']);
    Some((name, value))
}

pub fn parse_response_head(head: &[u8]) -> Result<Response, NetError> {
    let mut lines = head_lines(head);
    let status_line = lines.next().ok_or(NetError::Http("empty response"))?;
    let status_line =
        core::str::from_utf8(status_line).map_err(|_| NetError::Http("bad status line"))?;
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().unwrap_or("");
    if !version.starts_with("HTTP/1.") {
        return Err(NetError::Http("not an HTTP/1.x response"));
    }
    let status: u16 = parts
        .next()
        .and_then(|c| c.parse().ok())
        .filter(|c| (100..=999).contains(c))
        .ok_or(NetError::Http("bad status code"))?;
    let status_text = parts.next().unwrap_or("").trim().to_owned();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = parse_header_line(line) {
            headers.push((k.to_ascii_lowercase(), v.to_owned()));
        }
    }
    Ok(Response {
        status,
        status_text,
        headers,
        ..Default::default()
    })
}

/// Incremental `transfer-encoding: chunked` decoder.
#[derive(Default)]
pub struct ChunkedDecoder {
    /// Bytes left in the current chunk's data.
    remaining: usize,
    state: ChunkState,
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum ChunkState {
    #[default]
    Size,
    Data,
    DataEnd,
    Trailer,
    Done,
}

impl ChunkedDecoder {
    /// Consume from `input`, appending decoded data to `out`. Returns the
    /// bytes consumed and whether the terminating chunk + trailers ended.
    pub fn feed(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<(usize, bool), NetError> {
        let mut pos = 0;
        loop {
            match self.state {
                ChunkState::Done => return Ok((pos, true)),
                ChunkState::Size => {
                    let Some(nl) = input[pos..].iter().position(|&b| b == b'\n') else {
                        if input.len() - pos > 1024 {
                            return Err(NetError::Http("chunk size line too long"));
                        }
                        return Ok((pos, false));
                    };
                    let line = &input[pos..pos + nl];
                    let line = line.strip_suffix(b"\r").unwrap_or(line);
                    let hex = line.split(|&b| b == b';').next().unwrap_or(b"");
                    let hex = core::str::from_utf8(hex)
                        .map_err(|_| NetError::Http("bad chunk size"))?
                        .trim();
                    let size = usize::from_str_radix(hex, 16)
                        .map_err(|_| NetError::Http("bad chunk size"))?;
                    if size > MAX_BODY_BYTES {
                        return Err(NetError::TooLarge);
                    }
                    pos += nl + 1;
                    self.remaining = size;
                    self.state = if size == 0 {
                        ChunkState::Trailer
                    } else {
                        ChunkState::Data
                    };
                }
                ChunkState::Data => {
                    let n = self.remaining.min(input.len() - pos);
                    out.extend_from_slice(&input[pos..pos + n]);
                    pos += n;
                    self.remaining -= n;
                    if self.remaining > 0 {
                        return Ok((pos, false));
                    }
                    self.state = ChunkState::DataEnd;
                }
                ChunkState::DataEnd => {
                    let Some(nl) = input[pos..].iter().position(|&b| b == b'\n') else {
                        return Ok((pos, false));
                    };
                    if nl > 1 {
                        return Err(NetError::Http("missing CRLF after chunk"));
                    }
                    pos += nl + 1;
                    self.state = ChunkState::Size;
                }
                ChunkState::Trailer => {
                    let Some(nl) = input[pos..].iter().position(|&b| b == b'\n') else {
                        return Ok((pos, false));
                    };
                    let empty = nl == 0 || (nl == 1 && input[pos] == b'\r');
                    pos += nl + 1;
                    if empty {
                        self.state = ChunkState::Done;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_urls() {
        let u = Url::parse("https://secure.test.local/secret?x=1#frag").unwrap();
        assert_eq!(u.scheme, Scheme::Https);
        assert_eq!(u.host, "secure.test.local");
        assert_eq!(u.port, 443);
        assert!(!u.explicit_port);
        assert_eq!(u.target, "/secret?x=1");
        let u = Url::parse("http://10.0.2.2:8080").unwrap();
        assert_eq!(
            (u.host, u.port, u.explicit_port, u.target),
            ("10.0.2.2", 8080, true, "/")
        );
        let u = Url::parse("http://user:pw@h:80?q").unwrap();
        assert_eq!(
            (u.host, u.port, u.explicit_port, u.target),
            ("h", 80, false, "?q")
        );
        assert!(matches!(
            Url::parse("ftp://x/"),
            Err(NetError::UnsupportedScheme)
        ));
        assert!(matches!(
            Url::parse("http://[::1]/"),
            Err(NetError::InvalidUrl)
        ));
    }

    #[test]
    fn resolves_redirect_locations() {
        let base = "http://a.test:8080/dir/page?q=1";
        assert_eq!(
            resolve_reference(base, "https://b.test/x").unwrap(),
            "https://b.test/x"
        );
        assert_eq!(
            resolve_reference(base, "//c.test/y").unwrap(),
            "http://c.test/y"
        );
        assert_eq!(
            resolve_reference(base, "/abs").unwrap(),
            "http://a.test:8080/abs"
        );
        assert_eq!(
            resolve_reference(base, "rel").unwrap(),
            "http://a.test:8080/dir/rel"
        );
        assert_eq!(
            resolve_reference(base, "?z").unwrap(),
            "http://a.test:8080/dir/page?z"
        );
    }

    #[test]
    fn encodes_request_head() {
        let u = Url::parse("http://api.test.local:81/items?a=b").unwrap();
        let head = encode_request_head(
            "POST",
            &u,
            &[
                ("content-type", "application/json"),
                ("connection", "keep-alive"),
            ],
            Some(b"{}"),
        );
        let text = core::str::from_utf8(&head).unwrap();
        assert_eq!(
            text,
            "POST /items?a=b HTTP/1.1\r\nhost: api.test.local:81\r\ncontent-type: application/json\r\n\
             accept: */*\r\nuser-agent: offscript-unikernel\r\ncontent-length: 2\r\n\r\n"
        );
    }

    #[test]
    fn parses_response_heads() {
        let head = b"HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nX-Multi:  a b \r\n\r\n";
        let end = find_head_end(head).unwrap();
        assert_eq!(end, head.len());
        let r = parse_response_head(&head[..end]).unwrap();
        assert_eq!(r.status, 404);
        assert_eq!(r.status_text, "Not Found");
        assert_eq!(
            r.headers,
            alloc::vec![
                ("content-type".to_owned(), "text/plain".to_owned()),
                ("x-multi".to_owned(), "a b".to_owned()),
            ]
        );
        assert!(parse_response_head(b"SSH-2.0\r\n\r\n").is_err());
    }

    #[test]
    fn decodes_chunked_bodies_incrementally() {
        let wire = b"4\r\nWiki\r\n5;ext=1\r\npedia\r\nE\r\n in\r\n\r\nchunks.\r\n0\r\nTrailer: x\r\n\r\nNEXT";
        // Feed one byte at a time to exercise every resumption point.
        let mut dec = ChunkedDecoder::default();
        let mut out = Vec::new();
        let mut pending: Vec<u8> = Vec::new();
        let mut done_at = None;
        for (i, &b) in wire.iter().enumerate() {
            pending.push(b);
            let (n, done) = dec.feed(&pending, &mut out).unwrap();
            pending.drain(..n);
            if done {
                done_at = Some(i + 1);
                break;
            }
        }
        assert_eq!(out, b"Wikipedia in\r\n\r\nchunks.");
        assert_eq!(done_at, Some(wire.len() - 4));
        // Whole-buffer feed reports the exact consumed length.
        let mut dec = ChunkedDecoder::default();
        let mut out = Vec::new();
        let (n, done) = dec.feed(wire, &mut out).unwrap();
        assert!(done);
        assert_eq!(&wire[n..], b"NEXT");
        assert!(
            ChunkedDecoder::default()
                .feed(b"zz\r\n", &mut Vec::new())
                .is_err()
        );
    }
}
