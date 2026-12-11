//! Ring-0 HTTP/1.1 client (`http://` and `https://`) over the `smoltcp`
//! stack, with TLS through `rustls`' `UnbufferedClientConnection` and the
//! hardware [`crate::tls_provider`].
//!
//! One request per connection (`connection: close`), redirects followed
//! (up to [`MAX_REDIRECTS`]), header block bounded at [`MAX_HEADER_BYTES`],
//! body at [`MAX_BODY_BYTES`] (`content-length`, `transfer-encoding:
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

pub const MAX_HEADER_BYTES: usize = 64 << 10;
pub const MAX_BODY_BYTES: usize = 8 << 20;
pub const MAX_REDIRECTS: usize = 20;
/// Default per-fetch deadline.
pub const DEFAULT_TIMEOUT_US: u64 = 30_000_000;
/// Largest TLS record we buffer from the wire (RFC 8446 5.2 + header).
const TLS_RECORD_MAX: usize = 5 + 16384 + 256;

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
/// trust anchors, the Ring-0 hardware provider, TLS 1.3 + 1.2, ALPN
/// `http/1.1`, no session resumption (no shared session store in Ring 0).
pub struct TlsClient {
    config: Arc<ClientConfig>,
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
        config.alpn_protocols = alloc::vec![b"http/1.1".to_vec()];
        config.resumption = rustls::client::Resumption::disabled();
        Ok(Self {
            config: Arc::new(config),
            extra_anchors: extra,
        })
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
/// window, and decrypted application data awaiting the HTTP parser.
pub struct TlsStream {
    conn: UnbufferedClientConnection,
    incoming: Vec<u8>,
    in_used: usize,
    outgoing: Vec<u8>,
    out_used: usize,
    plain: Vec<u8>,
    peer_closed: bool,
}

impl TlsStream {
    pub fn new(client: &TlsClient, host: &str) -> Result<Self, NetError> {
        let name = ServerName::try_from(host.to_owned()).map_err(|_| NetError::InvalidUrl)?;
        let conn = UnbufferedClientConnection::new(client.config(), name).map_err(NetError::Tls)?;
        Ok(Self {
            conn,
            incoming: alloc::vec![0u8; TLS_RECORD_MAX],
            in_used: 0,
            outgoing: alloc::vec![0u8; TLS_RECORD_MAX],
            out_used: 0,
            plain: Vec::new(),
            peer_closed: false,
        })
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
        let n = self.plain.len();
        out.extend_from_slice(&self.plain);
        self.plain.clear();
        Ok(n)
    }

    fn flush_out<D: NetDevice>(
        &mut self,
        s: &mut NetStack<D>,
        h: SocketHandle,
        deadline: u64,
    ) -> Result<(), NetError> {
        if self.out_used > 0 {
            s.tcp_send_all(h, &self.outgoing[..self.out_used], deadline)?;
            self.out_used = 0;
        }
        Ok(())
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
                ConnectionState::WriteTraffic(mut wt) => match goal {
                    Goal::Handshake => done = true,
                    Goal::Read => need_input = true,
                    Goal::Write(data) => {
                        // Encrypt up to four records per TCP hand-off so the
                        // outgoing window stays bounded for large uploads.
                        while written < data.len() && self.out_used < 4 * TLS_RECORD_MAX {
                            let chunk = &data[written..data.len().min(written + 16384)];
                            loop {
                                match wt.encrypt(chunk, &mut self.outgoing[self.out_used..]) {
                                    Ok(n) => {
                                        self.out_used += n;
                                        break;
                                    }
                                    Err(EncryptError::InsufficientSize(e)) => {
                                        let need = self.out_used + e.required_size;
                                        self.outgoing.resize(need, 0);
                                    }
                                    Err(EncryptError::EncryptExhausted) => {
                                        return Err(NetError::Tls(rustls::Error::EncryptError));
                                    }
                                }
                            }
                            written += chunk.len();
                        }
                        transmit = true;
                        done = written >= data.len();
                    }
                },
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
                if self.in_used == self.incoming.len() {
                    if self.incoming.len() >= 2 * TLS_RECORD_MAX {
                        return Err(NetError::Tls(rustls::Error::General(
                            "TLS record overflow".to_string(),
                        )));
                    }
                    let grow = self.incoming.len() + TLS_RECORD_MAX;
                    self.incoming.resize(grow, 0);
                }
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
// Transport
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
}

/// Run one `fetch()` to completion (following redirects).
pub fn fetch<D: NetDevice>(
    s: &mut NetStack<D>,
    tls: Option<&TlsClient>,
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
        let mut resp = fetch_once(s, tls, &method, &url, req.headers, body, deadline, timings)?;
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

#[allow(clippy::too_many_arguments)]
fn fetch_once<D: NetDevice>(
    s: &mut NetStack<D>,
    tls: Option<&TlsClient>,
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    deadline: u64,
    timings: &mut FetchTimings,
) -> Result<Response, NetError> {
    let u = Url::parse(url)?;
    let t0 = s.now_us();
    let ip = s.resolve(u.host, deadline)?;
    let t1 = s.now_us();
    timings.dns_us += t1 - t0;
    let handle = s.tcp_connect(ip, u.port, deadline)?;
    let t2 = s.now_us();
    timings.connect_us += t2 - t1;
    let mut conn = Conn {
        handle,
        transport: Transport::Plain,
    };
    let result = (|| {
        if u.scheme == Scheme::Https {
            let client = tls.ok_or(NetError::UnsupportedScheme)?;
            let mut stream = alloc::boxed::Box::new(TlsStream::new(client, u.host)?);
            stream.handshake(s, handle, deadline)?;
            conn.transport = Transport::Tls(stream);
            timings.tls_us += s.now_us() - t2;
        }
        let head = encode_request_head(method, &u, headers, body);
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
        read_response(s, &mut conn, method == "HEAD", deadline)
    })();
    match &result {
        Ok(_) => s.tcp_close(handle, deadline.min(s.now_us() + 1_000_000)),
        Err(_) => s.tcp_release(handle),
    }
    result
}

/// Serialize the request line and header block.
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
    for (k, v) in headers {
        // Connection management and framing are owned by this client.
        if [
            "connection",
            "content-length",
            "transfer-encoding",
            "keep-alive",
        ]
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
    out.push_str("connection: close\r\n\r\n");
    out.into_bytes()
}

fn read_response<D: NetDevice>(
    s: &mut NetStack<D>,
    conn: &mut Conn,
    head_request: bool,
    deadline: u64,
) -> Result<Response, NetError> {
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
        };
        let mut resp = parse_response_head(&buf[..head_end])?;
        buf.drain(..head_end);
        if (100..200).contains(&resp.status) {
            continue;
        }
        let no_body = head_request || matches!(resp.status, 204 | 304);
        let chunked = header(&resp.headers, "transfer-encoding").is_some_and(|te| {
            te.split(',')
                .any(|t| t.trim().eq_ignore_ascii_case("chunked"))
        });
        let length = header(&resp.headers, "content-length")
            .map(|v| {
                v.trim()
                    .parse::<usize>()
                    .map_err(|_| NetError::Http("bad content-length"))
            })
            .transpose()?;
        if no_body {
        } else if chunked {
            let mut dec = ChunkedDecoder::default();
            let mut pos = 0;
            loop {
                match dec.feed(&buf[pos..], &mut resp.body)? {
                    (n, true) => {
                        let _ = n;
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
            resp.body.truncate(len);
        } else {
            resp.body = buf;
            while conn.read(s, &mut resp.body, deadline)? != 0 {
                if resp.body.len() > MAX_BODY_BYTES {
                    return Err(NetError::TooLarge);
                }
            }
        }
        return Ok(resp);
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
             accept: */*\r\nuser-agent: offscript-unikernel\r\ncontent-length: 2\r\nconnection: close\r\n\r\n"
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
