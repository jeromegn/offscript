//! HTTP/1 transport for trusted Node CLI scripts. Only the CLI installs this
//! capability. Embedded hosts retain socketless Server.handleFetch semantics.
use super::*;
use crate::host::Host as Cli;
#[cfg(offscript_compact)]
use crate::host::Runtime;
use crate::http::server_tls::ServerTls;
use bytes::Bytes;
use http_body_util::Full;
use hyper::{
    Request, Response,
    body::{Body, Frame, Incoming, SizeHint},
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{
    convert::Infallible,
    io,
    net::SocketAddr,
    pin::Pin,
    sync::atomic::AtomicU8,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream},
    sync::{Notify, mpsc, oneshot, watch},
    task::JoinSet,
    time::{Instant, Sleep},
};
use wasmtime::Store;

#[path = "http_server/upgrade.rs"]
mod upgrade;

const MAX_CONNECTIONS: usize = 64;
const TIMEOUT: Duration = Duration::from_secs(30);
type Reply = Response<ReplyBody>;

// Take this snapshot once per TLS connection. Forwarded headers can never
// confer TLS status, and a client certificate was never requested.
#[derive(serde::Serialize)]
pub(crate) struct PeerTls {
    protocol: &'static str,
    cipher: Option<String>,
    servername: Option<String>,
    alpn: bool,
}
impl PeerTls {
    pub(crate) fn negotiated(socket: &tokio_rustls::server::TlsStream<TcpStream>) -> Arc<Self> {
        use tokio_rustls::rustls::ProtocolVersion;
        let connection = socket.get_ref().1;
        Arc::new(Self {
            protocol: match connection.protocol_version() {
                Some(ProtocolVersion::TLSv1_3) => "TLSv1.3",
                Some(ProtocolVersion::TLSv1_2) => "TLSv1.2",
                _ => "unknown",
            },
            cipher: connection
                .negotiated_cipher_suite()
                .and_then(|suite| suite.suite().as_str())
                .map(|name| name.replacen("TLS13_", "TLS_", 1)),
            servername: connection.server_name().map(str::to_owned),
            alpn: connection.alpn_protocol() == Some(b"http/1.1"),
        })
    }
}

/// One inbound TCP connection. The guest keeps one Socket for all of its
/// requests, so it has to learn when the connection ends, and be able to end it.
pub(crate) struct Link {
    id: u64,
    state: AtomicU8,
    stop: Notify,
}
// No request has reached the guest with this connection's ID.
const LINK_NEW: u8 = 0;
// The guest may hold a Socket. `Servers::open` has an entry.
const LINK_OPEN: u8 = 1;
// The guest destroyed its Socket and takes no more requests from it.
const LINK_DESTROYED: u8 = 2;

impl Link {
    fn state(&self) -> u8 {
        self.state.load(Ordering::Relaxed)
    }

    /// Resolves once the guest has destroyed the connection's Socket.
    pub(crate) async fn destroyed(&self) {
        self.stop.notified().await;
    }
}

/// Owned by the connection's task and dropped after its Hyper connection.
/// Every request of the connection has then lost its reply channel. All of
/// this runs on the Store's thread, so none can be dispatched later.
pub(crate) struct LinkGuard {
    link: Arc<Link>,
    ended: mpsc::UnboundedSender<u64>,
}
impl LinkGuard {
    fn new(ended: mpsc::UnboundedSender<u64>) -> Option<Self> {
        // As for outbound sockets, never alias two IDs in a JavaScript number.
        let id = next_tcp_id().ok()?.raw();
        Some(Self {
            link: Arc::new(Link {
                id,
                state: AtomicU8::new(LINK_NEW),
                stop: Notify::new(),
            }),
            ended,
        })
    }
    pub(crate) fn link(&self) -> &Arc<Link> {
        &self.link
    }
}
impl Drop for LinkGuard {
    fn drop(&mut self) {
        // At most one message for each connection the guest knows.
        if self.link.state() == LINK_OPEN {
            let _ = self.ended.send(self.link.id);
        }
    }
}

// Ordinary end(bytes) replies use Full without allocating a channel. A stream
// has a single outstanding data frame and room for a terminal marker. Hyper
// returns one credit when it takes the frame, so a slow peer stalls JS writes.
pub(crate) enum ReplyBody {
    Full(Full<Bytes>),
    Stream {
        frames: mpsc::Receiver<Option<Bytes>>,
        ready: mpsc::Sender<()>,
    },
}
impl ReplyBody {
    pub(crate) fn full(bytes: Bytes) -> Self {
        Self::Full(Full::new(bytes))
    }
    fn empty() -> Self {
        Self::full(Bytes::new())
    }
}
impl Body for ReplyBody {
    type Data = Bytes;
    type Error = io::Error;
    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        match self.get_mut() {
            Self::Full(full) => Pin::new(full)
                .poll_frame(cx)
                .map(|f| f.map(|r| r.map_err(|e| match e {}))),
            Self::Stream { frames, ready } => match std::task::ready!(frames.poll_recv(cx)) {
                Some(Some(bytes)) => {
                    let _ = ready.try_send(());
                    Poll::Ready(Some(Ok(Frame::data(bytes))))
                }
                Some(None) => Poll::Ready(None),
                None => Poll::Ready(Some(Err(io::ErrorKind::ConnectionAborted.into()))),
            },
        }
    }
    fn is_end_stream(&self) -> bool {
        matches!(self, Self::Full(full) if full.is_end_stream())
    }
    fn size_hint(&self) -> SizeHint {
        match self {
            Self::Full(full) => full.size_hint(),
            Self::Stream { .. } => SizeHint::default(),
        }
    }
}

enum Output {
    Head(oneshot::Sender<Reply>),
    Stream(Box<Stream>),
    Upgraded,
}
struct Stream {
    frames: mpsc::Sender<Option<Bytes>>,
    ready: mpsc::Receiver<()>,
    credit: bool,
    idle: Pin<Box<Sleep>>,
}
impl Stream {
    fn open(timeout: Duration) -> (Box<Self>, ReplyBody) {
        let (frames, incoming) = mpsc::channel(2);
        let (ack, ready) = mpsc::channel(1);
        (
            Box::new(Self {
                frames,
                ready,
                credit: true,
                idle: Box::pin(tokio::time::sleep(timeout)),
            }),
            ReplyBody::Stream {
                frames: incoming,
                ready: ack,
            },
        )
    }
}

// Only incomplete bodies allocate this state. Reading a frame requires a
// guest pull. Retain at most the unconsumed tail of one Hyper data frame.
struct Input {
    body: Incoming,
    tail: Bytes,
    pull: bool,
}

#[derive(Default)]
enum Transport {
    #[default]
    Bind,
    #[cfg(not(offscript_compact))]
    Capture(SocketAddr, bool),
    #[cfg(not(offscript_compact))]
    Captured,
}

#[derive(Default)]
pub(super) struct Servers {
    transport: Transport,
    listening: BTreeMap<u64, Listener>,
    pending: BTreeMap<u32, Pending>,
    // Connections whose Socket the guest may hold, by Link ID.
    open: BTreeMap<u64, (TcpId, Arc<Link>)>,
    // Wake all connections once on shutdown. Each close re-enters the driver.
    flushing: bool,
    upgraded: usize,
    // One synchronous callback can request the full listener packet if
    // its lightweight dispatch guards no longer hold. Never keep it over
    // a microtask checkpoint or until the response arrives.
    simple_meta: Option<SimpleMeta>,
}
struct SimpleMeta {
    rid: u32,
    listener: TcpId,
    link: Option<Arc<Link>>,
    bytes: Vec<u8>,
}
struct Pending {
    listener: TcpId,
    // The transport's own method. An application can change req.method.
    head_request: bool,
    reply: Output,
    input: Option<Box<Input>>,
    upgrade: Option<Box<upgrade::State>>,
    timeout: Duration,
}
impl Servers {
    fn retire(&mut self, rid: u32) -> Option<Pending> {
        let request = self.pending.remove(&rid)?;
        if matches!(request.reply, Output::Upgraded) {
            self.upgraded -= 1;
        }
        Some(request)
    }

    // The guest is about to see this connection's ID. Only then does it need
    // to hear about the connection's end.
    fn announce(&mut self, listener: TcpId, link: Option<&Arc<Link>>) {
        if let Some(link) = link
            && link.state() == LINK_NEW
        {
            link.state.store(LINK_OPEN, Ordering::Relaxed);
            self.open.insert(link.id, (listener, link.clone()));
        }
    }

    // close() stops accepts immediately. Keep the guest callback rooted while
    // a request already dispatched to this listener can still be canceled, or
    // the end of one of its connections has to be reported.
    fn can_release(&self, id: TcpId) -> bool {
        !self.listening.contains_key(&id.raw())
            && !self.pending.values().any(|p| p.listener == id)
            && !self.open.values().any(|(listener, _)| *listener == id)
    }
}
struct Listener {
    address: SocketAddr,
    flat_headers: bool,
    simple_requests: bool,
    connections: bool,
    tls: Option<ServerTls>,
    socket: Option<std::net::TcpListener>,
    active: Option<TcpListener>,
    referenced: bool,
    shutdown: watch::Sender<()>,
}

pub(crate) fn enable(store: &mut Store<Cli>) {
    store
        .data_mut()
        .offscript_mut()
        .node_state_mut()
        .io
        .listeners = Some(Box::default());
}

/// The native HTTP server owns the only listening socket. Register the
/// script's callback in this Store without binding or resolving its host.
#[cfg(not(offscript_compact))]
pub(crate) fn capture(store: &mut Store<Cli>, address: SocketAddr, encrypted: bool) {
    enable(store);
    servers(store).transport = Transport::Capture(address, encrypted);
}

fn servers(store: &mut Store<Cli>) -> &mut Servers {
    store
        .data_mut()
        .offscript_mut()
        .node_state_mut()
        .io
        .listeners
        .as_deref_mut()
        .unwrap()
}
pub(crate) fn active(store: &mut Store<Cli>) -> bool {
    in_event_loop(store.data_mut())
}

/// A guest checkpoint must yield to socket I/O instead of parking this
/// thread until a future timer (for example a WebSocket close timeout).
pub(crate) fn in_event_loop<T: Host>(host: &mut T) -> bool {
    host.offscript_mut()
        .node_state_opt_mut()
        .and_then(|s| s.io.listeners.as_ref())
        .is_some_and(|s| !s.listening.is_empty() || !s.pending.is_empty() || !s.open.is_empty())
}

#[derive(serde::Deserialize)]
struct Listen {
    host: String,
    port: u16,
    encrypted: bool,
    cert: Option<String>,
    key: Option<String>,
    #[serde(default)]
    flat_headers: bool,
    #[serde(default)]
    simple_requests: bool,
    #[serde(default)]
    connections: bool,
}

pub(super) fn listen<T: Host>(
    caller: &mut Caller<'_, T>,
    meta: &[u8],
    callback: Rooted<AnyRef>,
) -> wasmtime::Result<f64> {
    let Some(servers) = caller
        .data_mut()
        .offscript_mut()
        .node_state_mut()
        .io
        .listeners
        .as_mut()
    else {
        return Ok(0.0);
    };
    let opts: Listen = serde_json::from_slice(meta)?;
    if servers.listening.len() >= 16 {
        store_error(caller, "EMFILE", "Too many HTTP listeners");
        return Ok(-1.0);
    }
    let mut tls = None;
    let (socket, address) = match servers.transport {
        #[cfg(not(offscript_compact))]
        Transport::Capture(address, encrypted) => {
            wasmtime::ensure!(
                !opts.encrypted || encrypted,
                "offscript serve requires --tls-cert and --tls-key for HTTPS"
            );
            servers.transport = Transport::Captured;
            (None, address)
        }
        #[cfg(not(offscript_compact))]
        Transport::Captured => {
            wasmtime::bail!("offscript serve supports only one Node HTTP listener per worker")
        }
        Transport::Bind => {
            if opts.encrypted {
                let (Some(cert), Some(key)) = (opts.cert, opts.key) else {
                    store_error(
                        caller,
                        "EINVAL",
                        "HTTPS requires a PEM certificate and private key",
                    );
                    return Ok(-1.0);
                };
                tls = match ServerTls::from_pem(cert.as_bytes(), key.as_bytes()) {
                    Ok(config) => Some(config),
                    Err(err) => {
                        store_error(caller, "EINVAL", &err.to_string());
                        return Ok(-1.0);
                    }
                };
            }
            let socket = match std::net::TcpListener::bind((opts.host.as_str(), opts.port)) {
                Ok(socket) => socket,
                Err(err) => {
                    let code = match err.kind() {
                        std::io::ErrorKind::AddrInUse => "EADDRINUSE",
                        std::io::ErrorKind::PermissionDenied => "EACCES",
                        std::io::ErrorKind::AddrNotAvailable => "EADDRNOTAVAIL",
                        _ => "EINVAL",
                    };
                    store_error(caller, code, &err.to_string());
                    return Ok(-1.0);
                }
            };
            socket.set_nonblocking(true)?;
            let address = socket.local_addr()?;
            (Some(socket), address)
        }
    };
    let entry = TcpEntry {
        bridge: tcp_bridge(caller)?,
        realm: current_realm(caller),
        callback: callback.to_owned_rooted(&mut *caller)?,
    };
    let id = next_tcp_id()?;
    let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
    io.sockets.insert(id, entry);
    let servers = io.listeners.as_mut().unwrap();
    servers.flushing = false;
    servers.listening.insert(
        id.raw(),
        Listener {
            address,
            flat_headers: opts.flat_headers,
            simple_requests: opts.simple_requests,
            connections: opts.connections,
            tls,
            socket,
            active: None,
            referenced: true,
            shutdown: watch::channel(()).0,
        },
    );
    Ok(id.raw() as f64)
}

// Decode the JSON sequence straight into Hyper's response, borrowing
// unescaped names from the guest packet. Header values are moved into the
// response and survive the guest borrow. Builder errors retain the usual
// reply rejection semantics, distinct from malformed JSON.
struct ReplyHeaders(hyper::http::response::Builder, RepresentationLength);

// The transport owns framing. A single decimal length may describe the
// representation omitted from a HEAD response. Keep it out of the header
// map until we have checked the original request and response body.
#[derive(Default)]
enum RepresentationLength {
    #[default]
    Absent,
    Valid(u64),
    Invalid,
}

impl RepresentationLength {
    fn observe(&mut self, key: &str, value: &[u8]) {
        if !key.eq_ignore_ascii_case("content-length") {
            return;
        }
        *self = match self {
            Self::Absent if value.iter().all(u8::is_ascii_digit) => std::str::from_utf8(value)
                .ok()
                .and_then(|s| s.parse().ok())
                .map_or(Self::Invalid, Self::Valid),
            _ => Self::Invalid,
        };
    }
}

/// Appends one field in place. `Builder::header` moves the whole response head
/// for each call. Like it, keep an invalid field as an error for `body()`.
fn append_field<V>(builder: &mut hyper::http::response::Builder, key: &str, value: V)
where
    hyper::header::HeaderValue: TryFrom<V>,
{
    let Some(fields) = builder.headers_mut() else {
        return;
    };
    let added = match (
        hyper::header::HeaderName::from_bytes(key.as_bytes()),
        hyper::header::HeaderValue::try_from(value),
    ) {
        (Ok(key), Ok(value)) => fields.try_append(key, value).is_ok(),
        _ => false,
    };
    if !added {
        // An empty name is never valid.
        *builder = std::mem::take(builder).header("", "");
    }
}

/// Splits at the first occurrence of two ASCII bytes. Header lines are too
/// short for the setup of a general substring search to pay off.
fn split_pair(text: &str, pair: [u8; 2]) -> Option<(&str, &str)> {
    let bytes = text.as_bytes();
    let mut from = 0;
    loop {
        let at = from + bytes[from..].iter().position(|&b| b == pair[0])?;
        if bytes.get(at + 1) == Some(&pair[1]) {
            return Some((&text[..at], &text[at + 2..]));
        }
        from = at + 1;
    }
}

fn split_line(text: &str) -> (&str, Option<&str>) {
    match split_pair(text, *b"\r\n") {
        Some((line, rest)) => (line, Some(rest)),
        None => (text, None),
    }
}

fn transport_header(key: &str) -> bool {
    [
        "transfer-encoding",
        "connection",
        "keep-alive",
        "upgrade",
        "content-length",
        "trailer",
    ]
    .iter()
    .any(|name| key.eq_ignore_ascii_case(name))
}

// A single optional field. A validated HTTP token cannot contain ':'.
// Preserve whitespace and obs-text in the value as on the JSON path.
fn simple_headers(bytes: &[u8]) -> wasmtime::Result<ReplyHeaders> {
    let mut builder = Response::builder();
    let mut length = RepresentationLength::default();
    if !bytes.is_empty() {
        let end = bytes
            .iter()
            .position(|&b| b == b':')
            .ok_or_else(|| wasmtime::format_err!("Invalid HTTP header"))?;
        let key = std::str::from_utf8(&bytes[..end])?;
        if !transport_header(key) {
            append_field(&mut builder, key, &bytes[end + 1..]);
        } else {
            length.observe(key, &bytes[end + 1..]);
        }
    }
    Ok(ReplyHeaders(builder, length))
}

// A whole HTTP/1.1 head, which is also the guest's `res._header`. The guest
// sends only validated names and values, and refuses a reason phrase with a
// control character, so a line break always ends a field.
fn head_block(bytes: &[u8]) -> wasmtime::Result<(u16, ReplyHeaders)> {
    let invalid = || wasmtime::format_err!("Invalid HTTP response head");
    let text = std::str::from_utf8(bytes)?;
    let (line, mut rest) = split_line(text.strip_suffix("\r\n\r\n").ok_or_else(invalid)?);
    let (code, _) = line
        .strip_prefix("HTTP/1.1 ")
        .and_then(|line| line.split_once(' '))
        .ok_or_else(invalid)?;
    let status = hyper::StatusCode::from_bytes(code.as_bytes()).map_err(|_| invalid())?.as_u16();
    let mut builder = Response::builder();
    let mut length = RepresentationLength::default();
    while let Some(text) = rest {
        let line;
        (line, rest) = split_line(text);
        let (key, value) = split_pair(line, *b": ").ok_or_else(invalid)?;
        if !transport_header(key) {
            append_field(&mut builder, key, value);
        } else {
            length.observe(key, value.as_bytes());
        }
    }
    Ok((status, ReplyHeaders(builder, length)))
}

impl<'de> serde::Deserialize<'de> for ReplyHeaders {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct Field<'a>(#[serde(borrow)] std::borrow::Cow<'a, str>, String);

        struct Headers;
        impl<'de> serde::de::Visitor<'de> for Headers {
            type Value = ReplyHeaders;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an array of HTTP header pairs")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut fields: A,
            ) -> Result<ReplyHeaders, A::Error> {
                let mut builder = Response::builder();
                let mut length = RepresentationLength::default();
                while let Some(Field(key, val)) = fields.next_element()? {
                    if !transport_header(&key) {
                        append_field(&mut builder, &key, val);
                    } else {
                        length.observe(&key, val.as_bytes());
                    }
                }
                Ok(ReplyHeaders(builder, length))
            }
        }
        decoder.deserialize_seq(Headers)
    }
}

pub(super) fn reply<T: Host>(
    caller: &mut Caller<'_, T>,
    op: i32,
    (meta, start, size): (Option<Rooted<AnyRef>>, i32, i32),
    data: Option<Rooted<AnyRef>>,
    off: i32,
    len: i32,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    let enabled = caller
        .data_mut()
        .offscript_mut()
        .node_state_mut()
        .io
        .listeners
        .is_some();
    // Operations 46 and 48 use a fresh, zero-offset header packet and transmit
    // the ticket in the otherwise unused offset. The ordinary HTTP host
    // adds Date unless the application supplied one.
    let offset = if matches!(op, 46 | 48) { 0 } else { start };
    let decoded = with_guest_bytes(caller, meta, offset, size, MAX_META_BYTES, |bytes| {
        enabled.then(|| -> wasmtime::Result<(u32, u16, ReplyHeaders)> {
            if op == 46 {
                Ok((start as u32, 200, simple_headers(bytes)?))
            } else if op == 48 {
                let (status, headers) = head_block(bytes)?;
                Ok((start as u32, status, headers))
            } else {
                Ok(serde_json::from_slice(bytes)?)
            }
        })
    })?;
    let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
    let (Some(head), Some(servers)) = (decoded, io.listeners.as_mut()) else {
        return fail_i31(caller, "EACCES", "Listener unavailable");
    };
    let (rid, status, ReplyHeaders(builder, length)) = head?;
    let Some(request) = servers.pending.get_mut(&rid) else {
        return fail_i31(caller, "EPIPE", "HTTP response closed");
    };
    if !matches!(request.reply, Output::Head(_)) {
        return fail_i31(caller, "EINVAL", "Already sent HTTP headers");
    }
    let mut builder = builder.status(status);
    // After rejecting an upgrade the peer may already have sent protocol
    // bytes. Keep the transport's Connection field first and force close.
    if request.upgrade.is_some()
        && let Some(fields) = builder.headers_mut()
    {
        let guest = std::mem::take(fields);
        fields.insert(
            hyper::header::CONNECTION,
            hyper::header::HeaderValue::from_static("close"),
        );
        fields.extend(guest);
    }
    if op == 35 && (200..600).contains(&status) && builder.headers_ref().is_some() {
        let (stream, body) = Stream::open(request.timeout);
        let Output::Head(tx) = std::mem::replace(&mut request.reply, Output::Stream(stream)) else {
            unreachable!()
        };
        request.upgrade = None;
        if tx.send(builder.body(body)?).is_err() {
            return fail_i31(caller, "EPIPE", "HTTP response closed");
        }
    } else {
        let Pending {
            listener,
            head_request,
            reply: Output::Head(tx),
            ..
        } = servers.retire(rid).unwrap()
        else {
            unreachable!()
        };
        if servers.can_release(listener) {
            io.sockets.remove(&listener);
        }
        if op == 35 {
            return fail_i31(caller, "EINVAL", "Invalid HTTP response headers");
        }
        if !tx.is_closed() && (200..600).contains(&status) && builder.headers_ref().is_some() {
            let bytes = read_guest_bytes(caller, data, off, len, MAX_DELIVER_CHUNK)?;
            // Hyper writes this field as given and sends no body after it. A
            // 204 or 205 has no representation. If the guest passed a body
            // anyway, Hyper knows its length.
            if head_request
                && bytes.is_empty()
                && !matches!(status, 204 | 205)
                && let RepresentationLength::Valid(length) = length
            {
                builder = builder.header(hyper::header::CONTENT_LENGTH, length);
            }
            let _ = tx.send(builder.body(ReplyBody::full(Bytes::from(bytes)))?);
        }
    }
    Ok(None)
}

pub(super) fn control<T: Host>(
    caller: &mut Caller<'_, T>,
    op: i32,
    meta: &[u8],
    data: Option<Rooted<AnyRef>>,
    off: i32,
    len: i32,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    if (40..=44).contains(&op) {
        return upgrade::control(caller, op, meta, data, off, len);
    }
    if op == 36 {
        let rid: u32 = serde_json::from_slice(meta)?;
        let bytes = read_guest_bytes(caller, data, off, len, MAX_DELIVER_CHUNK)?;
        let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
        if let Some(Pending {
            reply: Output::Stream(stream),
            ..
        }) = io.listeners.as_mut().and_then(|s| s.pending.get_mut(&rid))
        {
            if !stream.credit {
                return fail_i31(caller, "EAGAIN", "Wait for HTTP drain before writing");
            }
            stream.credit = false;
            // A closed receiver also closes the credit channel, waking the
            // driver to notify JS. Never block the Store on network progress.
            if stream.frames.try_send(Some(Bytes::from(bytes))).is_ok() {
                return Ok(None);
            }
        }
        return fail_i31(caller, "EPIPE", "HTTP response closed");
    }
    let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
    let Some(servers) = io.listeners.as_mut() else {
        return fail_i31(caller, "EACCES", "Listener unavailable");
    };
    match op {
        45 => {
            let rid: u32 = serde_json::from_slice(meta)?;
            let Some(meta) = servers.simple_meta.take_if(|meta| meta.rid == rid) else {
                return fail_i31(caller, "EPIPE", "HTTP request metadata unavailable");
            };
            servers.announce(meta.listener, meta.link.as_ref());
            return alloc_guest_bytes(caller, &meta.bytes);
        }
        30 => {
            let id: u64 = serde_json::from_slice(meta)?;
            let Some(server) = servers.listening.get(&id) else {
                return fail_i31(caller, "EINVAL", "Unknown listener");
            };
            let addr = server.address;
            let bytes = serde_json::to_vec(&(addr.ip(), addr.port()))?;
            return alloc_guest_bytes(caller, &bytes);
        }
        32 => {
            let id: u64 = serde_json::from_slice(meta)?;
            if servers.listening.remove(&id).is_some() && servers.can_release(TcpId(id)) {
                io.sockets.remove(&TcpId(id));
            }
        }
        33 => {
            let (id, referenced): (u64, bool) = serde_json::from_slice(meta)?;
            if let Some(server) = servers.listening.get_mut(&id) {
                server.referenced = referenced;
            }
        }
        34 => {
            let rid: u32 = serde_json::from_slice(meta)?;
            if let Some(input) = servers.pending.get_mut(&rid).and_then(|p| p.input.as_mut()) {
                input.pull = true;
            } else {
                return fail_i31(caller, "EPIPE", "HTTP request closed");
            }
        }
        37 | 38 => {
            let rid: u32 = serde_json::from_slice(meta)?;
            if let Some(request) = servers.retire(rid) {
                if servers.can_release(request.listener) {
                    io.sockets.remove(&request.listener);
                }
                if op == 37
                    && let Output::Stream(stream) = request.reply
                {
                    let _ = stream.frames.try_send(None);
                }
            }
        }
        49 => {
            // Hyper closes an idle connection at once. Otherwise it sends the
            // reply it already has, and then closes.
            let id: u64 = serde_json::from_slice(meta)?;
            if let Some((listener, link)) = servers.open.remove(&id) {
                link.state.store(LINK_DESTROYED, Ordering::Relaxed);
                link.stop.notify_one();
                if servers.can_release(listener) {
                    io.sockets.remove(&listener);
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(None)
}
struct Event {
    listener: TcpId,
    // Absent for a listener that does not track connections.
    link: Option<Arc<Link>>,
    meta: Vec<u8>,
    head_request: bool,
    simple: Option<hyper::http::uri::PathAndQuery>,
    body: Bytes,
    input: Option<Box<Input>>,
    upgrade: Option<Box<upgrade::State>>,
    timeout: Duration,
    tx: oneshot::Sender<Reply>,
}

fn error(code: u16) -> Reply {
    Response::builder()
        .status(code)
        .body(ReplyBody::empty())
        .unwrap()
}

// A previously compiled Node guest still expects an absolute URL and
// nested header pairs. New listeners opt into the rawHeaders layout.
#[derive(Clone, Copy)]
struct RequestTarget {
    id: TcpId,
    flat_headers: bool,
    simple_requests: bool,
    connections: bool,
}

struct RequestHeaders<'a> {
    fields: &'a hyper::HeaderMap,
    flat: bool,
    append_host: bool,
}

impl serde::Serialize for RequestHeaders<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let count = if self.flat {
            2 * (self.fields.len() + usize::from(self.append_host))
        } else {
            self.fields.len()
        };
        let mut seq = serializer.serialize_seq(Some(count))?;
        for (key, value) in self.fields {
            let value = value.to_str().map_err(serde::ser::Error::custom)?;
            if self.flat {
                seq.serialize_element(key.as_str())?;
                seq.serialize_element(value)?;
            } else {
                seq.serialize_element(&(key.as_str(), value))?;
            }
        }
        if self.append_host {
            seq.serialize_element("host")?;
            seq.serialize_element("localhost")?;
        }
        seq.end()
    }
}

async fn request(
    target: RequestTarget,
    peer: SocketAddr,
    mut req: Request<Incoming>,
    tx: &mpsc::Sender<Event>,
    timeout: Duration,
    tls: Option<&PeerTls>,
    link: Arc<Link>,
) -> Reply {
    let upgrade = upgrade::prepare(&mut req);
    let (parts, mut body) = req.into_parts();
    let host = parts.headers.get(hyper::header::HOST);
    let authority = host.and_then(|v| v.to_str().ok()).unwrap_or("localhost");
    if authority.contains('@') || authority.parse::<hyper::http::uri::Authority>().is_err() {
        return error(400);
    }
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    // Only origin-form paths can be used directly by IncomingMessage.
    // Preserve the existing conversion for other targets such as OPTIONS *.
    let flat = target.flat_headers && path.starts_with('/');
    let add_host = flat && host.is_none();
    let absolute;
    let url = if flat {
        path
    } else {
        let scheme = if tls.is_some() { "https" } else { "http" };
        absolute = format!("{scheme}://{authority}{path}");
        &absolute
    };
    // The flat packet doubles as rawHeaders. Supply the existing fallback
    // here so a listener needn't decode all headers just to find Host.
    // Don't charge this synthetic pair against the client's metadata limit.
    let extra = if add_host {
        r#""host","localhost""#.len() + usize::from(!parts.headers.is_empty())
    } else {
        0
    };
    let headers = RequestHeaders {
        fields: &parts.headers,
        flat,
        append_host: add_host,
    };
    // Fold a ready first frame into the request event, but never wait for
    // the peer's upload before letting JS see the headers.
    let mut first = Bytes::new();
    let mut more = !body.is_end_stream();
    if more {
        match std::future::poll_fn(|cx| Poll::Ready(Pin::new(&mut body).poll_frame(cx))).await {
            Poll::Ready(Some(Ok(frame))) => {
                first = frame.into_data().unwrap_or_default();
                more = !body.is_end_stream();
            }
            Poll::Ready(Some(Err(_))) => return error(400),
            Poll::Ready(None) => more = false,
            Poll::Pending => {}
        }
    }
    let tail = if first.len() > MAX_DELIVER_CHUNK {
        first.split_off(MAX_DELIVER_CHUNK)
    } else {
        Bytes::new()
    };
    let input = (more || !tail.is_empty()).then(|| {
        Box::new(Input {
            body,
            tail,
            pull: false,
        })
    });
    // Room for typical fields, so that the packet seldom has to grow.
    let room = 128 + url.len() + 64 * parts.headers.len();
    let mut meta = Vec::<u8>::with_capacity(room.min(MAX_META_BYTES));
    let packet = serde_json::to_writer(
        &mut meta,
        &(
            parts.method.as_str(),
            url,
            headers,
            peer.ip(),
            peer.port(),
            input.is_some(),
            upgrade.is_some(),
            tls,
        ),
    );
    if packet.is_err() {
        return error(400);
    }
    if meta.len() > MAX_META_BYTES + extra {
        return error(431);
    }
    // The connection ID is the last item. It is not the client's metadata,
    // so it does not count toward the limit either.
    if target.connections {
        meta.pop();
        meta.push(b',');
        serde_json::to_writer(&mut meta, &link.id).expect("write connection ID to Vec");
        meta.push(b']');
    }
    let head_request = parts.method == hyper::Method::HEAD;
    // Keep all header validation and the metadata limit identical. Only
    // the plain bodyless origin form can omit the normal guest packet.
    let simple = if target.simple_requests
        && flat
        && input.is_none()
        && first.is_empty()
        && upgrade.is_none()
        && path.is_ascii()
        && (head_request || parts.method == hyper::Method::GET)
    {
        parts.uri.path_and_query().cloned()
    } else {
        None
    };
    // Hyper's URI and header values can share the connection read buffer.
    // Once the packet owns their content, release them even if the handler
    // awaits a slow upstream request before sending its first reply.
    drop(parts);
    let (reply, rx) = oneshot::channel();
    if tx
        .try_send(Event {
            listener: target.id,
            link: target.connections.then_some(link),
            meta,
            head_request,
            simple,
            body: first,
            input,
            upgrade,
            timeout,
            tx: reply,
        })
        .is_err()
    {
        return error(503);
    }
    rx.await.unwrap_or_else(|_| error(500))
}

async fn connection(
    socket: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    peer: SocketAddr,
    target: RequestTarget,
    (tx, ended): (mpsc::Sender<Event>, mpsc::UnboundedSender<u64>),
    mut closed: watch::Receiver<()>,
    tls: Option<Arc<PeerTls>>,
) {
    // Declared before the Hyper connection, and so dropped after it.
    let Some(guard) = LinkGuard::new(ended) else { return };
    let link = guard.link().clone();
    let serve = service_fn(move |req| {
        let tx = tx.clone();
        let tls = tls.clone();
        let link = link.clone();
        async move {
            let reply = tokio::time::timeout(
                TIMEOUT,
                request(target, peer, req, &tx, TIMEOUT, tls.as_deref(), link),
            )
            .await
            // Finish cancellation before another request can use this socket.
            .unwrap_or_else(|_| {
                Response::builder()
                    .status(504)
                    .header(hyper::header::CONNECTION, "close")
                    .body(ReplyBody::empty())
                    .unwrap()
            });
            Ok::<_, Infallible>(reply)
        }
    });
    let mut builder = hyper::server::conn::http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(TIMEOUT)
        .max_buf_size(MAX_META_BYTES);
    let conn = builder
        .serve_connection(TokioIo::new(socket), serve)
        .with_upgrades();
    tokio::pin!(conn);
    // Check for a destroyed socket first, so that its last reply tells the
    // client that the connection closes.
    tokio::select! {
        biased;
        _ = guard.link().destroyed() => {},
        _ = closed.changed() => {},
        _ = &mut conn => return,
    }
    conn.as_mut().graceful_shutdown();
    let _ = tokio::time::timeout(TIMEOUT, &mut conn).await;
}

type Accepted = (
    TcpStream,
    SocketAddr,
    RequestTarget,
    watch::Receiver<()>,
    Option<ServerTls>,
);
async fn accept(listening: &mut BTreeMap<u64, Listener>) -> std::io::Result<Accepted> {
    std::future::poll_fn(|cx| {
        for (&id, listener) in &mut *listening {
            if let Some(socket) = listener.socket.take() {
                listener.active = Some(TcpListener::from_std(socket)?);
            }
            if let std::task::Poll::Ready(pair) = listener.active.as_ref().unwrap().poll_accept(cx)
            {
                let (stream, peer) = pair?;
                return std::task::Poll::Ready(Ok((
                    stream,
                    peer,
                    RequestTarget {
                        id: TcpId(id),
                        flat_headers: listener.flat_headers,
                        simple_requests: listener.simple_requests,
                        connections: listener.connections,
                    },
                    listener.shutdown.subscribe(),
                    listener.tls.clone(),
                )));
            }
        }
        std::task::Poll::Pending
    })
    .await
}

enum Progress {
    // None avoids allocating a guest ArrayBuffer + Uint8Array for each ACK.
    Notify(&'static [u8], Option<Bytes>),
    Upgrade(upgrade::Event),
    Canceled,
}
impl Pending {
    fn poll(&mut self, cx: &mut Context<'_>) -> Poll<Progress> {
        match &mut self.reply {
            Output::Head(tx) => {
                if tx.poll_closed(cx).is_ready() {
                    return Poll::Ready(Progress::Canceled);
                }
            }
            Output::Stream(stream) => {
                // A dropped Hyper body closes the credit channel even when
                // no writes are outstanding and the user paused the upload.
                match stream.ready.poll_recv(cx) {
                    Poll::Ready(None) => return Poll::Ready(Progress::Canceled),
                    Poll::Ready(Some(())) => {
                        stream.credit = true;
                        stream.idle.as_mut().reset(Instant::now() + self.timeout);
                        return Poll::Ready(Progress::Notify(br#""drain""#, None));
                    }
                    Poll::Pending => {}
                }
                if stream.idle.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Progress::Canceled);
                }
            }
            Output::Upgraded => {
                return upgrade::poll(cx, self.upgrade.as_deref_mut().unwrap())
                    .map(Progress::Upgrade);
            }
        }
        let Some(input) = self.input.as_mut().filter(|input| input.pull) else {
            return Poll::Pending;
        };
        if input.tail.is_empty() {
            match std::task::ready!(Pin::new(&mut input.body).poll_frame(cx)) {
                Some(Ok(frame)) if frame.is_data() => input.tail = frame.into_data().unwrap(),
                Some(Err(_)) => return Poll::Ready(Progress::Canceled),
                // HTTP trailers are terminal for the byte stream.
                _ => {
                    self.input = None;
                    return Poll::Ready(Progress::Notify(br#""end""#, None));
                }
            }
        }
        if let Output::Stream(stream) = &mut self.reply {
            stream.idle.as_mut().reset(Instant::now() + self.timeout);
        }
        input.pull = false;
        let bytes = input.tail.split_to(input.tail.len().min(MAX_DELIVER_CHUNK));
        Poll::Ready(Progress::Notify(br#""data""#, Some(bytes)))
    }
}

// Register for wakeups directly on the existing pending exchanges. A cursor
// keeps a continuously ready request or upgraded socket from starving peers.
async fn progress(pending: &mut BTreeMap<u32, Pending>, after: u32) -> (u32, TcpId, Progress) {
    use std::ops::Bound::{Excluded, Unbounded};
    std::future::poll_fn(|cx| {
        for range in [
            (Excluded(after), Unbounded),
            (Unbounded, std::ops::Bound::Included(after)),
        ] {
            for (&rid, request) in pending.range_mut(range) {
                if let Poll::Ready(event) = request.poll(cx) {
                    return Poll::Ready((rid, request.listener, event));
                }
            }
        }
        Poll::Pending
    })
    .await
}

/// Handle for the native worker's connection tasks. Dropping the request
/// future closes its reply channel and wakes the cancellation arm below.
#[cfg(not(offscript_compact))]
#[derive(Clone)]
pub(crate) struct Client {
    listener: RequestTarget,
    tx: mpsc::Sender<Event>,
    ended: mpsc::UnboundedSender<u64>,
    closed: watch::Receiver<()>,
}

#[cfg(not(offscript_compact))]
impl Client {
    /// Keep this in the connection's task until its Hyper connection is gone.
    pub(crate) fn connect(&self) -> Option<LinkGuard> {
        LinkGuard::new(self.ended.clone())
    }

    /// Changes, with an error, when the application closes its listener.
    pub(crate) fn closed(&self) -> watch::Receiver<()> {
        self.closed.clone()
    }

    pub(crate) async fn request(
        &self,
        peer: SocketAddr,
        req: Request<Incoming>,
        timeout: Duration,
        tls: Option<&PeerTls>,
        link: Arc<Link>,
    ) -> Reply {
        request(self.listener, peer, req, &self.tx, timeout, tls, link).await
    }
}

/// Wasmtime counts full collections separately from cheap tail collections.
/// A promoted host resource can force a full after 16 minors instead of 64
/// if old space is tight. Observe two short intervals before allowing growth.
#[cfg(not(offscript_compact))]
struct FullIntervals {
    growth: u8,
    utilization: u8,
    capacity: u32,
    minor: u64,
    full: u64,
    short: bool,
}

#[cfg(not(offscript_compact))]
impl FullIntervals {
    fn frequent(&mut self, capacity: u32, minor: u64, full: u64) -> bool {
        if self.capacity == capacity && self.full == full {
            return false;
        }
        // Ignore growth and explicit idle reclaims. A single turn may
        // span several collections. Use their mean interval in that case.
        let count = full.saturating_sub(self.full);
        let short = self.capacity == capacity && count > 0
            && minor.saturating_sub(self.minor) <= count.saturating_mul(32);
        let frequent = short && (self.short || count >= 2);
        self.capacity = capacity;
        self.full = full;
        self.minor = minor;
        self.short = short;
        frequent
    }
}

/// Only automatic large-heap tuning enables this policy. Between turns
/// the guest stack is empty, so fewer request objects survive promotion.
#[cfg(not(offscript_compact))]
pub(crate) struct BetweenTurnGc {
    target: u8,
    pressure: Option<FullIntervals>,
    ready_after_full: Option<u64>,
    previous_fill: u32,
    previous_minor: u64,
    reserve: u32,
}

#[cfg(not(offscript_compact))]
impl BetweenTurnGc {
    pub(crate) fn new(target: u8) -> Self {
        Self {
            target,
            pressure: None,
            ready_after_full: None,
            previous_fill: 0,
            previous_minor: 0,
            reserve: 0,
        }
    }

    pub(crate) fn watch_full_collections(&mut self, growth: u8, utilization: u8) {
        self.pressure = Some(FullIntervals {
            growth, utilization, capacity: 0, minor: 0, full: 0, short: false,
        });
    }

    fn due(&mut self, stats: (u32, u32, u32, u32, u64, u64)) -> bool {
        let (used, nursery, old, capacity, minor, full) = stats;
        if old == 0 || nursery == 0 || capacity.saturating_sub(old) <= nursery.saturating_mul(2) {
            return false;
        }
        // Only allocation-driven collection can grow the heap. After a
        // major GC the collector uses that live set until the next major,
        // even as promoted survivors raise the current old-space usage.
        if self.ready_after_full != Some(full) {
            if u64::from(old) * 100 > u64::from(capacity) * u64::from(self.target) {
                return false;
            }
            self.ready_after_full = Some(full);
            self.previous_fill = 0;
            self.reserve = 0;
        }
        // Sample only once pending replies have finished, including all
        // continuations of an asynchronous response. A collection resets
        // the bump pointer. Re-polling after a canceled yield allocates
        // nothing and should keep the previous prediction.
        let allocated = if minor == self.previous_minor {
            used.saturating_sub(self.previous_fill)
        } else {
            used
        };
        self.previous_minor = minor;
        self.previous_fill = used;
        if allocated != 0 {
            // Allow some variation, but don't let a burst trigger a
            // collection before the nursery is seven eighths full.
            self.reserve = allocated
                .saturating_add(allocated / 4)
                .clamp(nursery / 32, nursery / 8);
        }
        used >= nursery - self.reserve
    }
}

pub(crate) struct Driver {
    #[cfg(not(offscript_compact))]
    between_turn_gc: Option<BetweenTurnGc>,
    drain: TypedFunc<(), ()>,
    rx: mpsc::Receiver<Event>,
    // IDs of ended connections. Each one the guest knows is sent once.
    ended: mpsc::UnboundedReceiver<u64>,
    rid: u32,
    cursor: u32,
    // Only `run --node` accepts connections directly.
    accept_tx: Option<(mpsc::Sender<Event>, mpsc::UnboundedSender<u64>)>,
    connections: JoinSet<()>,
    max_requests: usize,
    epoch_ticks: Option<u64>,
}

#[cfg(not(offscript_compact))]
pub(crate) fn captured(
    store: &mut Store<Cli>,
    runtime: Instance,
    epoch_ticks: u64,
    max_requests: usize,
    between_turn_gc: Option<BetweenTurnGc>,
) -> wasmtime::Result<(Client, Driver)> {
    let state = servers(store);
    wasmtime::ensure!(
        matches!(state.transport, Transport::Captured) && state.listening.len() == 1,
        "Node HTTP application must call server.listen() during startup"
    );
    let (&id, listener) = state.listening.first_key_value().unwrap();
    let closed = listener.shutdown.subscribe();
    let listener = RequestTarget {
        id: TcpId(id),
        flat_headers: listener.flat_headers,
        simple_requests: listener.simple_requests,
        connections: listener.connections,
    };
    let drain = runtime.get_typed_func::<(), ()>(&mut *store, "offscript.node.promise_drain")?;
    // Tokio allocates queue storage in blocks as requests arrive. Admission
    // on the outer HTTP server bounds the queued and pending total.
    wasmtime::ensure!(
        (1..=tokio::sync::Semaphore::MAX_PERMITS).contains(&max_requests),
        "Invalid Node HTTP concurrency limit"
    );
    let (tx, rx) = mpsc::channel(max_requests);
    let (ended_tx, ended) = mpsc::unbounded_channel();
    Ok((
        Client {
            listener,
            tx,
            ended: ended_tx,
            closed,
        },
        Driver {
            between_turn_gc,
            drain,
            rx,
            ended,
            rid: 0,
            cursor: 0,
            accept_tx: None,
            connections: JoinSet::new(),
            max_requests,
            epoch_ticks: Some(epoch_ticks),
        },
    ))
}

pub(crate) fn drive(store: &mut Store<Cli>, runtime: &Instance) -> wasmtime::Result<()> {
    let drain = runtime.get_typed_func::<(), ()>(&mut *store, "offscript.node.promise_drain")?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (tx, rx) = mpsc::channel(MAX_CONNECTIONS);
    let (ended_tx, ended) = mpsc::unbounded_channel();
    let mut driver = Driver {
        #[cfg(not(offscript_compact))]
        between_turn_gc: None,
        drain,
        rx,
        ended,
        rid: 0,
        cursor: 0,
        accept_tx: Some((tx, ended_tx)),
        connections: JoinSet::new(),
        max_requests: MAX_CONNECTIONS,
        epoch_ticks: None,
    };
    rt.block_on(driver.run(store))
}

// Tell the guest that a connection has ended, as ticket zero. The guest
// destroys its Socket, and any request that is still in progress.
fn deliver_ended(
    store: &mut Store<Cli>,
    drain: &TypedFunc<(), ()>,
    id: u64,
) -> wasmtime::Result<()> {
    let state = servers(store);
    let Some((listener, _)) = state.open.remove(&id) else {
        return Ok(());
    };
    let retire = state.can_release(listener);
    // Encode the ID directly on the stack, including for short-lived peers.
    let mut digits = [0; 20];
    let mut out = &mut digits[..];
    serde_json::to_writer(&mut out, &id)?;
    let len = 20 - out.len();
    if deliver_event(&mut *store, listener, 0, Some(&digits[..len]), None, retire)? {
        drain.call(&mut *store, ())?;
    }
    Ok(())
}

impl Driver {
    #[cfg(not(offscript_compact))]
    pub(crate) fn after_idle_gc(&mut self) {
        if let Some(policy) = &mut self.between_turn_gc
            && let Some(intervals) = &mut policy.pressure
        {
            intervals.capacity = 0;
        }
    }

    /// Only this task enters the Store. Guest callbacks and their microtask
    /// checkpoints never overlap, even when multiple connections are active.
    /// Capture mode may pause at the select to handle a worker message. All
    /// outstanding tickets and queued requests survive in the Store and Driver.
    pub(crate) async fn run(&mut self, store: &mut Store<Cli>) -> wasmtime::Result<()> {
        let Self {
            drain,
            rx,
            ended,
            rid,
            cursor,
            accept_tx,
            connections,
            max_requests,
            epoch_ticks,
            #[cfg(not(offscript_compact))]
            between_turn_gc,
        } = self;
        let begin_turn = |store: &mut Store<Cli>| {
            if let Some(ticks) = *epoch_ticks {
                store.set_epoch_deadline(ticks);
            }
        };
        loop {
            // A busy worker need never have an empty receive queue. Observe
            // full GCs even then, without triggering synchronous collection.
            #[cfg(not(offscript_compact))]
            if let Some(policy) = between_turn_gc
                && let Some(intervals) = &mut policy.pressure
            {
                let (_, _, _, capacity, minor, full) = store.gc_heap_quick_stats();
                if intervals.frequent(capacity, minor, full) {
                    store.set_gc_heap_growth_target(Some(intervals.growth))?;
                    store.set_gc_heap_target_utilization(intervals.utilization)?;
                    // Recheck eligibility for between-turn GC. Only an
                    // allocation-driven collection can grow the heap.
                    *policy = BetweenTurnGc::new(intervals.utilization);
                }
            }
            // A handler may have installed the first outbound client since
            // the previous turn. Never wait synchronously for its replies,
            // as the request can target another listener in this same store.
            let http = store.data().http.clone();
            let mut fetching = None;
            if let Some(http) = &http {
                let ready = http.completion_signal();
                if http.in_flight() != 0 {
                    fetching = Some(ready);
                }
                begin_turn(store);
                if http
                    .drain_into(&mut *store)
                    .map_err(|e| wasmtime::format_err!("{e:#}"))?
                    != 0
                {
                    drain.call(&mut *store, ())?;
                    #[cfg(not(offscript_compact))]
                    crate::dynamic::poll_node_tier_up(&mut *store)
                        .map_err(|e| wasmtime::format_err!("{e:#}"))?;
                    continue;
                }
            }

            // Re-arm after every guest turn, since the timer may have been
            // canceled or replaced. No per-timer Tokio tasks or idle polling.
            #[cfg(not(offscript_compact))]
            let deadline = store.data().shared.next_wait_deadline();
            #[cfg(offscript_compact)]
            let deadline = store.data().timers.next_deadline();
            #[cfg(not(offscript_compact))]
            if let Some(policy) = between_turn_gc
                && rx.is_empty()
                && fetching.is_none()
                && servers(store).pending.is_empty()
                && policy.due(store.gc_heap_quick_stats())
                && deadline.is_none()
            {
                // Let Hyper flush the completed reply, then allow ready
                // connections to submit work after the next I/O poll.
                // No event has been dequeued if this future is canceled.
                tokio::task::yield_now().await;
                if rx.is_empty() {
                    tokio::task::yield_now().await;
                    if rx.is_empty() {
                        // Wasmtime may compact instead when host sentinels
                        // are due. Arrivals during collection can still wait.
                        store.gc_minor()?;
                    }
                }
            }
            let state = servers(store);
            // In serve mode the native listener keeps the worker alive, so
            // unref() alone cannot cause a worker to vanish.
            let done = if accept_tx.is_some() {
                fetching.is_none() && !state.listening.values().any(|l| l.referenced)
            } else {
                state.listening.is_empty()
            };
            // After close(), every connection the guest knows still reports
            // its end. With no request left, the transport may take only a
            // limited time to flush the last reply of each one.
            let closing =
                state.pending.is_empty() && state.listening.is_empty() && !state.open.is_empty();
            if closing && !state.flushing {
                for (_, link) in state.open.values() {
                    link.stop.notify_one();
                }
                state.flushing = true;
            }
            if state.pending.is_empty() && done && !closing {
                if state.listening.is_empty() {
                    // Release queued senders, then let Hyper flush replies
                    // already handed back by callbacks that called close().
                    rx.close();
                    while rx.try_recv().is_ok() {}
                    while connections.join_next().await.is_some() {}
                }
                return Ok(());
            }
            // For a captured listener between synchronous requests, only the
            // two queues can wake this driver. Await them directly with the
            // usual Tokio cooperative budget and cancellation semantics. Check
            // again after each turn, including the guest's microtask drain.
            // Ended connections come first, or a busy server could keep their
            // sockets forever. There is at most one for each connection.
            let event = if accept_tx.is_none()
                && state.pending.is_empty()
                && deadline.is_none()
                && fetching.is_none()
            {
                tokio::select! {
                    biased;
                    Some(id) = ended.recv() => {
                        begin_turn(store);
                        deliver_ended(store, drain, id)?;
                        continue;
                    }
                    event = rx.recv() => event,
                }
            } else {
                tokio::select! {
                    _ = async { tokio::time::sleep_until(deadline.unwrap().into()).await }, if deadline.is_some() => {
                        begin_turn(store);
                        drain.call(&mut *store, ())?;
                        continue;
                    }
                    (ticket, listener, event) = progress(&mut state.pending, *cursor), if !state.pending.is_empty() => {
                        *cursor = ticket;
                        let (code, meta, body, finish) = match event {
                            Progress::Notify(meta, bytes) => (ticket as i32, Some(meta), bytes, false),
                            Progress::Upgrade(ev) => (ticket as i32, Some(ev.meta), (!ev.body.is_empty()).then_some(ev.body), ev.retire),
                            Progress::Canceled => (-(ticket as i32), None, None, true),
                        };
                        // Remove before re-entering the guest. A late response
                        // cannot settle the canceled request a second time.
                        if finish { state.retire(ticket); }
                        let retire = finish && state.can_release(listener);
                        begin_turn(store);
                        if deliver_event(&mut *store, listener, code, meta, body.as_deref(), retire)? {
                            drain.call(&mut *store, ())?;
                        } else {
                            servers(store).retire(ticket);
                        }
                        continue;
                    }
                    accepted = accept(&mut state.listening), if accept_tx.is_some() && connections.len() < MAX_CONNECTIONS => {
                        let (socket, peer, id, mut closed, tls) = accepted?;
                        let _ = socket.set_nodelay(true);
                        let tx = accept_tx.as_ref().unwrap().clone();
                        if let Some(tls) = tls {
                            connections.spawn(async move {
                                let socket = tokio::select! {
                                    result = tls.accept(socket) => match result {
                                        Ok(stream) => stream,
                                        Err(_) => return,
                                    },
                                    _ = closed.changed() => return,
                                };
                                let session = PeerTls::negotiated(&socket);
                                connection(socket, peer, id, tx, closed, Some(session)).await
                            });
                        } else {
                            connections.spawn(connection(socket, peer, id, tx, closed, None));
                        }
                        continue;
                    }
                    Some(id) = ended.recv() => {
                        begin_turn(store);
                        deliver_ended(store, drain, id)?;
                        continue;
                    }
                    event = rx.recv() => event,
                    _ = connections.join_next(), if !connections.is_empty() => continue,
                    _ = async { fetching.unwrap().notified().await }, if fetching.is_some() => continue,
                }
            };
            let Some(event) = event else {
                return Ok(());
            };
            if event.tx.is_closed() || !state.listening.contains_key(&event.listener.raw()) {
                continue;
            }
            // The guest destroyed this connection's socket while a pipelined
            // request was queued. The connection is about to close.
            if event
                .link
                .as_ref()
                .is_some_and(|link| link.state() == LINK_DESTROYED)
            {
                let _ = event.tx.send(error(503));
                continue;
            }
            // A captured socket keeps its own admission permit after
            // 101. Direct listeners have no such permit, so count the
            // upgraded socket against their own limit until it closes.
            let exempt = if accept_tx.is_none() {
                state.upgraded
            } else {
                0
            };
            if state.pending.len() - exempt >= *max_requests {
                let _ = event.tx.send(error(503));
                continue;
            }
            // Install any code completed while idle before starting
            // the next guest turn. Never wait for a compiler worker.
            begin_turn(store);
            #[cfg(not(offscript_compact))]
            crate::dynamic::poll_node_tier_up(&mut *store)
                .map_err(|e| wasmtime::format_err!("{e:#}"))?;
            let pending = &mut servers(store).pending;
            loop {
                *rid = if *rid >= i32::MAX as u32 { 1 } else { *rid + 1 };
                if let std::collections::btree_map::Entry::Vacant(slot) = pending.entry(*rid) {
                    slot.insert(Pending {
                        listener: event.listener,
                        head_request: event.head_request,
                        reply: Output::Head(event.tx),
                        input: event.input,
                        upgrade: event.upgrade,
                        timeout: event.timeout,
                    });
                    break;
                }
            }
            let delivered = if let Some(target) = event.simple {
                // All existing event metadata is JSON. A leading slash
                // identifies a raw ASCII target. A present zero-length data
                // array distinguishes HEAD from GET without a method copy.
                servers(store).simple_meta = Some(SimpleMeta {
                    rid: *rid,
                    listener: event.listener,
                    link: event.link,
                    bytes: event.meta,
                });
                let result = deliver_event(
                    &mut *store,
                    event.listener,
                    *rid as i32,
                    Some(target.as_str().as_bytes()),
                    event.head_request.then_some(&[]),
                    false,
                );
                servers(store).simple_meta = None;
                result?
            } else {
                servers(store).announce(event.listener, event.link.as_ref());
                let first = (!event.body.is_empty()).then_some(event.body.as_ref());
                deliver_event(
                    &mut *store,
                    event.listener,
                    *rid as i32,
                    Some(&event.meta),
                    first,
                    false,
                )?
            };
            if delivered {
                drain.call(&mut *store, ())?;
            } else {
                servers(store).retire(*rid);
            }
        }
    }
}

#[cfg(not(offscript_compact))]
#[test]
fn node_http_relaxes_growth_only_for_repeated_short_full_intervals() {
    let mut policy = BetweenTurnGc::new(42);
    policy.watch_full_collections(27, 32);
    let watch = policy.pressure.as_mut().unwrap();
    for (cap, minors, fulls) in [
        (38, 0, 1), (48, 0, 2), (48, 16, 3), (48, 17, 3),
        (48, 80, 4), (48, 96, 5), (52, 96, 6), (52, 112, 7),
    ] {
        assert!(!watch.frequent(cap, minors, fulls));
    }
    watch.capacity = 0; // idle reclaim
    assert!(!watch.frequent(52, 112, 8));
    assert!(!watch.frequent(52, 128, 9));
    assert!(watch.frequent(52, 144, 10));
    assert!(!watch.frequent(52, 208, 11));
    assert!(watch.frequent(52, 240, 13));
}

#[cfg(not(offscript_compact))]
#[test]
fn node_http_between_turn_gc_with_the_default_nursery() {
    const MIB: u32 = 1 << 20;
    let mut policy = BetweenTurnGc::new(65);
    let stats = |used, old, full| (used, 4 * MIB, old, 16 * MIB, 0, full);

    // A nearly full nursery still needs room for survivors. A later full
    // collection can reopen that room even with the same heap capacity.
    assert!(!policy.due(stats(4 * MIB, 8 * MIB, 1)));
    assert!(!policy.due(stats(3 * MIB, 3 * MIB, 2)));
    assert!(policy.due(stats(4 * MIB - 32 * 1024, 3 * MIB, 2)));
    assert!(!policy.due(stats(4 * MIB, 9 * MIB, 2)));
}

#[cfg(not(offscript_compact))]
#[test]
fn node_http_collects_between_turns_only_after_heap_growth() {
    const MIB: u32 = 1 << 20;
    let mut policy = BetweenTurnGc::new(32);
    let stats =
        |used, old: u32, capacity: u32, full| (used, 6 * MIB, old * MIB, capacity * MIB, 0, full);

    // Allow nursery exhaustion to trigger growth after startup.
    assert!(!policy.due(stats(6 * MIB, 17, 36, 1)));
    assert!(!policy.due(stats(0, 17, 60, 2)));
    assert!(!policy.due(stats(5 * MIB, 17, 60, 2)));
    // A 256 KiB turn does not warrant collecting with 512 KiB left.
    assert!(!policy.due(stats(21 * MIB / 4, 17, 60, 2)));
    assert!(!policy.due(stats(22 * MIB / 4, 17, 60, 2)));
    assert!(policy.due(stats(23 * MIB / 4, 17, 60, 2)));
    // Cancellation while giving the socket tasks a chance to run.
    assert!(policy.due(stats(23 * MIB / 4, 17, 60, 2)));
    // A minor reset the bump pointer and a large request almost filled
    // the new nursery. Use the new occupancy even when below the old one.
    assert!(policy.due((11 * MIB / 2, 6 * MIB, 17 * MIB, 60 * MIB, 1, 2)));
    // Promoted survivors do not change the last major live set.
    assert!(policy.due(stats(6 * MIB, 24, 60, 2)));
    assert!(!policy.due(stats(6 * MIB, 49, 60, 2)));
    assert!(!policy.due(stats(6 * MIB, 24, 60, 3)));
    assert!(policy.due(stats(6 * MIB, 24, 90, 3)));
    assert!(!policy.due((0, 0, 0, 0, 0, 0)));
}

#[test]
fn node_http_reply_headers_keep_duplicates_and_reject_invalid_fields() {
    let ReplyHeaders(builder, _) = serde_json::from_str(
        r#"[["set-cookie","a=1"],["Connection","keep-alive"],["Set-Cookie","b=2"],
            ["Content-Length","999"],["X-\u0061","quoted \"value\""]]"#,
    )
    .unwrap();
    let response = builder.body(()).unwrap();
    let headers = response.headers();
    assert_eq!(headers.len(), 3);
    assert_eq!(headers["x-a"], r#"quoted "value""#);
    let mut cookies = headers.get_all("set-cookie").iter();
    assert_eq!(cookies.next().unwrap(), "a=1");
    assert_eq!(cookies.next().unwrap(), "b=2");
    for packet in [r#"[["bad name","x"]]"#, r#"[["x","a\r\nb"]]"#] {
        let ReplyHeaders(builder, _) = serde_json::from_str(packet).unwrap();
        assert!(builder.body(()).is_err());
    }
    assert!(serde_json::from_str::<ReplyHeaders>(r#"[["x",42]]"#).is_err());
}

#[test]
fn node_http_head_block_matches_normal_headers() {
    let (status, reply) = head_block(
        b"HTTP/1.1 404 Gone: away\r\nX-Field:  a: b \r\nx-empty: \r\nConnection: close\r\n\r\n",
    )
    .unwrap();
    let response = reply.0.body(()).unwrap();
    assert_eq!(status, 404);
    assert_eq!(response.headers().len(), 2);
    assert_eq!(response.headers()["x-field"], " a: b ");
    assert_eq!(response.headers()["x-empty"], "");
    assert!(head_block(b"HTTP/1.1 200 OK\r\n\r\n").unwrap().1.0.body(()).unwrap().headers().is_empty());
    for bad in [
        "",
        "HTTP/1.1 200 OK",
        "HTTP/1.0 200 OK\r\n\r\n",
        "HTTP/1.1 2\r\n\r\n",
        "HTTP/1.1 2000 OK\r\n\r\n",
        "HTTP/1.1 200OK\r\n\r\n",
        "HTTP/1.1 200 OK\r\nx\r\n\r\n",
    ] {
        assert!(head_block(bad.as_bytes()).is_err(), "{bad:?}");
    }
    // An invalid field rejects the reply, not the packet, and stays rejected.
    for field in ["bad name: x", "x: a\rb", "x:y: z", ": x"] {
        let packet = format!("HTTP/1.1 200 OK\r\nx-a: 1\r\n{field}\r\nx-b: 2\r\n\r\n");
        let builder = head_block(packet.as_bytes()).unwrap().1.0;
        assert!(builder.headers_ref().is_none(), "{field:?}");
        assert!(builder.body(()).is_err(), "{field:?}");
    }
    let packet = "HTTP/1.1 200 OK\r\nx: \u{e9}: \u{20ac}\r\nX: 2\r\n\r\n";
    let response = head_block(packet.as_bytes()).unwrap().1.0.body(()).unwrap();
    let values: Vec<_> = response.headers().get_all("x").iter().map(|v| v.as_bytes()).collect();
    assert_eq!(values, ["\u{e9}: \u{20ac}".as_bytes(), b"2".as_slice()]);
}

#[test]
fn node_http_single_reply_field_matches_normal_headers() {
    for packet in [b"".as_slice(), b"Content-Length:999", b"Connection:close"] {
        let reply = simple_headers(packet).unwrap().0.body(()).unwrap();
        assert!(reply.headers().is_empty());
    }
    let reply = simple_headers(b"X-Field:  a:b ")
        .unwrap()
        .0
        .body(())
        .unwrap();
    assert_eq!(reply.headers()["x-field"], "  a:b ");
    assert!(simple_headers(b"malformed").is_err());
    for packet in [b"bad name:x".as_slice(), b"x:a\r\nb"] {
        assert!(simple_headers(packet).unwrap().0.body(()).is_err());
    }
}

#[test]
fn node_http_head_states_one_plain_length() {
    fn stated_length(op: i32, packet: &[u8]) -> Option<u64> {
        let reply = match op {
            46 => simple_headers(packet).ok()?,
            48 => head_block(packet).ok()?.1,
            _ => serde_json::from_slice::<(u32, u16, ReplyHeaders)>(packet).ok()?.2,
        };
        match reply.1 {
            RepresentationLength::Valid(n) => Some(n),
            _ => None,
        }
    }
    let json = |fields: &str| stated_length(31, format!("[7,200,{fields}]").as_bytes());
    assert_eq!(
        json(r#"[["x","1"],["Content-\u004cength","1234"]]"#),
        Some(1234)
    );
    assert_eq!(json(r#"[["content-length","0"]]"#), Some(0));
    assert_eq!(
        json(r#"[["content-length","18446744073709551615"]]"#),
        Some(u64::MAX)
    );
    assert_eq!(json("[]"), None);
    assert_eq!(json(r#"[["Transfer-Encoding","chunked"]]"#), None);
    // Two fields are refused even when they agree or only one is a number.
    for pair in [("5", "5"), ("5", "6"), ("x", "5"), ("5", "x")] {
        let (a, b) = pair;
        let fields = format!(r#"[["Content-Length","{a}"],["content-length","{b}"]]"#);
        assert_eq!(json(&fields), None, "{pair:?}");
    }
    for bad in [
        "",
        "+5",
        "-5",
        " 5",
        "5 ",
        "5, 5",
        "0x5",
        "5.0",
        "1e3",
        "\u{665}",
        "18446744073709551616",
    ] {
        assert_eq!(
            json(&format!(r#"[["Content-Length","{bad}"]]"#)),
            None,
            "{bad:?}"
        );
        let field = format!("Content-Length:{bad}");
        assert_eq!(stated_length(46, field.as_bytes()), None, "{bad:?}");
    }
    assert_eq!(stated_length(46, b"content-LENGTH:42"), Some(42));
    assert_eq!(stated_length(46, b"X-Length:42"), None);
    assert_eq!(stated_length(46, b""), None);
    let block =
        |fields: &str| stated_length(48, format!("HTTP/1.1 200 OK\r\n{fields}\r\n").as_bytes());
    assert_eq!(block("X: 1\r\nContent-Length: 42\r\n"), Some(42));
    assert_eq!(block("Content-Length: 42\r\ncontent-length: 42\r\n"), None);
    assert_eq!(block(""), None);
}
