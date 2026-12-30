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
    http::request::Parts,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{
    convert::Infallible,
    io,
    net::SocketAddr,
    pin::Pin,
    sync::atomic::{AtomicBool, AtomicU8, AtomicUsize},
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

// Bounded byte & frame window per active streaming response. Keeps slow
// consumers bounded to <= 64 KiB in flight while allowing ordinary < 32 KiB
// SSR responses and multi-chunk bursts to stream without cross-thread drain
// wakeups. Channel capacity reserves +1 slot for terminal Eof/Final.
const MAX_STREAM_WINDOW: usize = 64 * 1024;
const STREAM_HIGH_WATER: usize = 32 * 1024;
const STREAM_LOW_WATER: usize = 16 * 1024;
const STREAM_MAX_FRAMES: usize = 16;

pub(crate) enum StreamFrame {
    Data(Bytes),
    Final(Bytes),
    Eof,
}

pub(crate) struct StreamWindow {
    queued_bytes: AtomicUsize,
    queued_frames: AtomicUsize,
    waiting_drain: AtomicBool,
}

pub(crate) struct StreamBody {
    frames: mpsc::Receiver<StreamFrame>,
    ready: mpsc::Sender<()>,
    window: Arc<StreamWindow>,
    ended: bool,
}

// Ordinary end(bytes) replies use Full without allocating a channel. Box the
// streaming variant so ReplyBody stays as compact as Full<Bytes> on single-shot
// responses.
pub(crate) enum ReplyBody {
    Full(Full<Bytes>),
    Stream(Box<StreamBody>),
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
            Self::Stream(stream) => {
                if stream.ended {
                    return Poll::Ready(None);
                }
                match std::task::ready!(stream.frames.poll_recv(cx)) {
                    Some(StreamFrame::Data(bytes)) => {
                        let n = bytes.len();
                        let prev_bytes = stream.window.queued_bytes.fetch_sub(n, Ordering::SeqCst);
                        let prev_frames = stream.window.queued_frames.fetch_sub(1, Ordering::SeqCst);
                        let cur_bytes = prev_bytes - n;
                        let cur_frames = prev_frames - 1;
                        if cur_bytes <= STREAM_LOW_WATER
                            && cur_frames < STREAM_MAX_FRAMES
                            && stream.window.waiting_drain.load(Ordering::SeqCst)
                            && stream.window.waiting_drain.swap(false, Ordering::SeqCst)
                        {
                            let _ = stream.ready.try_send(());
                        }
                        Poll::Ready(Some(Ok(Frame::data(bytes))))
                    }
                    Some(StreamFrame::Final(bytes)) => {
                        stream.ended = true;
                        if bytes.is_empty() {
                            Poll::Ready(None)
                        } else {
                            Poll::Ready(Some(Ok(Frame::data(bytes))))
                        }
                    }
                    Some(StreamFrame::Eof) => {
                        stream.ended = true;
                        Poll::Ready(None)
                    }
                    None => Poll::Ready(Some(Err(io::ErrorKind::ConnectionAborted.into()))),
                }
            }
        }
    }
    fn is_end_stream(&self) -> bool {
        match self {
            Self::Full(full) => full.is_end_stream(),
            Self::Stream(stream) => stream.ended,
        }
    }
    fn size_hint(&self) -> SizeHint {
        match self {
            Self::Full(full) => full.size_hint(),
            Self::Stream(_) => SizeHint::default(),
        }
    }
}

enum Output {
    Head(oneshot::Sender<Reply>),
    Stream(Box<Stream>),
    Upgraded,
}
struct Stream {
    frames: mpsc::Sender<StreamFrame>,
    ready: mpsc::Receiver<()>,
    window: Arc<StreamWindow>,
    stalled: bool,
    idle: Pin<Box<Sleep>>,
}
impl Stream {
    fn open(timeout: Duration) -> (Box<Self>, ReplyBody) {
        let (frames, incoming) = mpsc::channel(STREAM_MAX_FRAMES + 1);
        let (ack, ready) = mpsc::channel(1);
        let window = Arc::new(StreamWindow {
            queued_bytes: AtomicUsize::new(0),
            queued_frames: AtomicUsize::new(0),
            waiting_drain: AtomicBool::new(false),
        });
        (
            Box::new(Self {
                frames,
                ready,
                window: window.clone(),
                stalled: false,
                idle: Box::pin(tokio::time::sleep(timeout)),
            }),
            ReplyBody::Stream(Box::new(StreamBody {
                frames: incoming,
                ready: ack,
                window,
                ended: false,
            })),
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
    active_listener: u64,
    pending: PendingTable,
    // Connections whose Socket the guest may hold, by Link ID.
    open: BTreeMap<u64, (TcpId, Arc<Link>)>,
    // Wake all connections once on shutdown. Each close re-enters the driver.
    flushing: bool,
    upgraded: usize,
    // One synchronous callback can request the full listener packet if
    // its lightweight dispatch guards no longer hold. Never keep it over
    // a microtask checkpoint or until the response arrives.
    simple_meta: Option<SimpleMeta>,
    // Bounded 1-entry cache for the current second's formatted Date header
    // value, avoiding per-response HeaderValue allocation on op 48.
    cached_date: Option<CachedDate>,
    // Bounded 2-entry cache for pre-parsed HTTP response heads (op 48 / op 50),
    // skipping per-response CRLF parsing, HeaderMap alloc, and SipHash on hit.
    reply_heads: Option<Box<[Option<CachedReplyHead>; 2]>>,
    reply_head_next: u8,
}
struct CachedDate {
    bytes: [u8; 32],
    len: u8,
    value: hyper::header::HeaderValue,
}
struct CachedReplyHead {
    raw: [u8; 256],
    raw_len: u16,
    status: hyper::StatusCode,
    headers: hyper::HeaderMap,
    length: RepresentationLength,
}

enum TakeHead {
    Missing,
    AlreadySent,
    Taken(Pending),
}

// Direct-indexed 256-slot table with 4x64-bit occupancy mask for O(1) zero-alloc
// request ticket insert/lookup/retire and bitmask-driven polling in `progress`,
// with a BTreeMap overflow fallback if two concurrent tickets collide mod 256.
pub(super) struct PendingTable {
    slots: Box<[Option<(u32, Pending)>; 256]>,
    mask: [u64; 4],
    overflow: BTreeMap<u32, Pending>,
    len: usize,
}
impl Default for PendingTable {
    fn default() -> Self {
        Self {
            slots: Box::new(std::array::from_fn(|_| None)),
            mask: [0; 4],
            overflow: BTreeMap::new(),
            len: 0,
        }
    }
}
impl PendingTable {
    #[inline]
    fn is_empty(&self) -> bool {
        self.len == 0
    }
    #[inline]
    fn len(&self) -> usize {
        self.len
    }
    #[inline]
    pub(super) fn get_mut(&mut self, rid: &u32) -> Option<&mut Pending> {
        let idx = (*rid as usize) & 255;
        if let Some((k, v)) = &mut self.slots[idx]
            && *k == *rid
        {
            return Some(v);
        }
        if !self.overflow.is_empty() {
            return self.overflow.get_mut(rid);
        }
        None
    }
    #[inline]
    fn remove(&mut self, rid: &u32) -> Option<Pending> {
        let idx = (*rid as usize) & 255;
        if self.slots[idx].as_ref().is_some_and(|(k, _)| *k == *rid) {
            let (_, v) = self.slots[idx].take().unwrap();
            self.mask[idx >> 6] &= !(1u64 << (idx & 63));
            self.len -= 1;
            return Some(v);
        }
        if !self.overflow.is_empty()
            && let Some(v) = self.overflow.remove(rid)
        {
            self.len -= 1;
            return Some(v);
        }
        None
    }
    #[inline]
    fn take_head(&mut self, rid: u32) -> TakeHead {
        let idx = (rid as usize) & 255;
        if let Some((k, v)) = &self.slots[idx]
            && *k == rid
        {
            if !matches!(v.reply, Output::Head(_)) {
                return TakeHead::AlreadySent;
            }
            let (_, v) = self.slots[idx].take().unwrap();
            self.mask[idx >> 6] &= !(1u64 << (idx & 63));
            self.len -= 1;
            return TakeHead::Taken(v);
        }
        if !self.overflow.is_empty() {
            let std::collections::btree_map::Entry::Occupied(entry) = self.overflow.entry(rid)
            else {
                return TakeHead::Missing;
            };
            if !matches!(entry.get().reply, Output::Head(_)) {
                return TakeHead::AlreadySent;
            }
            self.len -= 1;
            return TakeHead::Taken(entry.remove());
        }
        TakeHead::Missing
    }
    #[inline]
    fn insert_next(&mut self, rid: &mut u32, value: Pending) {
        let mut value = Some(value);
        loop {
            *rid = if *rid >= i32::MAX as u32 { 1 } else { *rid + 1 };
            let idx = (*rid as usize) & 255;
            if self.slots[idx].is_none() {
                self.slots[idx] = Some((*rid, value.take().unwrap()));
                self.mask[idx >> 6] |= 1u64 << (idx & 63);
                self.len += 1;
                return;
            }
            if self.slots[idx].as_ref().unwrap().0 != *rid && !self.overflow.contains_key(rid) {
                self.overflow.insert(*rid, value.take().unwrap());
                self.len += 1;
                return;
            }
        }
    }
    fn any_for_listener(&self, id: TcpId) -> bool {
        for (word_idx, &word) in self.mask.iter().enumerate() {
            let mut w = word;
            while w != 0 {
                let b = w.trailing_zeros() as usize;
                w &= w - 1;
                if let Some((_, p)) = &self.slots[(word_idx << 6) | b]
                    && p.listener == id
                {
                    return true;
                }
            }
        }
        !self.overflow.is_empty() && self.overflow.values().any(|p| p.listener == id)
    }
}

thread_local! {
    static META_POOL: std::cell::RefCell<Vec<Vec<u8>>> = const { std::cell::RefCell::new(Vec::new()) };
    static REPLY_SLAB: std::cell::RefCell<bytes::BytesMut> =
        std::cell::RefCell::new(bytes::BytesMut::with_capacity(8192));
}

#[inline]
fn take_meta_buf(min_cap: usize) -> Vec<u8> {
    if min_cap <= 4096
        && let Some(mut buf) = META_POOL.with(|pool| pool.borrow_mut().pop())
    {
        buf.clear();
        if buf.capacity() < min_cap {
            buf.reserve(min_cap - buf.len());
        }
        return buf;
    }
    Vec::with_capacity(min_cap)
}

#[inline]
fn recycle_meta_buf(mut buf: Vec<u8>) {
    let cap = buf.capacity();
    if (64..=4096).contains(&cap) {
        buf.clear();
        META_POOL.with(|pool| {
            let mut pool = pool.borrow_mut();
            if pool.len() < 16 {
                pool.push(buf);
            }
        });
    }
}

#[inline]
fn copy_guest_bytes_pooled<T: Host>(
    caller: &mut Caller<'_, T>,
    storage: Option<Rooted<AnyRef>>,
    offset: i32,
    length: i32,
    max_len: usize,
) -> wasmtime::Result<Bytes> {
    with_guest_bytes(caller, storage, offset, length, max_len, |slice| {
        if slice.is_empty() {
            return Bytes::new();
        }
        if slice.len() <= 2048 {
            return REPLY_SLAB.with(|cell| {
                let mut slab = cell.borrow_mut();
                if slab.capacity() - slab.len() < slice.len() {
                    let _ = slab.try_reclaim(8192);
                    if slab.capacity() - slab.len() < slice.len() {
                        *slab = bytes::BytesMut::with_capacity(8192);
                    }
                }
                slab.extend_from_slice(slice);
                slab.split_to(slice.len()).freeze()
            });
        }
        Bytes::copy_from_slice(slice)
    })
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
    #[inline]
    fn can_release(&self, id: TcpId) -> bool {
        if self.active_listener == id.raw() {
            return false;
        }
        !self.listening.contains_key(&id.raw())
            && !self.pending.any_for_listener(id)
            && !self.open.values().any(|(listener, _)| *listener == id)
    }
}
struct Listener {
    address: SocketAddr,
    flat_headers: bool,
    simple_requests: bool,
    connections: bool,
    binary_requests: bool,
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
    #[serde(default)]
    binary_requests: bool,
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
    servers.active_listener = id.raw();
    servers.listening.insert(
        id.raw(),
        Listener {
            address,
            flat_headers: opts.flat_headers,
            simple_requests: opts.simple_requests,
            connections: opts.connections,
            binary_requests: opts.binary_requests,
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
#[derive(Clone, Copy, Default)]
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

/// Fast static HeaderName lookup for frequent response headers, falling back
/// to `HeaderName::from_bytes` for everything else.
fn parse_header_name(key: &str) -> Result<hyper::header::HeaderName, hyper::header::InvalidHeaderName> {
    use hyper::header;
    match key.len() {
        4 => {
            if key.eq_ignore_ascii_case("date") {
                return Ok(header::DATE);
            }
            if key.eq_ignore_ascii_case("etag") {
                return Ok(header::ETAG);
            }
            if key.eq_ignore_ascii_case("vary") {
                return Ok(header::VARY);
            }
        }
        8 if key.eq_ignore_ascii_case("location") => return Ok(header::LOCATION),
        10 if key.eq_ignore_ascii_case("set-cookie") => return Ok(header::SET_COOKIE),
        12 if key.eq_ignore_ascii_case("content-type") => return Ok(header::CONTENT_TYPE),
        13 if key.eq_ignore_ascii_case("cache-control") => return Ok(header::CACHE_CONTROL),
        16 if key.eq_ignore_ascii_case("content-encoding") => return Ok(header::CONTENT_ENCODING),
        _ => {}
    }
    header::HeaderName::from_bytes(key.as_bytes())
}

fn static_header_value_bytes(value: &[u8]) -> Option<hyper::header::HeaderValue> {
    use hyper::header::HeaderValue;
    match value {
        b"application/json" => Some(HeaderValue::from_static("application/json")),
        b"application/json; charset=utf-8" => {
            Some(HeaderValue::from_static("application/json; charset=utf-8"))
        }
        b"text/plain" => Some(HeaderValue::from_static("text/plain")),
        b"text/plain; charset=utf-8" => {
            Some(HeaderValue::from_static("text/plain; charset=utf-8"))
        }
        b"text/html; charset=utf-8" => Some(HeaderValue::from_static("text/html; charset=utf-8")),
        b"text/event-stream" => Some(HeaderValue::from_static("text/event-stream")),
        _ => None,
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
        parse_header_name(key),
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

fn append_field_cached(
    builder: &mut hyper::http::response::Builder,
    key: &str,
    value: &str,
    cached_date: &mut Option<CachedDate>,
) {
    let Some(fields) = builder.headers_mut() else {
        return;
    };
    let Ok(name) = parse_header_name(key) else {
        *builder = std::mem::take(builder).header("", "");
        return;
    };
    let header_value = if name == hyper::header::DATE && value.len() <= 32 {
        let raw = value.as_bytes();
        if let Some(cached) = cached_date.as_ref()
            && &cached.bytes[..cached.len as usize] == raw
        {
            Ok(cached.value.clone())
        } else {
            hyper::header::HeaderValue::from_bytes(raw).map(|v| {
                let mut bytes = [0u8; 32];
                bytes[..raw.len()].copy_from_slice(raw);
                *cached_date = Some(CachedDate {
                    bytes,
                    len: raw.len() as u8,
                    value: v.clone(),
                });
                v
            })
        }
    } else if let Some(v) = static_header_value_bytes(value.as_bytes()) {
        Ok(v)
    } else {
        hyper::header::HeaderValue::from_bytes(value.as_bytes())
    };
    let added = match header_value {
        Ok(value) => fields.try_append(name, value).is_ok(),
        Err(_) => false,
    };
    if !added {
        *builder = std::mem::take(builder).header("", "");
    }
}

fn transport_header(key: &str) -> bool {
    match key.len() {
        7 => key.eq_ignore_ascii_case("upgrade") || key.eq_ignore_ascii_case("trailer"),
        10 => key.eq_ignore_ascii_case("connection") || key.eq_ignore_ascii_case("keep-alive"),
        14 => key.eq_ignore_ascii_case("content-length"),
        17 => key.eq_ignore_ascii_case("transfer-encoding"),
        _ => false,
    }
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
#[cfg(test)]
fn head_block(bytes: &[u8]) -> wasmtime::Result<(u16, ReplyHeaders)> {
    head_block_cached(bytes, &mut None)
}

#[inline]
fn split_crlf(bytes: &[u8]) -> (&[u8], Option<&[u8]>) {
    let mut from = 0;
    while let Some(rel) = memchr::memchr(b'\r', &bytes[from..]) {
        let at = from + rel;
        if bytes.get(at + 1) == Some(&b'\n') {
            return (&bytes[..at], Some(&bytes[at + 2..]));
        }
        from = at + 1;
    }
    (bytes, None)
}

#[inline]
fn split_colon_space(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut from = 0;
    while let Some(rel) = memchr::memchr(b':', &line[from..]) {
        let at = from + rel;
        if line.get(at + 1) == Some(&b' ') {
            return Some((&line[..at], &line[at + 2..]));
        }
        from = at + 1;
    }
    None
}

fn head_block_cached(
    bytes: &[u8],
    cached_date: &mut Option<CachedDate>,
) -> wasmtime::Result<(u16, ReplyHeaders)> {
    let invalid = || wasmtime::format_err!("Invalid HTTP response head");
    let body = bytes.strip_suffix(b"\r\n\r\n").ok_or_else(invalid)?;
    let (head_line, mut rest) = split_crlf(body);
    if head_line.len() < 13 || &head_line[..9] != b"HTTP/1.1 " || head_line[12] != b' ' {
        return Err(invalid());
    }
    let (d0, d1, d2) = (head_line[9], head_line[10], head_line[11]);
    if !d0.is_ascii_digit() || !d1.is_ascii_digit() || !d2.is_ascii_digit() {
        return Err(invalid());
    }
    let status = u16::from(d0 - b'0') * 100 + u16::from(d1 - b'0') * 10 + u16::from(d2 - b'0');
    if status < 100 {
        return Err(invalid());
    }
    if !head_line[13..].is_ascii() {
        let _ = std::str::from_utf8(&head_line[13..])?;
    }
    let mut builder = Response::builder();
    if let Some(fields) = builder.headers_mut() {
        fields.reserve(4);
    }
    let mut length = RepresentationLength::default();
    while let Some(rem) = rest {
        let line;
        (line, rest) = split_crlf(rem);
        let (key_bytes, val_bytes) = split_colon_space(line).ok_or_else(invalid)?;
        if key_bytes == b"Date" && val_bytes.len() <= 32 && val_bytes.is_ascii() {
            if let Some(fields) = builder.headers_mut() {
                let header_value = if let Some(cached) = cached_date.as_ref()
                    && &cached.bytes[..cached.len as usize] == val_bytes
                {
                    Ok(cached.value.clone())
                } else {
                    hyper::header::HeaderValue::from_bytes(val_bytes).map(|v| {
                        let mut buf = [0u8; 32];
                        buf[..val_bytes.len()].copy_from_slice(val_bytes);
                        *cached_date = Some(CachedDate {
                            bytes: buf,
                            len: val_bytes.len() as u8,
                            value: v.clone(),
                        });
                        v
                    })
                };
                let added = match header_value {
                    Ok(v) => fields.try_append(hyper::header::DATE, v).is_ok(),
                    Err(_) => false,
                };
                if !added {
                    builder = std::mem::take(&mut builder).header("", "");
                }
            }
            continue;
        }
        if key_bytes.eq_ignore_ascii_case(b"content-type")
            && let Some(v) = static_header_value_bytes(val_bytes)
        {
            if let Some(fields) = builder.headers_mut()
                && fields.try_append(hyper::header::CONTENT_TYPE, v).is_err()
            {
                builder = std::mem::take(&mut builder).header("", "");
            }
            continue;
        }
        let key = std::str::from_utf8(key_bytes)?;
        let value = std::str::from_utf8(val_bytes)?;
        if !transport_header(key) {
            append_field_cached(&mut builder, key, value, cached_date);
        } else {
            length.observe(key, val_bytes);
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

fn start_stream_reply<T: Host>(
    caller: &mut Caller<'_, T>,
    rid: u32,
    status: u16,
    builder: hyper::http::response::Builder,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
    let Some(servers) = io.listeners.as_mut() else {
        return fail_i31(caller, "EACCES", "Listener unavailable");
    };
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
    if (200..600).contains(&status) && builder.headers_ref().is_some() {
        let (stream, body) = Stream::open(request.timeout);
        let Output::Head(tx) = std::mem::replace(&mut request.reply, Output::Stream(stream))
        else {
            unreachable!()
        };
        request.upgrade = None;
        if tx.send(builder.body(body)?).is_err() {
            return fail_i31(caller, "EPIPE", "HTTP response closed");
        }
        return Ok(None);
    }
    let Pending { listener, .. } = servers.retire(rid).unwrap();
    if servers.can_release(listener) {
        io.sockets.remove(&listener);
    }
    fail_i31(caller, "EINVAL", "Invalid HTTP response headers")
}

enum ParsedHead {
    Cached(usize),
    Builder(u16, ReplyHeaders),
}

fn try_lookup_or_cache_reply_head(
    bytes: &[u8],
    cached_date: &mut Option<CachedDate>,
    reply_heads: &mut Option<Box<[Option<CachedReplyHead>; 2]>>,
    next_slot: &mut u8,
) -> wasmtime::Result<ParsedHead> {
    if bytes.len() <= 256 {
        if let Some(slots) = reply_heads.as_ref() {
            if slots[0]
                .as_ref()
                .is_some_and(|e| e.raw_len as usize == bytes.len() && &e.raw[..bytes.len()] == bytes)
            {
                return Ok(ParsedHead::Cached(0));
            }
            if slots[1]
                .as_ref()
                .is_some_and(|e| e.raw_len as usize == bytes.len() && &e.raw[..bytes.len()] == bytes)
            {
                return Ok(ParsedHead::Cached(1));
            }
        }
        let (status, ReplyHeaders(builder, length)) = head_block_cached(bytes, cached_date)?;
        if (200..600).contains(&status) && builder.headers_ref().is_some() {
            let (parts, ()) = builder.status(status).body(())?.into_parts();
            let slots = reply_heads.get_or_insert_with(|| Box::new([None, None]));
            let idx = (*next_slot & 1) as usize;
            *next_slot = (*next_slot + 1) & 1;
            let mut raw = [0u8; 256];
            raw[..bytes.len()].copy_from_slice(bytes);
            slots[idx] = Some(CachedReplyHead {
                raw,
                raw_len: bytes.len() as u16,
                status: parts.status,
                headers: parts.headers,
                length,
            });
            return Ok(ParsedHead::Cached(idx));
        }
        return Ok(ParsedHead::Builder(status, ReplyHeaders(builder, length)));
    }
    let (status, headers) = head_block_cached(bytes, cached_date)?;
    Ok(ParsedHead::Builder(status, headers))
}

fn start_stream_reply_cached<T: Host>(
    caller: &mut Caller<'_, T>,
    rid: u32,
    head_idx: usize,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
    let Some(servers) = io.listeners.as_mut() else {
        return fail_i31(caller, "EACCES", "Listener unavailable");
    };
    let (status, mut headers) = {
        let entry = servers.reply_heads.as_ref().unwrap()[head_idx]
            .as_ref()
            .unwrap();
        (entry.status, entry.headers.clone())
    };
    let Some(request) = servers.pending.get_mut(&rid) else {
        return fail_i31(caller, "EPIPE", "HTTP response closed");
    };
    if !matches!(request.reply, Output::Head(_)) {
        return fail_i31(caller, "EINVAL", "Already sent HTTP headers");
    }
    if request.upgrade.is_some() {
        let guest = std::mem::take(&mut headers);
        headers.insert(
            hyper::header::CONNECTION,
            hyper::header::HeaderValue::from_static("close"),
        );
        headers.extend(guest);
    }
    let (stream, body) = Stream::open(request.timeout);
    let Output::Head(tx) = std::mem::replace(&mut request.reply, Output::Stream(stream)) else {
        unreachable!()
    };
    request.upgrade = None;
    let mut res = Response::new(body);
    *res.status_mut() = status;
    *res.headers_mut() = headers;
    if tx.send(res).is_err() {
        return fail_i31(caller, "EPIPE", "HTTP response closed");
    }
    Ok(None)
}

/// Zero-JSON streaming header commit (`op == 50`) using `res._header` and `cached_date`.
pub(super) fn reply_stream_head<T: Host>(
    caller: &mut Caller<'_, T>,
    rid: u32,
    data: Option<Rooted<AnyRef>>,
    off: i32,
    len: i32,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    let (enabled, mut cached_date, mut reply_heads, mut next_slot) = match caller
        .data_mut()
        .offscript_mut()
        .node_state_mut()
        .io
        .listeners
        .as_mut()
    {
        Some(servers) => (
            true,
            servers.cached_date.take(),
            servers.reply_heads.take(),
            servers.reply_head_next,
        ),
        None => (false, None, None, 0),
    };
    let decoded = with_guest_bytes(caller, data, off, len, MAX_META_BYTES, |bytes| {
        enabled.then(|| {
            try_lookup_or_cache_reply_head(
                bytes,
                &mut cached_date,
                &mut reply_heads,
                &mut next_slot,
            )
        })
    })?;
    let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
    let (Some(head), Some(servers)) = (decoded, io.listeners.as_mut()) else {
        return fail_i31(caller, "EACCES", "Listener unavailable");
    };
    servers.cached_date = cached_date;
    servers.reply_heads = reply_heads;
    servers.reply_head_next = next_slot;
    match head {
        Ok(ParsedHead::Cached(idx)) => start_stream_reply_cached(caller, rid, idx),
        Ok(ParsedHead::Builder(status, ReplyHeaders(builder, _))) => {
            start_stream_reply(caller, rid, status, builder)
        }
        Err(_) => {
            if let Some(Pending { listener, .. }) = servers.retire(rid)
                && servers.can_release(listener)
            {
                io.sockets.remove(&listener);
            }
            fail_i31(caller, "EINVAL", "Invalid HTTP response headers")
        }
    }
}

enum DecodedReply {
    Cached(u32, usize),
    Builder(u32, u16, ReplyHeaders),
}

pub(super) fn reply<T: Host>(
    caller: &mut Caller<'_, T>,
    op: i32,
    (meta, start, size): (Option<Rooted<AnyRef>>, i32, i32),
    data: Option<Rooted<AnyRef>>,
    off: i32,
    len: i32,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    let (enabled, mut cached_date, mut reply_heads, mut next_slot) = match caller
        .data_mut()
        .offscript_mut()
        .node_state_mut()
        .io
        .listeners
        .as_mut()
    {
        Some(servers) => {
            if op == 48 {
                (
                    true,
                    servers.cached_date.take(),
                    servers.reply_heads.take(),
                    servers.reply_head_next,
                )
            } else {
                (true, None, None, 0)
            }
        }
        None => (false, None, None, 0),
    };
    // Operations 46 and 48 use a fresh, zero-offset header packet and transmit
    // the ticket in the otherwise unused offset. The ordinary HTTP host
    // adds Date unless the application supplied one.
    let offset = if matches!(op, 46 | 48) { 0 } else { start };
    let decoded = with_guest_bytes(caller, meta, offset, size, MAX_META_BYTES, |bytes| {
        enabled.then(|| -> wasmtime::Result<DecodedReply> {
            if op == 46 {
                Ok(DecodedReply::Builder(start as u32, 200, simple_headers(bytes)?))
            } else if op == 48 {
                match try_lookup_or_cache_reply_head(
                    bytes,
                    &mut cached_date,
                    &mut reply_heads,
                    &mut next_slot,
                )? {
                    ParsedHead::Cached(idx) => Ok(DecodedReply::Cached(start as u32, idx)),
                    ParsedHead::Builder(status, headers) => {
                        Ok(DecodedReply::Builder(start as u32, status, headers))
                    }
                }
            } else {
                let (rid, status, headers): (u32, u16, ReplyHeaders) =
                    serde_json::from_slice(bytes)?;
                Ok(DecodedReply::Builder(rid, status, headers))
            }
        })
    })?;
    let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
    let (Some(head), Some(servers)) = (decoded, io.listeners.as_mut()) else {
        return fail_i31(caller, "EACCES", "Listener unavailable");
    };
    if op == 48 {
        servers.cached_date = cached_date;
        servers.reply_heads = reply_heads;
        servers.reply_head_next = next_slot;
    }
    match head? {
        DecodedReply::Cached(rid, head_idx) => {
            let Pending {
                listener,
                head_request,
                reply: Output::Head(tx),
                upgrade,
                ..
            } = (match servers.pending.take_head(rid) {
                TakeHead::Missing => return fail_i31(caller, "EPIPE", "HTTP response closed"),
                TakeHead::AlreadySent => {
                    return fail_i31(caller, "EINVAL", "Already sent HTTP headers");
                }
                TakeHead::Taken(p) => p,
            })
            else {
                unreachable!()
            };
            if servers.can_release(listener) {
                io.sockets.remove(&listener);
            }
            if !tx.is_closed() {
                let bytes = copy_guest_bytes_pooled(caller, data, off, len, MAX_DELIVER_CHUNK)?;
                let (status, mut headers, length) = {
                    let servers = caller
                        .data_mut()
                        .offscript_mut()
                        .node_state_mut()
                        .io
                        .listeners
                        .as_ref()
                        .unwrap();
                    let entry = servers.reply_heads.as_ref().unwrap()[head_idx]
                        .as_ref()
                        .unwrap();
                    (entry.status, entry.headers.clone(), entry.length)
                };
                if upgrade.is_some() {
                    let guest = std::mem::take(&mut headers);
                    headers.insert(
                        hyper::header::CONNECTION,
                        hyper::header::HeaderValue::from_static("close"),
                    );
                    headers.extend(guest);
                }
                if head_request
                    && bytes.is_empty()
                    && !matches!(status.as_u16(), 204 | 205)
                    && let RepresentationLength::Valid(n) = length
                {
                    headers.insert(
                        hyper::header::CONTENT_LENGTH,
                        hyper::header::HeaderValue::from(n),
                    );
                }
                let mut res = Response::new(ReplyBody::full(bytes));
                *res.status_mut() = status;
                *res.headers_mut() = headers;
                let _ = tx.send(res);
            }
            Ok(None)
        }
        DecodedReply::Builder(rid, status, ReplyHeaders(builder, length)) => {
            if op == 35 {
                return start_stream_reply(caller, rid, status, builder);
            }
            let Pending {
                listener,
                head_request,
                reply: Output::Head(tx),
                upgrade,
                ..
            } = (match servers.pending.take_head(rid) {
                TakeHead::Missing => return fail_i31(caller, "EPIPE", "HTTP response closed"),
                TakeHead::AlreadySent => {
                    return fail_i31(caller, "EINVAL", "Already sent HTTP headers");
                }
                TakeHead::Taken(p) => p,
            })
            else {
                unreachable!()
            };
            if servers.can_release(listener) {
                io.sockets.remove(&listener);
            }
            let mut builder = builder.status(status);
            if upgrade.is_some()
                && let Some(fields) = builder.headers_mut()
            {
                let guest = std::mem::take(fields);
                fields.insert(
                    hyper::header::CONNECTION,
                    hyper::header::HeaderValue::from_static("close"),
                );
                fields.extend(guest);
            }
            if !tx.is_closed() && (200..600).contains(&status) && builder.headers_ref().is_some() {
                let bytes = copy_guest_bytes_pooled(caller, data, off, len, MAX_DELIVER_CHUNK)?;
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
                let _ = tx.send(builder.body(ReplyBody::full(bytes))?);
            }
            Ok(None)
        }
    }
}

/// Fast zero-JSON control path for integer request tickets (ops 34, 36, 37, 38, 39).
pub(super) fn control_rid<T: Host>(
    caller: &mut Caller<'_, T>,
    op: i32,
    rid: u32,
    data: Option<Rooted<AnyRef>>,
    off: i32,
    len: i32,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    if op == 36 {
        let bytes = copy_guest_bytes_pooled(caller, data, off, len, MAX_DELIVER_CHUNK)?;
        let chunk_len = bytes.len();
        let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
        if let Some(Pending {
            reply: Output::Stream(stream),
            timeout,
            ..
        }) = io.listeners.as_mut().and_then(|s| s.pending.get_mut(&rid))
        {
            if stream.stalled {
                return fail_i31(caller, "EAGAIN", "Wait for HTTP drain before writing");
            }
            let timeout = *timeout;
            // Strict <= 64 KiB in-flight window check before enqueuing.
            let cur_bytes = stream.window.queued_bytes.load(Ordering::Acquire);
            let cur_frames = stream.window.queued_frames.load(Ordering::Acquire);
            if (cur_bytes > 0 && cur_bytes + chunk_len > MAX_STREAM_WINDOW)
                || cur_frames >= STREAM_MAX_FRAMES
            {
                stream.window.waiting_drain.store(true, Ordering::SeqCst);
                let cur_bytes = stream.window.queued_bytes.load(Ordering::SeqCst);
                let cur_frames = stream.window.queued_frames.load(Ordering::SeqCst);
                if !((cur_bytes == 0 || cur_bytes + chunk_len <= MAX_STREAM_WINDOW)
                    && cur_frames < STREAM_MAX_FRAMES
                    && stream.window.waiting_drain.swap(false, Ordering::SeqCst))
                {
                    stream.stalled = true;
                    return Ok(Some(AnyRef::from_i31(caller, I31::wrapping_i32(2))));
                }
            }
            let prev_bytes = stream.window.queued_bytes.fetch_add(chunk_len, Ordering::SeqCst);
            let prev_frames = stream.window.queued_frames.fetch_add(1, Ordering::SeqCst);
            // A closed receiver also closes the credit channel, waking the
            // driver to notify JS. Never block the Store on network progress.
            if stream.frames.try_send(StreamFrame::Data(bytes)).is_err() {
                stream.window.queued_bytes.fetch_sub(chunk_len, Ordering::SeqCst);
                stream.window.queued_frames.fetch_sub(1, Ordering::SeqCst);
                return fail_i31(caller, "EPIPE", "HTTP response closed");
            }
            stream.idle.as_mut().reset(Instant::now() + timeout);
            if prev_bytes + chunk_len >= STREAM_HIGH_WATER || prev_frames + 1 >= STREAM_MAX_FRAMES {
                stream.window.waiting_drain.store(true, Ordering::SeqCst);
                let cur_bytes = stream.window.queued_bytes.load(Ordering::SeqCst);
                let cur_frames = stream.window.queued_frames.load(Ordering::SeqCst);
                if cur_bytes <= STREAM_LOW_WATER
                    && cur_frames < STREAM_MAX_FRAMES
                    && stream.window.waiting_drain.swap(false, Ordering::SeqCst)
                {
                    return Ok(Some(AnyRef::from_i31(caller, I31::wrapping_i32(1))));
                }
                stream.stalled = true;
                return Ok(Some(AnyRef::from_i31(caller, I31::wrapping_i32(0))));
            }
            return Ok(Some(AnyRef::from_i31(caller, I31::wrapping_i32(1))));
        }
        return fail_i31(caller, "EPIPE", "HTTP response closed");
    }
    if op == 39 {
        let bytes = copy_guest_bytes_pooled(caller, data, off, len, MAX_DELIVER_CHUNK)?;
        let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
        let Some(servers) = io.listeners.as_mut() else {
            return fail_i31(caller, "EACCES", "Listener unavailable");
        };
        if let Some(request) = servers.retire(rid) {
            if servers.can_release(request.listener) {
                io.sockets.remove(&request.listener);
            }
            if let Output::Stream(stream) = request.reply {
                let frame = if bytes.is_empty() {
                    StreamFrame::Eof
                } else {
                    StreamFrame::Final(bytes)
                };
                let _ = stream.frames.try_send(frame);
            }
        }
        return Ok(None);
    }
    let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
    let Some(servers) = io.listeners.as_mut() else {
        return fail_i31(caller, "EACCES", "Listener unavailable");
    };
    match op {
        34 => {
            if let Some(input) = servers.pending.get_mut(&rid).and_then(|p| p.input.as_mut()) {
                input.pull = true;
            } else {
                return fail_i31(caller, "EPIPE", "HTTP request closed");
            }
        }
        37 | 38 => {
            if let Some(request) = servers.retire(rid) {
                if servers.can_release(request.listener) {
                    io.sockets.remove(&request.listener);
                }
                if op == 37
                    && let Output::Stream(stream) = request.reply
                {
                    let _ = stream.frames.try_send(StreamFrame::Eof);
                }
            }
        }
        _ => unreachable!(),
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
    if matches!(op, 34 | 36 | 37 | 38 | 39) {
        let rid: u32 = serde_json::from_slice(meta)?;
        return control_rid(caller, op, rid, data, off, len);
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
            let out = alloc_guest_bytes(caller, &meta.bytes);
            recycle_meta_buf(meta.bytes);
            return out;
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
            if servers.listening.remove(&id).is_some() {
                if servers.active_listener == id {
                    servers.active_listener = servers.listening.keys().next().copied().unwrap_or(0);
                }
                if servers.can_release(TcpId(id)) {
                    io.sockets.remove(&TcpId(id));
                }
            }
        }
        33 => {
            let (id, referenced): (u64, bool) = serde_json::from_slice(meta)?;
            if let Some(server) = servers.listening.get_mut(&id) {
                server.referenced = referenced;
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
    simple: Option<Box<str>>,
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
// nested header pairs. New listeners opt into the rawHeaders layout and
// compact binary request packets.
#[derive(Clone, Copy)]
struct RequestTarget {
    id: TcpId,
    flat_headers: bool,
    simple_requests: bool,
    connections: bool,
    binary_requests: bool,
}

const BINARY_REQUEST_TAG: u8 = 0x01;

fn method_code(method: &hyper::Method) -> u8 {
    match *method {
        hyper::Method::GET => 1,
        hyper::Method::POST => 2,
        hyper::Method::HEAD => 3,
        hyper::Method::PUT => 4,
        hyper::Method::DELETE => 5,
        hyper::Method::OPTIONS => 6,
        hyper::Method::PATCH => 7,
        _ => 0,
    }
}

fn format_ip(ip: std::net::IpAddr, buf: &mut [u8; 45]) -> usize {
    use std::io::Write;
    match ip {
        std::net::IpAddr::V4(v4) => {
            let octets = v4.octets();
            if octets == [127, 0, 0, 1] {
                buf[..9].copy_from_slice(b"127.0.0.1");
                return 9;
            }
            let mut at = 0;
            for (i, &octet) in octets.iter().enumerate() {
                if i != 0 {
                    buf[at] = b'.';
                    at += 1;
                }
                if octet >= 100 {
                    buf[at] = b'0' + octet / 100;
                    buf[at + 1] = b'0' + (octet / 10) % 10;
                    buf[at + 2] = b'0' + octet % 10;
                    at += 3;
                } else if octet >= 10 {
                    buf[at] = b'0' + octet / 10;
                    buf[at + 1] = b'0' + octet % 10;
                    at += 2;
                } else {
                    buf[at] = b'0' + octet;
                    at += 1;
                }
            }
            at
        }
        std::net::IpAddr::V6(v6) => {
            let mut out = &mut buf[..];
            write!(&mut out, "{v6}").expect("format IPv6 to stack buffer");
            45 - out.len()
        }
    }
}

/// 1-based token IDs (`1..=32`) for the 32 standard lowercase HTTP header names,
/// matching `STD_HEADER_NAMES` in `src/ecmascript/node_http_open.rs`.
#[inline]
fn std_header_name_id(key: &str) -> u8 {
    match key.len() {
        2 => {
            if key == "te" {
                29
            } else {
                0
            }
        }
        3 => {
            if key == "via" {
                31
            } else {
                0
            }
        }
        4 => match key {
            "host" => 1,
            "vary" => 30,
            _ => 0,
        },
        5 => {
            if key == "range" {
                28
            } else {
                0
            }
        }
        6 => match key {
            "accept" => 4,
            "cookie" => 9,
            "origin" => 12,
            "pragma" => 27,
            "expect" => 32,
            _ => 0,
        },
        7 => match key {
            "referer" => 13,
            "upgrade" => 17,
            _ => 0,
        },
        9 => {
            if key == "x-real-ip" {
                22
            } else {
                0
            }
        }
        10 => match key {
            "connection" => 2,
            "user-agent" => 3,
            "set-cookie" => 18,
            _ => 0,
        },
        12 => {
            if key == "content-type" {
                7
            } else {
                0
            }
        }
        13 => match key {
            "authorization" => 10,
            "cache-control" => 11,
            "if-none-match" => 14,
            _ => 0,
        },
        14 => match key {
            "content-length" => 8,
            "sec-fetch-site" => 24,
            "sec-fetch-mode" => 25,
            "sec-fetch-dest" => 26,
            _ => 0,
        },
        15 => match key {
            "accept-encoding" => 5,
            "accept-language" => 6,
            "x-forwarded-for" => 19,
            _ => 0,
        },
        16 => match key {
            "x-forwarded-host" => 21,
            "x-requested-with" => 23,
            _ => 0,
        },
        17 => match key {
            "if-modified-since" => 15,
            "transfer-encoding" => 16,
            "x-forwarded-proto" => 20,
            _ => 0,
        },
        _ => 0,
    }
}

/// 1-based token IDs (`1..=16`) for common HTTP header values, matching
/// `STD_HEADER_VALS` in `src/ecmascript/node_http_open.rs`.
#[inline]
fn std_header_val_id(val: &[u8]) -> u8 {
    match val.len() {
        0 => 1,
        1 => match val[0] {
            b'0' => 12,
            b'1' => 13,
            _ => 0,
        },
        3 if val == b"*/*" => 4,
        5 if val == b"close" => 3,
        7 if val == b"chunked" => 14,
        9 => match val {
            b"text/html" => 8,
            b"localhost" => 15,
            _ => 0,
        },
        10 => match val {
            b"keep-alive" => 2,
            b"text/plain" => 7,
            _ => 0,
        },
        11 if val == b"same-origin" => 16,
        13 if val == b"gzip, deflate" => 11,
        16 if val == b"application/json" => 5,
        17 if val == b"gzip, deflate, br" => 10,
        31 if val == b"application/json; charset=utf-8" => 6,
        33 if val == b"application/x-www-form-urlencoded" => 9,
        _ => 0,
    }
}

/// Binary wire format (leading byte `0x01`) for plain ASCII origin-form
/// HTTP/1.1 requests with connections enabled. Eliminates host `serde_json`
/// serialization and guest `$fs_json_parse` on every request.
///
/// Layout (18-byte fixed header, all integers little-endian):
/// `[0]`: `0x01` tag
/// `[1]`: flags: bits 0..3 method code (1..7 common, 0 custom), bit 3 has_input, bit 4 is_ipv6
/// `[2..4]`: peer port (`u16`)
/// `[4..6]`: header pair count (`u16`)
/// `[6..8]`: url byte length (`u16`)
/// `[8..16]`: connection ID (`u64`)
/// `[16]`: peer IP byte length (`u8`)
/// `[17]`: custom method byte length (`u8`, 0 when method_code != 0)
/// Followed by: `method_bytes`, `ip_bytes`, `url_bytes`, and `header_count`
/// header pairs encoded either as compact 2-byte tag `0x8000 | (val_id << 8) | name_id`
/// (followed by `val_len: u16, val_bytes` only when `val_id == 0`) or literal
/// `(key_len: u16, key_bytes, val_len: u16, val_bytes)`.
#[allow(clippy::result_large_err)]
fn encode_binary_request(
    peer: SocketAddr,
    parts: &Parts,
    url: &str,
    add_host: bool,
    has_input: bool,
    conn_id: u64,
) -> Result<(Vec<u8>, bool), Reply> {
    let code = method_code(&parts.method);
    let method_bytes = if code == 0 {
        parts.method.as_str().as_bytes()
    } else {
        &[]
    };
    let mut ip_buf = [0u8; 45];
    let ip_len = format_ip(peer.ip(), &mut ip_buf);
    let header_count = parts.headers.len() + usize::from(add_host);
    if header_count > u16::MAX as usize {
        return Err(error(431));
    }
    let prefix_len = 18 + method_bytes.len() + ip_len + url.len();
    let mut logical_total = prefix_len;
    let mut wire_total = prefix_len;
    for (key, value) in &parts.headers {
        let Ok(val) = value.to_str() else {
            return Err(error(400));
        };
        let kstr = key.as_str();
        let klen = kstr.len();
        let vlen = val.len();
        if klen >= 0x8000 || vlen > u16::MAX as usize {
            return Err(error(431));
        }
        logical_total += 4 + klen + vlen;
        let nid = std_header_name_id(kstr);
        if nid != 0 {
            if std_header_val_id(val.as_bytes()) != 0 {
                wire_total += 2;
            } else {
                wire_total += 4 + vlen;
            }
        } else {
            wire_total += 4 + klen + vlen;
        }
    }
    let extra = if add_host { 4 + 4 + 9 } else { 0 };
    logical_total += extra;
    if add_host {
        wire_total += 2;
    }
    // Exclude connection ID (8 bytes) and synthetic host from client metadata limit.
    if logical_total - 8 > MAX_META_BYTES + extra {
        return Err(error(431));
    }
    let large = logical_total > REUSED_HEAD;
    let mut meta = take_meta_buf(wire_total);
    let flags = code | (u8::from(has_input) << 3) | (u8::from(peer.is_ipv6()) << 4);
    meta.push(BINARY_REQUEST_TAG);
    meta.push(flags);
    meta.extend_from_slice(&peer.port().to_le_bytes());
    meta.extend_from_slice(&(header_count as u16).to_le_bytes());
    meta.extend_from_slice(&(url.len() as u16).to_le_bytes());
    meta.extend_from_slice(&conn_id.to_le_bytes());
    meta.push(ip_len as u8);
    meta.push(method_bytes.len() as u8);
    meta.extend_from_slice(method_bytes);
    meta.extend_from_slice(&ip_buf[..ip_len]);
    meta.extend_from_slice(url.as_bytes());
    for (key, value) in &parts.headers {
        let kstr = key.as_str();
        let v = value.as_bytes();
        let nid = std_header_name_id(kstr);
        if nid != 0 {
            let vid = std_header_val_id(v);
            let tag = 0x8000u16 | (u16::from(vid) << 8) | u16::from(nid);
            meta.extend_from_slice(&tag.to_le_bytes());
            if vid == 0 {
                meta.extend_from_slice(&(v.len() as u16).to_le_bytes());
                meta.extend_from_slice(v);
            }
        } else {
            let k = kstr.as_bytes();
            meta.extend_from_slice(&(k.len() as u16).to_le_bytes());
            meta.extend_from_slice(k);
            meta.extend_from_slice(&(v.len() as u16).to_le_bytes());
            meta.extend_from_slice(v);
        }
    }
    if add_host {
        let tag = 0x8000u16 | (15u16 << 8) | 1u16;
        meta.extend_from_slice(&tag.to_le_bytes());
    }
    debug_assert_eq!(meta.len(), wire_total);
    Ok((meta, large))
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

// Metadata of a request whose read buffer the connection may keep. A larger
// head grew the buffer, which should not last as long as the connection.
const REUSED_HEAD: usize = 16 << 10;

/// A request in the driver's queue.
struct Submitted {
    reply: oneshot::Receiver<Reply>,
    large: bool,
}

/// A request with a body. Its first frame can only be polled in the task.
struct Upload {
    parts: Parts,
    body: Incoming,
    tx: mpsc::Sender<Event>,
    tls: Option<Arc<PeerTls>>,
    link: Arc<Link>,
}

/// The reply to a request. Hyper moves the service's future several times, so
/// only what each request needs is in it.
pub(crate) enum Replying {
    /// The driver has the request. A large head goes with the first poll.
    Queued(oneshot::Receiver<Reply>, Option<Box<Parts>>),
    Uploading(Pin<Box<dyn Future<Output = Reply> + Send>>),
    Refused(Option<Box<(Reply, Parts)>>),
}

impl Future for Replying {
    type Output = Reply;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Reply> {
        match self.get_mut() {
            Self::Queued(reply, head) => {
                *head = None;
                Pin::new(reply).poll(cx).map(|reply| reply.unwrap_or_else(|_| error(500)))
            }
            Self::Uploading(reply) => reply.as_mut().poll(cx),
            Self::Refused(refused) => {
                let (reply, _head) = *refused.take().expect("polled after completion");
                Poll::Ready(reply)
            }
        }
    }
}

/// Call this in Hyper's service function, not in the future it returns. The
/// headers share the connection's read buffer. Hyper prepares its next read
/// before it first polls that future, and allocates a new buffer if a header
/// is still alive. So a request without a body is queued here, and its headers
/// are gone on return.
fn request(
    target: RequestTarget,
    peer: SocketAddr,
    mut req: Request<Incoming>,
    tx: &mpsc::Sender<Event>,
    timeout: Duration,
    tls: Option<&Arc<PeerTls>>,
    link: &Arc<Link>,
) -> Replying {
    let upgrade = upgrade::prepare(&mut req);
    let (parts, body) = req.into_parts();
    // Hyper replaces the buffer of a large or refused head, as it would for
    // any head that is still alive.
    if !valid_host(&parts.headers) {
        return Replying::Refused(Some(Box::new((error(400), parts))));
    }
    if body.is_end_stream() {
        let tls = tls.map(|tls| &**tls);
        return match submit(target, peer, &parts, Bytes::new(), None, upgrade, tx, timeout, tls, link) {
            Ok(request) => {
                Replying::Queued(request.reply, request.large.then(|| Box::new(parts)))
            }
            Err(reply) => Replying::Refused(Some(Box::new((reply, parts)))),
        };
    }
    let upload = Upload { parts, body, tx: tx.clone(), tls: tls.cloned(), link: link.clone() };
    Replying::Uploading(Box::pin(async move {
        match submit_upload(target, peer, upload, timeout).await {
            Ok(request) => request.reply.await.unwrap_or_else(|_| error(500)),
            Err(reply) => reply,
        }
    }))
}

#[inline]
fn fast_valid_host(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 255 {
        return false;
    }
    let (host, port) = match memchr::memchr(b':', bytes) {
        Some(at) => (&bytes[..at], Some(&bytes[at + 1..])),
        None => (bytes, None),
    };
    if host.is_empty()
        || !host
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return false;
    }
    if let Some(p) = port {
        if p.is_empty() || p.len() > 5 {
            return false;
        }
        let mut n = 0u32;
        for &b in p {
            if !b.is_ascii_digit() {
                return false;
            }
            n = n * 10 + u32::from(b - b'0');
        }
        if n == 0 || n > u32::from(u16::MAX) {
            return false;
        }
    }
    true
}

fn valid_host(headers: &hyper::HeaderMap) -> bool {
    let Some(raw) = headers.get(hyper::header::HOST) else {
        return true;
    };
    let Ok(authority) = raw.to_str() else {
        return true;
    };
    if fast_valid_host(authority.as_bytes()) {
        return true;
    }
    !authority.contains('@') && authority.parse::<hyper::http::uri::Authority>().is_ok()
}

fn host_or_default(headers: &hyper::HeaderMap) -> &str {
    let host = headers.get(hyper::header::HOST);
    host.and_then(|v| v.to_str().ok()).unwrap_or("localhost")
}

#[allow(clippy::result_large_err)]
async fn submit_upload(
    target: RequestTarget,
    peer: SocketAddr,
    upload: Upload,
    timeout: Duration,
) -> Result<Submitted, Reply> {
    let Upload { parts, mut body, tx, tls, link } = upload;
    // Fold a ready first frame into the request event, but never wait for
    // the peer's upload before letting JS see the headers.
    let mut first = Bytes::new();
    let mut more = true;
    match std::future::poll_fn(|cx| Poll::Ready(Pin::new(&mut body).poll_frame(cx))).await {
        Poll::Ready(Some(Ok(frame))) => {
            first = frame.into_data().unwrap_or_default();
            more = !body.is_end_stream();
        }
        Poll::Ready(Some(Err(_))) => return Err(error(400)),
        Poll::Ready(None) => more = false,
        Poll::Pending => {}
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
    submit(target, peer, &parts, first, input, None, &tx, timeout, tls.as_deref(), &link)
}

/// Encode the request's metadata and queue it for the driver. Nothing here
/// keeps a reference to the head's bytes.
#[allow(clippy::too_many_arguments, clippy::result_large_err)]
fn submit(
    target: RequestTarget,
    peer: SocketAddr,
    parts: &Parts,
    first: Bytes,
    input: Option<Box<Input>>,
    upgrade: Option<Box<upgrade::State>>,
    tx: &mpsc::Sender<Event>,
    timeout: Duration,
    tls: Option<&PeerTls>,
    link: &Arc<Link>,
) -> Result<Submitted, Reply> {
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    // Only origin-form paths can be used directly by IncomingMessage.
    // Preserve the existing conversion for other targets such as OPTIONS *.
    let flat = target.flat_headers && path.starts_with('/');
    let add_host = flat && !parts.headers.contains_key(hyper::header::HOST);
    let absolute;
    let url = if flat {
        path
    } else {
        let scheme = if tls.is_some() { "https" } else { "http" };
        absolute = format!("{scheme}://{}{path}", host_or_default(&parts.headers));
        &absolute
    };
    let (meta, large) = if target.binary_requests
        && target.connections
        && flat
        && upgrade.is_none()
        && tls.is_none()
        && path.is_ascii()
        && parts.method.as_str().is_ascii()
        && url.len() <= u16::MAX as usize
        && parts.method.as_str().len() <= u8::MAX as usize
    {
        encode_binary_request(peer, parts, url, add_host, input.is_some(), link.id)?
    } else {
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
            return Err(error(400));
        }
        if meta.len() > MAX_META_BYTES + extra {
            return Err(error(431));
        }
        let large = meta.len() > REUSED_HEAD;
        // The connection ID is the last item. It is not the client's metadata,
        // so it does not count toward the limit either.
        if target.connections {
            meta.pop();
            meta.push(b',');
            serde_json::to_writer(&mut meta, &link.id).expect("write connection ID to Vec");
            meta.push(b']');
        }
        (meta, large)
    };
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
        // A copy, since the URI also shares the connection's read buffer.
        parts.uri.path_and_query().map(|target| Box::<str>::from(target.as_str()))
    } else {
        None
    };
    let (reply, rx) = oneshot::channel();
    if tx
        .try_send(Event {
            listener: target.id,
            link: target.connections.then(|| link.clone()),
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
        return Err(error(503));
    }
    Ok(Submitted { reply: rx, large })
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
        let reply = request(target, peer, req, &tx, TIMEOUT, tls.as_ref(), &link);
        async move {
            let reply = tokio::time::timeout(TIMEOUT, reply)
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
                        binary_requests: listener.binary_requests,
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
                        stream.stalled = false;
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
async fn progress(pending: &mut PendingTable, after: u32) -> (u32, TcpId, Progress) {
    use std::ops::Bound::{Excluded, Included, Unbounded};
    std::future::poll_fn(|cx| {
        let start_slot = ((after as usize).wrapping_add(1)) & 255;
        let start_word = start_slot >> 6;
        let start_bit = start_slot & 63;

        let mut w = pending.mask[start_word] & (!0u64 << start_bit);
        while w != 0 {
            let b = w.trailing_zeros() as usize;
            w &= w - 1;
            if let Some((rid, request)) = &mut pending.slots[(start_word << 6) | b]
                && let Poll::Ready(event) = request.poll(cx)
            {
                return Poll::Ready((*rid, request.listener, event));
            }
        }
        for step in 1..4 {
            let word_idx = (start_word + step) & 3;
            let mut w = pending.mask[word_idx];
            while w != 0 {
                let b = w.trailing_zeros() as usize;
                w &= w - 1;
                if let Some((rid, request)) = &mut pending.slots[(word_idx << 6) | b]
                    && let Poll::Ready(event) = request.poll(cx)
                {
                    return Poll::Ready((*rid, request.listener, event));
                }
            }
        }
        if start_bit > 0 {
            let mut w = pending.mask[start_word] & ((1u64 << start_bit) - 1);
            while w != 0 {
                let b = w.trailing_zeros() as usize;
                w &= w - 1;
                if let Some((rid, request)) = &mut pending.slots[(start_word << 6) | b]
                    && let Poll::Ready(event) = request.poll(cx)
                {
                    return Poll::Ready((*rid, request.listener, event));
                }
            }
        }
        if !pending.overflow.is_empty() {
            for range in [(Excluded(after), Unbounded), (Unbounded, Included(after))] {
                for (&rid, request) in pending.overflow.range_mut(range) {
                    if let Poll::Ready(event) = request.poll(cx) {
                        return Poll::Ready((rid, request.listener, event));
                    }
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

    /// Call this directly in Hyper's service function: see `request`.
    pub(crate) fn request(
        &self,
        peer: SocketAddr,
        req: Request<Incoming>,
        timeout: Duration,
        tls: Option<&Arc<PeerTls>>,
        link: &Arc<Link>,
    ) -> Replying {
        request(self.listener, peer, req, &self.tx, timeout, tls, link)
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

type CachedListenerEntry = (TcpId, Arc<TcpBridge>, RealmId, OwnedRooted<AnyRef>);

pub(crate) struct Driver {
    #[cfg(not(offscript_compact))]
    between_turn_gc: Option<BetweenTurnGc>,
    runtime: Instance,
    drain: TypedFunc<(), ()>,
    deliver_drain: Option<TypedFunc<(Rooted<AnyRef>, i32, OptAny, OptAny), ()>>,
    cached_listener: Option<CachedListenerEntry>,
    #[cfg(not(offscript_compact))]
    atomics_waiters: Option<wasmtime::Global>,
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
        binary_requests: listener.binary_requests,
    };
    let drain = runtime.get_typed_func::<(), ()>(&mut *store, "offscript.node.promise_drain")?;
    let deliver_drain = runtime
        .get_typed_func::<(Rooted<AnyRef>, i32, OptAny, OptAny), ()>(
            &mut *store,
            "offscript.node.tcp_deliver_drain",
        )
        .ok();
    let atomics_waiters = runtime.get_global(&mut *store, "global/fs_atomics_waiters");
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
            runtime,
            drain,
            deliver_drain,
            cached_listener: None,
            atomics_waiters,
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
    let deliver_drain = runtime
        .get_typed_func::<(Rooted<AnyRef>, i32, OptAny, OptAny), ()>(
            &mut *store,
            "offscript.node.tcp_deliver_drain",
        )
        .ok();
    #[cfg(not(offscript_compact))]
    let atomics_waiters = runtime.get_global(&mut *store, "global/fs_atomics_waiters");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (tx, rx) = mpsc::channel(MAX_CONNECTIONS);
    let (ended_tx, ended) = mpsc::unbounded_channel();
    let mut driver = Driver {
        #[cfg(not(offscript_compact))]
        between_turn_gc: None,
        runtime: *runtime,
        drain,
        deliver_drain,
        cached_listener: None,
        #[cfg(not(offscript_compact))]
        atomics_waiters,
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

#[cfg(not(offscript_compact))]
const ATOMICS_DEFER_POLL: i32 = 1 << 30;
#[cfg(not(offscript_compact))]
const ATOMICS_COUNT_MASK: i32 = 0x3fff_ffff;

#[cfg(not(offscript_compact))]
fn sync_poll_gate(
    store: &mut Store<Cli>,
    atomics_waiters: &Option<wasmtime::Global>,
    allow_defer: bool,
) -> wasmtime::Result<()> {
    let Some(global) = atomics_waiters else {
        return Ok(());
    };
    let defer = if allow_defer {
        if !store.data().shared.has_pending() {
            return Ok(());
        }
        !store.data().shared.has_ready_waiters()
            && store
                .data()
                .shared
                .next_wait_deadline()
                .is_none_or(|d| d > std::time::Instant::now() + Duration::from_millis(10))
    } else {
        false
    };
    let raw = global.get(&mut *store).unwrap_i32();
    let count = raw & ATOMICS_COUNT_MASK;
    let wanted = if count == 0 {
        0
    } else if defer {
        count | ATOMICS_DEFER_POLL
    } else {
        count
    };
    if wanted != raw {
        global.set(&mut *store, wasmtime::Val::I32(wanted))?;
    }
    Ok(())
}

// Fused single-crossing socket event delivery + microtask/nextTick/immediate drain.
// Falls back to separate `deliver_event` + `drain` calls if the runtime lacks
// `offscript.node.tcp_deliver_drain` or the socket belongs to a different instance.
#[allow(clippy::too_many_arguments)]
fn deliver_event_drain(
    store: &mut Store<Cli>,
    runtime: Instance,
    drain: &TypedFunc<(), ()>,
    deliver_drain: &Option<TypedFunc<(Rooted<AnyRef>, i32, OptAny, OptAny), ()>>,
    cached_listener: &mut Option<CachedListenerEntry>,
    id: TcpId,
    event: i32,
    meta: Option<&[u8]>,
    bytes: Option<&[u8]>,
    remove_before: bool,
) -> wasmtime::Result<bool> {
    if let Some(fused) = deliver_drain {
        let mut scope = RootScope::new(&mut *store);
        let mut s = scope.as_context_mut();
        if remove_before {
            *cached_listener = None;
        }
        let active_match = !remove_before
            && s.data_mut()
                .offscript_mut()
                .node_state_opt_mut()
                .and_then(|n| n.io.listeners.as_ref())
                .is_some_and(|srv| srv.active_listener == id.raw());
        if active_match
            && cached_listener
                .as_ref()
                .is_none_or(|(cached_id, _, _, _)| *cached_id != id)
        {
            *cached_listener = s
                .data_mut()
                .offscript_mut()
                .node_state_opt_mut()
                .and_then(|node| node.io.sockets.get(&id))
                .and_then(|entry| {
                    (entry.bridge.runtime == runtime).then(|| {
                        (
                            id,
                            entry.bridge.clone(),
                            entry.realm,
                            entry.callback.clone(),
                        )
                    })
                });
        }
        if active_match
            && let Some((_, bridge, realm, callback_manual)) = cached_listener.as_ref()
        {
            let realm = *realm;
            let bytes_ty = bridge.bytes.clone();
            let callback = callback_manual.to_rooted(&mut s);
            let mut allocate = |data: &[u8]| -> wasmtime::Result<Rooted<ArrayRef>> {
                wasmtime::ensure!(data.len() <= i32::MAX as usize, "TCP buffer too large");
                s.data_mut().runtime_charge(data.len())?;
                ArrayRef::new_from_i8_slice(&mut s, &bytes_ty, data)
            };
            let meta_arr = meta.map(&mut allocate).transpose()?;
            let bytes_arr = bytes.map(&mut allocate).transpose()?;
            if let Err(err) = fused.call(
                &mut s,
                (
                    callback,
                    event,
                    meta_arr.map(Into::into),
                    bytes_arr.map(Into::into),
                ),
            ) {
                *cached_listener = None;
                let removed = s
                    .data_mut()
                    .offscript_mut()
                    .node_state_opt_mut()
                    .and_then(|node| node.io.sockets.remove(&id));
                if removed.is_some() {
                    s.data_mut().tcp_destroy(realm, id);
                }
                return Err(err);
            }
            return Ok(true);
        }
        let matched = s
            .data_mut()
            .offscript_mut()
            .node_state_opt_mut()
            .and_then(|node| node.io.sockets.get(&id))
            .map(|entry| {
                if entry.bridge.runtime == runtime {
                    Some((entry.bridge.clone(), entry.realm, entry.callback.clone()))
                } else {
                    None
                }
            });
        let Some(same_runtime) = matched else {
            return Ok(false);
        };
        if let Some((bridge, realm, callback_manual)) = same_runtime {
            let callback = callback_manual.to_rooted(&mut s);
            let mut allocate = |data: &[u8]| -> wasmtime::Result<Rooted<ArrayRef>> {
                wasmtime::ensure!(data.len() <= i32::MAX as usize, "TCP buffer too large");
                s.data_mut().runtime_charge(data.len())?;
                ArrayRef::new_from_i8_slice(&mut s, &bridge.bytes, data)
            };
            let meta_arr = meta.map(&mut allocate).transpose()?;
            let bytes_arr = bytes.map(&mut allocate).transpose()?;
            if remove_before {
                if let Some(node) = s.data_mut().offscript_mut().node_state_opt_mut() {
                    node.io.sockets.remove(&id);
                }
            }
            if let Err(err) = fused.call(
                &mut s,
                (
                    callback,
                    event,
                    meta_arr.map(Into::into),
                    bytes_arr.map(Into::into),
                ),
            ) {
                *cached_listener = None;
                let removed = s
                    .data_mut()
                    .offscript_mut()
                    .node_state_opt_mut()
                    .and_then(|node| node.io.sockets.remove(&id));
                if removed.is_some() {
                    s.data_mut().tcp_destroy(realm, id);
                }
                return Err(err);
            }
            return Ok(true);
        }
    }
    if deliver_event(&mut *store, id, event, meta, bytes, remove_before)? {
        drain.call(&mut *store, ())?;
        Ok(true)
    } else {
        Ok(false)
    }
}

// Tell the guest that a connection has ended, as ticket zero. The guest
// destroys its Socket, and any request that is still in progress.
fn deliver_ended(
    store: &mut Store<Cli>,
    runtime: Instance,
    drain: &TypedFunc<(), ()>,
    deliver_drain: &Option<TypedFunc<(Rooted<AnyRef>, i32, OptAny, OptAny), ()>>,
    cached_listener: &mut Option<CachedListenerEntry>,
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
    deliver_event_drain(
        &mut *store,
        runtime,
        drain,
        deliver_drain,
        cached_listener,
        listener,
        0,
        Some(&digits[..len]),
        None,
        retire,
    )?;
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
            runtime,
            drain,
            deliver_drain,
            cached_listener,
            #[cfg(not(offscript_compact))]
            atomics_waiters,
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
                    #[cfg(not(offscript_compact))]
                    sync_poll_gate(&mut *store, atomics_waiters, true)?;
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
                *cached_listener = None;
                if state.listening.is_empty() {
                    // Release queued senders, then let Hyper flush replies
                    // already handed back by callbacks that called close().
                    rx.close();
                    while rx.try_recv().is_ok() {}
                    while connections.join_next().await.is_some() {}
                }
                #[cfg(not(offscript_compact))]
                sync_poll_gate(&mut *store, atomics_waiters, false)?;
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
                        #[cfg(not(offscript_compact))]
                        sync_poll_gate(&mut *store, atomics_waiters, true)?;
                        deliver_ended(store, *runtime, drain, deliver_drain, cached_listener, id)?;
                        continue;
                    }
                    event = rx.recv() => event,
                }
            } else {
                tokio::select! {
                    _ = async { tokio::time::sleep_until(deadline.unwrap().into()).await }, if deadline.is_some() => {
                        begin_turn(store);
                        #[cfg(not(offscript_compact))]
                        sync_poll_gate(&mut *store, atomics_waiters, false)?;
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
                        #[cfg(not(offscript_compact))]
                        sync_poll_gate(&mut *store, atomics_waiters, true)?;
                        if !deliver_event_drain(&mut *store, *runtime, drain, deliver_drain, cached_listener, listener, code, meta, body.as_deref(), retire)? {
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
                        #[cfg(not(offscript_compact))]
                        sync_poll_gate(&mut *store, atomics_waiters, true)?;
                        deliver_ended(store, *runtime, drain, deliver_drain, cached_listener, id)?;
                        continue;
                    }
                    event = rx.recv() => event,
                    _ = connections.join_next(), if !connections.is_empty() => continue,
                    _ = async { fetching.unwrap().notified().await }, if fetching.is_some() => continue,
                }
            };
            let Some(event) = event else {
                *cached_listener = None;
                #[cfg(not(offscript_compact))]
                sync_poll_gate(&mut *store, atomics_waiters, false)?;
                return Ok(());
            };
            if event.tx.is_closed() || !state.listening.contains_key(&event.listener.raw()) {
                recycle_meta_buf(event.meta);
                continue;
            }
            // The guest destroyed this connection's socket while a pipelined
            // request was queued. The connection is about to close.
            if event
                .link
                .as_ref()
                .is_some_and(|link| link.state() == LINK_DESTROYED)
            {
                recycle_meta_buf(event.meta);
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
                recycle_meta_buf(event.meta);
                let _ = event.tx.send(error(503));
                continue;
            }
            // Install any code completed while idle before starting
            // the next guest turn. Never wait for a compiler worker.
            begin_turn(store);
            #[cfg(not(offscript_compact))]
            crate::dynamic::poll_node_tier_up(&mut *store)
                .map_err(|e| wasmtime::format_err!("{e:#}"))?;
            servers(store).pending.insert_next(
                rid,
                Pending {
                    listener: event.listener,
                    head_request: event.head_request,
                    reply: Output::Head(event.tx),
                    input: event.input,
                    upgrade: event.upgrade,
                    timeout: event.timeout,
                },
            );
            #[cfg(not(offscript_compact))]
            sync_poll_gate(&mut *store, atomics_waiters, true)?;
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
                let result = deliver_event_drain(
                    &mut *store,
                    *runtime,
                    drain,
                    deliver_drain,
                    cached_listener,
                    event.listener,
                    *rid as i32,
                    Some(target.as_bytes()),
                    event.head_request.then_some(&[]),
                    false,
                );
                if let Some(sm) = servers(store).simple_meta.take() {
                    recycle_meta_buf(sm.bytes);
                }
                result?
            } else {
                servers(store).announce(event.listener, event.link.as_ref());
                let first = (!event.body.is_empty()).then_some(event.body.as_ref());
                let res = deliver_event_drain(
                    &mut *store,
                    *runtime,
                    drain,
                    deliver_drain,
                    cached_listener,
                    event.listener,
                    *rid as i32,
                    Some(&event.meta),
                    first,
                    false,
                );
                recycle_meta_buf(event.meta);
                res?
            };
            if !delivered {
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

/// Hyper looks for a closed peer as soon as it has called the service. A header
/// alive at that point costs a new read buffer for each request.
#[tokio::test]
async fn node_http_requests_without_a_body_reuse_the_read_buffer() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, ReadBuf};

    // Records where Hyper asks for each read to be placed.
    struct Watched(DuplexStream, Arc<std::sync::Mutex<Vec<usize>>>);
    impl AsyncRead for Watched {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            let at = buf.initialize_unfilled().as_ptr() as usize;
            self.1.lock().unwrap().push(at);
            Pin::new(&mut self.0).poll_read(cx, buf)
        }
    }
    impl AsyncWrite for Watched {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<io::Result<usize>> {
            Pin::new(&mut self.0).poll_write(cx, bytes)
        }
        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.0).poll_flush(cx)
        }
        fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.0).poll_shutdown(cx)
        }
    }

    let (mut peer, near) = tokio::io::duplex(64 << 10);
    let reads = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (tx, mut rx) = mpsc::channel::<Event>(1);
    let (ended, _ended) = mpsc::unbounded_channel();
    let guard = LinkGuard::new(ended).unwrap();
    let link = guard.link().clone();
    let target = RequestTarget {
        id: TcpId(1),
        flat_headers: true,
        simple_requests: true,
        connections: true,
        binary_requests: false,
    };
    let address = SocketAddr::from(([127, 0, 0, 1], 1));
    let serve = service_fn(move |req| {
        let reply = request(target, address, req, &tx, TIMEOUT, None, &link);
        async move { Ok::<_, Infallible>(reply.await) }
    });
    let conn = hyper::server::conn::http1::Builder::new()
        .serve_connection(TokioIo::new(Watched(near, reads.clone())), serve);
    let driver = async {
        while let Some(event) = rx.recv().await {
            assert_eq!(event.simple.as_deref(), Some("/a?b"));
            assert!(event.meta.starts_with(br#"["GET","/a?b",["host","x","x-a","1"],"#));
            let _ = event.tx.send(Response::new(ReplyBody::empty()));
        }
    };
    let client = async {
        for _ in 0..4 {
            peer.write_all(b"GET /a?b HTTP/1.1\r\nHost: x\r\nX-A: 1\r\n\r\n").await.unwrap();
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                assert_ne!(peer.read_buf(&mut head).await.unwrap(), 0);
            }
            assert!(head.starts_with(b"HTTP/1.1 200 "));
        }
    };
    tokio::select! {
        _ = conn => panic!("the connection ended"),
        () = driver => panic!("the queue closed"),
        () = client => {}
    }
    let reads = reads.lock().unwrap();
    assert!(reads.len() >= 8, "{reads:?}");
    assert!(reads.iter().all(|at| *at == reads[0]), "{reads:?}");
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

#[test]
fn node_http_binary_request_packet_encodes_headers_and_validates() {
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/greet?name=Alice")
        .header("host", "127.0.0.1:8080")
        .header("x-custom", "hello \"world\"")
        .body(())
        .unwrap();
    let (parts, _) = req.into_parts();
    let peer = SocketAddr::from(([127, 0, 0, 1], 54321));
    let (meta, large) = encode_binary_request(peer, &parts, "/api/greet?name=Alice", false, true, 42)
        .ok()
        .unwrap();
    assert!(!large);
    assert_eq!(meta[0], BINARY_REQUEST_TAG);
    // POST = 2, has_input = bit 3 (8), ipv4 = 0 -> 10
    assert_eq!(meta[1], 2 | 8);
    assert_eq!(u16::from_le_bytes([meta[2], meta[3]]), 54321);
    assert_eq!(u16::from_le_bytes([meta[4], meta[5]]), 2);
    assert_eq!(u16::from_le_bytes([meta[6], meta[7]]), "/api/greet?name=Alice".len() as u16);
    assert_eq!(u64::from_le_bytes(meta[8..16].try_into().unwrap()), 42);
    assert_eq!(meta[16], 9); // "127.0.0.1"
    assert_eq!(meta[17], 0); // common method code
    assert_eq!(&meta[18..27], b"127.0.0.1");
    assert_eq!(&meta[27..48], b"/api/greet?name=Alice");

    // IPv6 + custom method + synthetic host fallback.
    req = Request::builder()
        .method("MKCOL")
        .uri("/dir")
        .body(())
        .unwrap();
    let (parts, _) = req.into_parts();
    let peer6 = SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 8080));
    let (meta, _) = encode_binary_request(peer6, &parts, "/dir", true, false, 7).ok().unwrap();
    assert_eq!(meta[1], 0 | 16); // custom method 0, ipv6 bit 4
    assert_eq!(u16::from_le_bytes([meta[4], meta[5]]), 1); // synthetic host
    assert_eq!(meta[16], 3); // "::1"
    assert_eq!(meta[17], 5); // "MKCOL"
    assert_eq!(&meta[18..23], b"MKCOL");
    assert_eq!(&meta[23..26], b"::1");
    assert_eq!(&meta[26..30], b"/dir");
}

#[tokio::test]
async fn node_http_stream_window_bounds_and_final_frame() {
    use http_body_util::BodyExt;

    let (mut stream, mut body) = Stream::open(TIMEOUT);
    // Below high-water: sends succeed without setting waiting_drain or notifying ready.
    let c1 = Bytes::from(vec![b'a'; 8192]);
    stream.window.queued_bytes.fetch_add(c1.len(), Ordering::SeqCst);
    stream.window.queued_frames.fetch_add(1, Ordering::SeqCst);
    stream.frames.try_send(StreamFrame::Data(c1)).unwrap();
    assert!(!body.is_end_stream());
    assert!(stream.ready.try_recv().is_err());

    // Push past high-water and arm waiting_drain; draining back to <= low-water fires one wakeup.
    let c2 = Bytes::from(vec![b'b'; 28 * 1024]);
    stream.window.queued_bytes.fetch_add(c2.len(), Ordering::SeqCst);
    stream.window.queued_frames.fetch_add(1, Ordering::SeqCst);
    stream.frames.try_send(StreamFrame::Data(c2)).unwrap();
    stream.window.waiting_drain.store(true, Ordering::SeqCst);

    // First frame drains 36 KiB -> 28 KiB (still > 16 KiB low-water): no drain yet.
    let f1 = body.frame().await.unwrap().unwrap().into_data().unwrap();
    assert_eq!(f1.len(), 8192);
    assert!(stream.ready.try_recv().is_err());

    // Second frame drains 28 KiB -> 0 KiB (<= 16 KiB low-water): fires exactly one drain.
    let f2 = body.frame().await.unwrap().unwrap().into_data().unwrap();
    assert_eq!(f2.len(), 28 * 1024);
    assert!(stream.ready.try_recv().is_ok());
    assert!(stream.ready.try_recv().is_err());

    // Fused Final frame delivers bytes and marks is_end_stream() immediately.
    stream.frames.try_send(StreamFrame::Final(Bytes::from_static(b"tail"))).unwrap();
    let f3 = body.frame().await.unwrap().unwrap().into_data().unwrap();
    assert_eq!(&f3[..], b"tail");
    assert!(body.is_end_stream());
    assert!(body.frame().await.is_none());
}
