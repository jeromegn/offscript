//! Ring-0 inbound HTTP/1.1 server for `serve()`.
//!
//! Requests are parsed off `smoltcp` TCP sockets (keep-alive and pipelining,
//! `content-length` or `chunked` bodies) straight into the flat request
//! framing the guest's JS HTTP bridge already consumes
//! (`docs/unikernel-http-bridge.md`):
//!
//! - ingress: `E` + `METHOD\tURL\n` + `name\tvalue\n`* + `\n` + body;
//! - egress (the bridge's reply): `STATUS\n` + `name\tvalue\n`* + `\n` + body,
//!   which [`HttpServer::respond`] turns into an HTTP/1.1 response with an
//!   exact `content-length`.
//!
//! The caller owns one reusable ingress buffer, so a request costs no
//! per-request allocation beyond what the bridge itself needs.

use alloc::vec::Vec;
use core::fmt::Write as _;

use smoltcp::iface::SocketHandle;
use smoltcp::socket::tcp;

use crate::http_client::{ChunkedDecoder, find_head_end, head_lines, parse_header_line};
use crate::stack::{NetDevice, NetError, NetStack};

pub const MAX_REQUEST_HEAD: usize = 64 << 10;
pub const MAX_REQUEST_BODY: usize = 8 << 20;
/// Listening sockets kept armed (each becomes a connection on SYN).
pub const DEFAULT_BACKLOG: usize = 2;
/// Concurrent connections (each holds 128 KiB of socket buffers).
pub const DEFAULT_MAX_CONNS: usize = 8;
/// Retained per-connection buffer capacity after a large message.
const RETAIN_BUF: usize = 16 << 10;

/// Handle of a request awaiting [`HttpServer::respond`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestToken {
    handle: SocketHandle,
    keep_alive: bool,
    head: bool,
}

struct ServerConn {
    handle: SocketHandle,
    buf: Vec<u8>,
    out: Vec<u8>,
    out_pos: usize,
    close_after_flush: bool,
    busy: bool,
    closing: bool,
    /// Counted in `ServerStats::accepted` (left `Listen`).
    accepted: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ServerStats {
    pub accepted: u64,
    pub requests: u64,
    pub bad_requests: u64,
    pub closed: u64,
}

pub struct HttpServer {
    port: u16,
    conns: Vec<ServerConn>,
    backlog: usize,
    max_conns: usize,
    next: usize,
    pub stats: ServerStats,
}

/// A fully received request, located inside a connection buffer.
struct Parsed {
    consumed: usize,
    keep_alive: bool,
    head: bool,
}

impl HttpServer {
    pub fn new<D: NetDevice>(s: &mut NetStack<D>, port: u16) -> Result<Self, NetError> {
        let mut srv = Self {
            port,
            conns: Vec::new(),
            backlog: DEFAULT_BACKLOG,
            max_conns: DEFAULT_MAX_CONNS,
            next: 0,
            stats: ServerStats::default(),
        };
        srv.arm_listeners(s)?;
        Ok(srv)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    fn arm_listeners<D: NetDevice>(&mut self, s: &mut NetStack<D>) -> Result<(), NetError> {
        let listening = self
            .conns
            .iter()
            .filter(|c| s.tcp(c.handle).state() == tcp::State::Listen)
            .count();
        for _ in listening..self.backlog {
            if self.conns.len() >= self.max_conns {
                break;
            }
            let h = s.tcp_acquire()?;
            let sock = s.tcp(h);
            sock.set_nagle_enabled(false);
            if sock.listen(self.port).is_err() {
                s.tcp_release(h);
                return Err(NetError::SocketLimit);
            }
            self.conns.push(ServerConn {
                handle: h,
                buf: Vec::new(),
                out: Vec::new(),
                out_pos: 0,
                close_after_flush: false,
                busy: false,
                closing: false,
                accepted: false,
            });
        }
        Ok(())
    }

    /// `true` while any response bytes are still queued.
    pub fn has_pending_output(&self) -> bool {
        self.conns.iter().any(|c| c.out_pos < c.out.len())
    }

    /// Service sockets after a stack poll and return the next complete
    /// request, encoded into `ingress` (cleared first).
    pub fn poll_request<D: NetDevice>(
        &mut self,
        s: &mut NetStack<D>,
        ingress: &mut Vec<u8>,
    ) -> Option<RequestToken> {
        self.flush(s);
        self.reap(s);
        let _ = self.arm_listeners(s);
        let n = self.conns.len();
        for k in 0..n {
            let i = (self.next + k) % n;
            if let Some(tok) = self.try_conn(s, i, ingress) {
                self.next = (i + 1) % n.max(1);
                return Some(tok);
            }
        }
        None
    }

    fn try_conn<D: NetDevice>(
        &mut self,
        s: &mut NetStack<D>,
        i: usize,
        ingress: &mut Vec<u8>,
    ) -> Option<RequestToken> {
        let port = self.port;
        let c = &mut self.conns[i];
        let sock = s.tcp(c.handle);
        if matches!(sock.state(), tcp::State::Listen | tcp::State::SynReceived) || c.closing {
            return None;
        }
        if !c.accepted {
            c.accepted = true;
            self.stats.accepted += 1;
        }
        while sock.can_recv() && c.buf.len() <= MAX_REQUEST_HEAD + MAX_REQUEST_BODY {
            let _ = sock.recv(|b| {
                c.buf.extend_from_slice(b);
                (b.len(), ())
            });
        }
        if c.busy || c.buf.is_empty() {
            return None;
        }
        match parse_request(&c.buf, port, ingress) {
            Ok(Some(p)) => {
                c.buf.drain(..p.consumed);
                if c.buf.capacity() > RETAIN_BUF && c.buf.len() < RETAIN_BUF {
                    c.buf.shrink_to(RETAIN_BUF);
                }
                c.busy = true;
                self.stats.requests += 1;
                Some(RequestToken {
                    handle: c.handle,
                    keep_alive: p.keep_alive,
                    head: p.head,
                })
            }
            Ok(None) => {
                // A partial request the peer will never finish (it sent FIN).
                if sock.state() == tcp::State::CloseWait && !sock.can_recv() {
                    c.buf.clear();
                }
                None
            }
            Err(status) => {
                self.stats.bad_requests += 1;
                c.buf.clear();
                c.out.clear();
                c.out_pos = 0;
                let reason = reason_phrase(status);
                let _ = write!(
                    Utf8Vec(&mut c.out),
                    "HTTP/1.1 {status} {reason}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                );
                c.close_after_flush = true;
                None
            }
        }
    }

    /// Serialize the bridge's flat reply (`STATUS\n` + `name\tvalue\n`* +
    /// `\n` + body) as the HTTP/1.1 response to `tok`.
    pub fn respond<D: NetDevice>(&mut self, s: &mut NetStack<D>, tok: RequestToken, egress: &[u8]) {
        let Some(c) = self.conns.iter_mut().find(|c| c.handle == tok.handle) else {
            return;
        };
        c.busy = false;
        encode_response(egress, tok.keep_alive, tok.head, &mut c.out);
        if !tok.keep_alive {
            c.close_after_flush = true;
        }
        self.flush(s);
    }

    /// Push queued response bytes; close connections that asked for it.
    pub fn flush<D: NetDevice>(&mut self, s: &mut NetStack<D>) {
        for c in &mut self.conns {
            let sock = s.tcp(c.handle);
            while c.out_pos < c.out.len() && sock.can_send() {
                match sock.send_slice(&c.out[c.out_pos..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => c.out_pos += n,
                }
            }
            if c.out_pos >= c.out.len() && !c.out.is_empty() {
                c.out.clear();
                c.out_pos = 0;
                if c.out.capacity() > RETAIN_BUF {
                    c.out.shrink_to(RETAIN_BUF);
                }
            }
            if c.close_after_flush && c.out.is_empty() && !c.closing {
                sock.close();
                c.closing = true;
            }
        }
        s.poll();
    }

    fn reap<D: NetDevice>(&mut self, s: &mut NetStack<D>) {
        let mut i = 0;
        while i < self.conns.len() {
            let c = &mut self.conns[i];
            let sock = s.tcp(c.handle);
            let state = sock.state();
            // Peer half-closed with nothing left to read or answer: finish
            // our side.
            if !c.closing
                && !c.busy
                && state == tcp::State::CloseWait
                && c.out.is_empty()
                && c.buf.is_empty()
                && !sock.can_recv()
            {
                sock.close();
                c.closing = true;
            }
            // After our FIN, release once every response byte is
            // acknowledged (an abort can then no longer discard data).
            let dead = matches!(state, tcp::State::Closed | tcp::State::TimeWait)
                || (c.closing
                    && matches!(state, tcp::State::FinWait2 | tcp::State::LastAck)
                    && sock.send_queue() == 0
                    && !c.busy);
            if dead && !c.busy {
                let h = c.handle;
                self.conns.swap_remove(i);
                self.stats.closed += 1;
                s.tcp_release(h);
                continue;
            }
            i += 1;
        }
    }
}

/// `core::fmt::Write` over a byte vector.
struct Utf8Vec<'a>(&'a mut Vec<u8>);

impl core::fmt::Write for Utf8Vec<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

/// Parse one request at the front of `buf` into the bridge ingress framing.
/// `Ok(None)` = incomplete; `Err(status)` = reject with `status`.
fn parse_request(buf: &[u8], port: u16, ingress: &mut Vec<u8>) -> Result<Option<Parsed>, u16> {
    // Tolerate stray CRLFs between pipelined requests (RFC 9112 2.2).
    let lead = buf
        .iter()
        .take_while(|&&b| b == b'\r' || b == b'\n')
        .count();
    let buf = &buf[lead..];
    let Some(head_end) = find_head_end(buf) else {
        return if buf.len() > MAX_REQUEST_HEAD {
            Err(431)
        } else {
            Ok(None)
        };
    };
    let head = &buf[..head_end];
    let mut lines = head_lines(head);
    let line = lines.next().ok_or(400u16)?;
    let line = core::str::from_utf8(line).map_err(|_| 400u16)?;
    let mut parts = line.split(' ');
    let (method, target, version) = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(m), Some(t), Some(v), None) if !m.is_empty() && !t.is_empty() => (m, t, v),
        _ => return Err(400),
    };
    let http11 = match version {
        "HTTP/1.1" => true,
        "HTTP/1.0" => false,
        _ => return Err(505),
    };
    if !method
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
    {
        return Err(400);
    }

    let mut host: Option<&str> = None;
    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    let mut keep_alive = http11;
    let header_lines: Vec<(&str, &str)> = lines.filter_map(parse_header_line).collect();
    for &(k, v) in &header_lines {
        if k.eq_ignore_ascii_case("host") {
            host = Some(v);
        } else if k.eq_ignore_ascii_case("content-length") {
            let n: usize = v.parse().map_err(|_| 400u16)?;
            if content_length.is_some_and(|c| c != n) {
                return Err(400);
            }
            content_length = Some(n);
        } else if k.eq_ignore_ascii_case("transfer-encoding") {
            chunked = v
                .split(',')
                .any(|t| t.trim().eq_ignore_ascii_case("chunked"));
            if !chunked {
                return Err(501);
            }
        } else if k.eq_ignore_ascii_case("connection") {
            for t in v.split(',') {
                let t = t.trim();
                if t.eq_ignore_ascii_case("close") {
                    keep_alive = false;
                } else if t.eq_ignore_ascii_case("keep-alive") {
                    keep_alive = true;
                }
            }
        }
    }
    if http11 && host.is_none() {
        return Err(400);
    }

    // Body.
    let rest = &buf[head_end..];
    let mut body_owned: Vec<u8> = Vec::new();
    let (body, body_wire_len): (&[u8], usize) = if chunked {
        let mut dec = ChunkedDecoder::default();
        match dec.feed(rest, &mut body_owned) {
            Ok((n, true)) => (&[][..], n),
            Ok((_, false)) => {
                return if body_owned.len() > MAX_REQUEST_BODY {
                    Err(413)
                } else {
                    Ok(None)
                };
            }
            Err(_) => return Err(400),
        }
    } else {
        let n = content_length.unwrap_or(0);
        if n > MAX_REQUEST_BODY {
            return Err(413);
        }
        if rest.len() < n {
            return Ok(None);
        }
        (&rest[..n], n)
    };
    let body: &[u8] = if chunked { &body_owned } else { body };

    // Ingress framing.
    ingress.clear();
    ingress.reserve(32 + head.len() + body.len());
    ingress.push(b'E');
    ingress.extend_from_slice(method.as_bytes());
    ingress.push(b'\t');
    if target.starts_with("http://") || target.starts_with("https://") {
        ingress.extend_from_slice(target.as_bytes());
    } else {
        ingress.extend_from_slice(b"http://");
        match host {
            Some(h) if !h.is_empty() => ingress.extend_from_slice(h.as_bytes()),
            _ => {
                let _ = write!(Utf8Vec(ingress), "localhost:{port}");
            }
        }
        if !target.starts_with('/') && target != "*" {
            ingress.push(b'/');
        }
        if target != "*" {
            ingress.extend_from_slice(target.as_bytes());
        }
    }
    ingress.push(b'\n');
    for &(k, v) in &header_lines {
        ingress.extend_from_slice(k.as_bytes());
        ingress.push(b'\t');
        ingress.extend_from_slice(v.as_bytes());
        ingress.push(b'\n');
    }
    ingress.push(b'\n');
    ingress.extend_from_slice(body);
    Ok(Some(Parsed {
        consumed: lead + head_end + body_wire_len,
        keep_alive,
        head: method == "HEAD",
    }))
}

/// Turn the bridge egress into HTTP/1.1 bytes appended to `out`.
fn encode_response(egress: &[u8], keep_alive: bool, head: bool, out: &mut Vec<u8>) {
    let mut status = 200u16;
    let mut headers: &[u8] = b"";
    let mut body = egress;
    let mut plain_fallback = true;
    if let Some(nl) = egress.iter().position(|&b| b == b'\n') {
        if let Some(code) = core::str::from_utf8(&egress[..nl])
            .ok()
            .and_then(|c| c.parse::<u16>().ok())
            .filter(|c| (100..=999).contains(c))
        {
            status = code;
            plain_fallback = false;
            let rest = &egress[nl + 1..];
            // Header block ends at the first empty line.
            let mut pos = 0;
            loop {
                match rest[pos..].iter().position(|&b| b == b'\n') {
                    Some(0) => {
                        headers = &rest[..pos];
                        body = &rest[pos + 1..];
                        break;
                    }
                    Some(e) => pos += e + 1,
                    None => {
                        headers = &rest[..pos];
                        body = &rest[rest.len()..];
                        break;
                    }
                }
            }
        }
    }
    let no_body = matches!(status, 204 | 304) || (100..200).contains(&status);
    out.reserve(64 + headers.len() * 2 + body.len());
    let _ = write!(
        Utf8Vec(out),
        "HTTP/1.1 {status} {}\r\n",
        reason_phrase(status)
    );
    if plain_fallback {
        out.extend_from_slice(b"content-type: text/plain;charset=UTF-8\r\n");
    }
    for line in headers.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        let (k, v) = match line.iter().position(|&b| b == b'\t') {
            Some(t) => (&line[..t], &line[t + 1..]),
            None => (line, &b""[..]),
        };
        let skip = [
            &b"content-length"[..],
            b"transfer-encoding",
            b"connection",
            b"keep-alive",
        ]
        .iter()
        .any(|h| k.eq_ignore_ascii_case(h));
        if skip || k.is_empty() || v.contains(&b'\r') {
            continue;
        }
        out.extend_from_slice(k);
        out.extend_from_slice(b": ");
        out.extend_from_slice(v);
        out.extend_from_slice(b"\r\n");
    }
    if !no_body {
        let _ = write!(Utf8Vec(out), "content-length: {}\r\n", body.len());
    }
    out.extend_from_slice(if keep_alive {
        b"connection: keep-alive\r\n\r\n"
    } else {
        b"connection: close\r\n\r\n"
    });
    if !no_body && !head {
        out.extend_from_slice(body);
    }
}

pub fn reason_phrase(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(buf: &[u8]) -> Result<Option<(Parsed, Vec<u8>)>, u16> {
        let mut ingress = Vec::new();
        parse_request(buf, 8080, &mut ingress).map(|p| p.map(|p| (p, ingress)))
    }

    #[test]
    fn parses_requests_into_bridge_ingress() {
        let raw = b"POST /items?x=1 HTTP/1.1\r\nHost: vm.local:8080\r\nContent-Type: application/json\r\nContent-Length: 7\r\n\r\n{\"a\":1}GET / HTTP/1.1\r\n";
        let (p, ingress) = parse(raw).unwrap().unwrap();
        assert!(p.keep_alive && !p.head);
        assert_eq!(&raw[p.consumed..], b"GET / HTTP/1.1\r\n");
        assert_eq!(
            ingress,
            b"EPOST\thttp://vm.local:8080/items?x=1\nHost\tvm.local:8080\nContent-Type\tapplication/json\nContent-Length\t7\n\n{\"a\":1}"
        );
        // Incomplete head / body.
        assert!(parse(b"GET / HTTP/1.1\r\nHost: a\r\n").unwrap().is_none());
        assert!(
            parse(b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\n\r\nab")
                .unwrap()
                .is_none()
        );
        // HTTP/1.0 defaults to close; missing Host is fine there.
        let (p, ingress) = parse(b"GET /x HTTP/1.0\r\n\r\n").unwrap().unwrap();
        assert!(!p.keep_alive);
        assert_eq!(ingress, b"EGET\thttp://localhost:8080/x\n\n");
        assert_eq!(parse(b"GET / HTTP/1.1\r\n\r\n").err(), Some(400));
        assert_eq!(parse(b"GET / HTTP/2.0\r\nHost: a\r\n\r\n").err(), Some(505));
    }

    #[test]
    fn parses_chunked_request_bodies() {
        let raw = b"PUT /u HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
        let (p, ingress) = parse(raw).unwrap().unwrap();
        assert_eq!(p.consumed, raw.len());
        assert!(!p.keep_alive);
        assert!(ingress.ends_with(b"\n\nabcde"));
    }

    #[test]
    fn encodes_bridge_egress_as_http11() {
        let mut out = Vec::new();
        encode_response(
            b"201\ncontent-type\tapplication/json\nx-id\t7\n\n{\"ok\":true}",
            true,
            false,
            &mut out,
        );
        assert_eq!(
            core::str::from_utf8(&out).unwrap(),
            "HTTP/1.1 201 Created\r\ncontent-type: application/json\r\nx-id: 7\r\ncontent-length: 11\r\nconnection: keep-alive\r\n\r\n{\"ok\":true}"
        );
        out.clear();
        encode_response(b"204\n\n", false, false, &mut out);
        assert_eq!(
            core::str::from_utf8(&out).unwrap(),
            "HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n"
        );
        out.clear();
        encode_response(b"plain text", true, true, &mut out);
        assert_eq!(
            core::str::from_utf8(&out).unwrap(),
            "HTTP/1.1 200 OK\r\ncontent-type: text/plain;charset=UTF-8\r\ncontent-length: 10\r\nconnection: keep-alive\r\n\r\n"
        );
    }
}
