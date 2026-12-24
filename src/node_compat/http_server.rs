//! HTTP/1 transport for trusted Node CLI scripts. Only the CLI installs this
//! capability. Embedded hosts retain socketless Server.handleFetch semantics.
use super::*;
use crate::host::Host as Cli;
#[cfg(offscript_compact)]
use crate::host::Runtime;
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Request, Response, body::Incoming, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{convert::Infallible, net::SocketAddr, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
};
use wasmtime::Store;

const MAX_CONNECTIONS: usize = 64;
const MAX_BODY: usize = 2 << 20;
const TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) type Reply = Response<Full<Bytes>>;

#[derive(Default)]
enum Transport {
    #[default]
    Bind,
    #[cfg(not(offscript_compact))]
    Capture(SocketAddr),
    #[cfg(not(offscript_compact))]
    Captured,
}

#[derive(Default)]
pub(super) struct Servers {
    transport: Transport,
    listening: BTreeMap<u64, Listener>,
    pending: BTreeMap<u32, Pending>,
}
struct Pending {
    listener: TcpId,
    tx: oneshot::Sender<Reply>,
}
impl Servers {
    // close() stops accepts immediately. Keep the guest callback rooted while
    // a request already dispatched to this listener can still be canceled.
    fn can_release(&self, id: TcpId) -> bool {
        !self.listening.contains_key(&id.raw()) && !self.pending.values().any(|p| p.listener == id)
    }
}
struct Listener {
    address: SocketAddr,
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
pub(crate) fn capture(store: &mut Store<Cli>, address: SocketAddr) {
    enable(store);
    servers(store).transport = Transport::Capture(address);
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
    store
        .data_mut()
        .offscript_mut()
        .node_state_opt_mut()
        .and_then(|s| s.io.listeners.as_ref())
        .is_some_and(|s| !s.listening.is_empty())
}

#[derive(serde::Deserialize)]
struct Listen {
    host: String,
    port: u16,
    encrypted: bool,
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
    if opts.encrypted {
        store_error(caller, "ENOTSUP", "TLS listeners are not supported");
        return Ok(-1.0);
    }
    let (socket, address) = match servers.transport {
        #[cfg(not(offscript_compact))]
        Transport::Capture(address) => {
            servers.transport = Transport::Captured;
            (None, address)
        }
        #[cfg(not(offscript_compact))]
        Transport::Captured => {
            wasmtime::bail!("offscript serve supports only one Node HTTP listener per worker")
        }
        Transport::Bind => {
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
    io.listeners.as_mut().unwrap().listening.insert(
        id.raw(),
        Listener {
            address,
            socket,
            active: None,
            referenced: true,
            shutdown: watch::channel(()).0,
        },
    );
    Ok(id.raw() as f64)
}

pub(super) fn control<T: Host>(
    caller: &mut Caller<'_, T>,
    op: i32,
    meta: &[u8],
    data: Option<Rooted<AnyRef>>,
    off: i32,
    len: i32,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
    let Some(servers) = io.listeners.as_mut() else {
        return fail_i31(caller, "EACCES", "Listener unavailable");
    };
    match op {
        30 => {
            let id: u64 = serde_json::from_slice(meta)?;
            let Some(server) = servers.listening.get(&id) else {
                return fail_i31(caller, "EINVAL", "Unknown listener");
            };
            let addr = server.address;
            let bytes = serde_json::to_vec(&(addr.ip(), addr.port()))?;
            return alloc_guest_bytes(caller, &bytes);
        }
        31 => {
            let (rid, status, headers): (u32, u16, Vec<(String, String)>) =
                serde_json::from_slice(meta)?;
            if let Some(Pending { listener, tx }) = servers.pending.remove(&rid) {
                if servers.can_release(listener) {
                    io.sockets.remove(&listener);
                }
                if !tx.is_closed()
                    && (200..600).contains(&status)
                    && len >= 0
                    && len as usize <= MAX_IO_BYTES
                {
                    let mut builder = Response::builder().status(status);
                    for (key, val) in headers {
                        if !matches!(
                            key.as_str(),
                            "transfer-encoding"
                                | "connection"
                                | "keep-alive"
                                | "upgrade"
                                | "content-length"
                                | "trailer"
                        ) {
                            builder = builder.header(key, val);
                        }
                    }
                    let bytes = read_guest_bytes(caller, data, off, len, MAX_IO_BYTES)?;
                    if let Ok(response) = builder.body(Full::new(Bytes::from(bytes))) {
                        let _ = tx.send(response);
                    }
                }
            }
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
        _ => unreachable!(),
    }
    Ok(None)
}
struct Event {
    listener: TcpId,
    meta: Vec<u8>,
    body: Bytes,
    tx: oneshot::Sender<Reply>,
}

fn error(code: u16) -> Reply {
    Response::builder()
        .status(code)
        .body(Full::default())
        .unwrap()
}

async fn request(
    id: TcpId,
    peer: SocketAddr,
    req: Request<Incoming>,
    tx: &mpsc::Sender<Event>,
) -> Reply {
    let (parts, body) = req.into_parts();
    let mut headers = Vec::with_capacity(parts.headers.len());
    for (k, v) in &parts.headers {
        let Ok(value) = v.to_str() else {
            return error(400);
        };
        headers.push((k.as_str(), value));
    }
    let authority = parts
        .headers
        .get("host")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost");
    if authority.contains('@') || authority.parse::<hyper::http::uri::Authority>().is_err() {
        return error(400);
    }
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    let url = format!("http://{authority}{path}");
    let Ok(meta) =
        serde_json::to_vec(&(parts.method.as_str(), url, headers, peer.ip(), peer.port()))
    else {
        return error(400);
    };
    if meta.len() > MAX_META_BYTES {
        return error(431);
    }
    let Ok(bytes) = Limited::new(body, MAX_BODY).collect().await else {
        return error(413);
    };
    let (reply, rx) = oneshot::channel();
    if tx
        .try_send(Event {
            listener: id,
            meta,
            body: bytes.to_bytes(),
            tx: reply,
        })
        .is_err()
    {
        return error(503);
    }
    rx.await.unwrap_or_else(|_| error(500))
}

async fn connection(
    socket: TcpStream,
    peer: SocketAddr,
    id: TcpId,
    tx: mpsc::Sender<Event>,
    mut closed: watch::Receiver<()>,
) {
    let _ = socket.set_nodelay(true);
    let serve = service_fn(move |req| {
        let tx = tx.clone();
        async move {
            let reply = tokio::time::timeout(TIMEOUT, request(id, peer, req, &tx))
                .await
                .unwrap_or_else(|_| error(504));
            Ok::<_, Infallible>(reply)
        }
    });
    let mut builder = hyper::server::conn::http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(TIMEOUT)
        .max_buf_size(MAX_META_BYTES);
    let conn = builder.serve_connection(TokioIo::new(socket), serve);
    tokio::pin!(conn);
    tokio::select! {
        _ = &mut conn => {},
        _ = closed.changed() => {
            conn.as_mut().graceful_shutdown();
            let _ = tokio::time::timeout(TIMEOUT, &mut conn).await;
        }
    }
}

type Accepted = (TcpStream, SocketAddr, TcpId, watch::Receiver<()>);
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
                    TcpId(id),
                    listener.shutdown.subscribe(),
                )));
            }
        }
        std::task::Poll::Pending
    })
    .await
}

// A disconnect or timeout drops the receiver even if the handler never
// responds. Register for wakeups on the existing, bounded set of replies so
// an idle keep-alive connection needs no further traffic to trigger cleanup.
async fn canceled(pending: &mut BTreeMap<u32, Pending>) -> (u32, TcpId) {
    std::future::poll_fn(|cx| {
        for (&rid, request) in &mut *pending {
            if request.tx.poll_closed(cx).is_ready() {
                return std::task::Poll::Ready((rid, request.listener));
            }
        }
        std::task::Poll::Pending
    })
    .await
}

/// Handle for the native worker's connection tasks. Dropping the request
/// future closes its reply channel and wakes the cancellation arm below.
#[cfg(not(offscript_compact))]
#[derive(Clone)]
pub(crate) struct Client {
    listener: TcpId,
    tx: mpsc::Sender<Event>,
}

#[cfg(not(offscript_compact))]
impl Client {
    pub(crate) async fn request(&self, peer: SocketAddr, req: Request<Incoming>) -> Reply {
        request(self.listener, peer, req, &self.tx).await
    }
}

pub(crate) struct Driver {
    drain: TypedFunc<(), ()>,
    rx: mpsc::Receiver<Event>,
    rid: u32,
    // Only `run --node` accepts connections directly.
    accept_tx: Option<mpsc::Sender<Event>>,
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
) -> wasmtime::Result<(Client, Driver)> {
    let state = servers(store);
    wasmtime::ensure!(
        matches!(state.transport, Transport::Captured) && state.listening.len() == 1,
        "Node HTTP application must call server.listen() during startup"
    );
    let listener = TcpId(*state.listening.first_key_value().unwrap().0);
    let drain = runtime.get_typed_func::<(), ()>(&mut *store, "offscript.node.promise_drain")?;
    // Tokio allocates queue storage in blocks as requests arrive. Admission
    // on the outer HTTP server bounds the queued and pending total.
    wasmtime::ensure!(
        (1..=tokio::sync::Semaphore::MAX_PERMITS).contains(&max_requests),
        "Invalid Node HTTP concurrency limit"
    );
    let (tx, rx) = mpsc::channel(max_requests);
    Ok((
        Client { listener, tx },
        Driver {
            drain,
            rx,
            rid: 0,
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
    let mut driver = Driver {
        drain,
        rx,
        rid: 0,
        accept_tx: Some(tx),
        connections: JoinSet::new(),
        max_requests: MAX_CONNECTIONS,
        epoch_ticks: None,
    };
    rt.block_on(driver.run(store))
}

impl Driver {
    /// Only this task enters the Store. Guest callbacks and their microtask
    /// checkpoints never overlap, even when multiple connections are active.
    /// Capture mode may pause at the select to handle a worker message. All
    /// outstanding tickets and queued requests survive in the Store and Driver.
    pub(crate) async fn run(&mut self, store: &mut Store<Cli>) -> wasmtime::Result<()> {
        let Self {
            drain,
            rx,
            rid,
            accept_tx,
            connections,
            max_requests,
            epoch_ticks,
        } = self;
        let begin_turn = |store: &mut Store<Cli>| {
            if let Some(ticks) = *epoch_ticks {
                store.set_epoch_deadline(ticks);
            }
        };
        loop {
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

            let state = servers(store);
            // In serve mode the native listener keeps the worker alive, so
            // unref() alone cannot cause a worker to vanish.
            let done = if accept_tx.is_some() {
                fetching.is_none() && !state.listening.values().any(|l| l.referenced)
            } else {
                state.listening.is_empty()
            };
            if state.pending.is_empty() && done {
                if state.listening.is_empty() {
                    // Release queued senders, then let Hyper flush replies
                    // already handed back by callbacks that called close().
                    rx.close();
                    while rx.try_recv().is_ok() {}
                    while connections.join_next().await.is_some() {}
                }
                return Ok(());
            }
            tokio::select! {
                (ticket, listener) = canceled(&mut state.pending), if !state.pending.is_empty() => {
                    // Remove before re-entering the guest. A late response
                    // cannot settle the canceled request a second time.
                    state.pending.remove(&ticket);
                    let retire = state.can_release(listener);
                    begin_turn(store);
                    if deliver_event(&mut *store, listener, -(ticket as i32), None, None, retire)? {
                        drain.call(&mut *store, ())?;
                    }
                }
                accepted = accept(&mut state.listening), if accept_tx.is_some() && connections.len() < MAX_CONNECTIONS => {
                    let (socket, peer, id, closed) = accepted?;
                    connections.spawn(connection(socket, peer, id, accept_tx.as_ref().unwrap().clone(), closed));
                }
                event = rx.recv(), if state.pending.len() < *max_requests => {
                    let Some(event) = event else { return Ok(()); };
                    if event.tx.is_closed() || !state.listening.contains_key(&event.listener.raw()) {
                        continue;
                    }
                    // Install any code completed while idle before starting
                    // the next guest turn. Never wait for a compiler worker.
                    begin_turn(store);
                    #[cfg(not(offscript_compact))]
                    crate::dynamic::poll_node_tier_up(&mut *store)
                        .map_err(|e| wasmtime::format_err!("{e:#}"))?;
                    loop {
                        *rid = if *rid >= i32::MAX as u32 { 1 } else { *rid + 1 };
                        if !servers(store).pending.contains_key(rid) { break; }
                    }
                    servers(store).pending.insert(*rid, Pending {
                        listener: event.listener,
                        tx: event.tx,
                    });
                    if deliver_event(&mut *store, event.listener, *rid as i32,
                        Some(&event.meta), Some(&event.body), false)?
                    {
                        drain.call(&mut *store, ())?;
                    } else {
                        servers(store).pending.remove(rid);
                    }
                }
                _ = connections.join_next(), if !connections.is_empty() => {}
                _ = async { fetching.unwrap().notified().await }, if fetching.is_some() => {}
            }
        }
    }
}
