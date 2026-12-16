//! Per-app isolated listeners for fronting unikernel apps with one host
//! `tailscaled` (Tailscale Services `svc:<app>` or `tailscale serve`).
//!
//! Every hosted app gets its own `AF_UNIX` socket, `<socket_dir>/<app>.sock`,
//! and no TCP listener. The socket a connection arrives on decides the app, so
//! a `Host:` header cannot route a request to another tenant. Before the app
//! handler runs (and before a hibernated VM would be woken), each request is
//! cleaned of client-supplied `Tailscale-*` headers, its tailnet caller is
//! identified, and the per-app policy is enforced.
//!
//! See `docs/unikernel-tailscale-isolation.md` for the architecture comparison
//! and deployment steps.
//!
//! Costs: per app one listening fd, one accept task, and one `AppRoute`
//! (a few hundred bytes). Per connection hyper's HTTP/1 buffers. Per request
//! two `Arc` clones and one header scan; nothing is allocated unless a
//! `Tailscale-*` header must be removed. WhoIs results are shared `Arc`s from a
//! bounded cache, and their header values are encoded once per cache fill.

use std::collections::HashMap;
use std::convert::Infallible;
use std::fs;
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{Either, Full};
use hyper::body::{Body, Incoming};
use hyper::header::{CONTENT_TYPE, HOST, HeaderMap, HeaderName, HeaderValue};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::task::JoinHandle;

/// Default path of the host `tailscaled` LocalAPI socket on Linux.
pub const DEFAULT_TAILSCALED_SOCKET: &str = "/run/tailscale/tailscaled.sock";

const USER_LOGIN: HeaderName = HeaderName::from_static("tailscale-user-login");
const USER_NAME: HeaderName = HeaderName::from_static("tailscale-user-name");
const X_FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");

/// Headers that `tailscale serve` sets itself, after removing client copies.
const SERVE_HEADERS: [&str; 5] = [
    "tailscale-user-login",
    "tailscale-user-name",
    "tailscale-user-profile-pic",
    "tailscale-headers-info",
    "tailscale-app-capabilities",
];

/// Largest LocalAPI WhoIs response accepted (it includes the peer's CapMap).
const MAX_WHOIS_RESPONSE: usize = 256 * 1024;

/// Permission bits for an app socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketMode {
    /// `0600`: the offscript user, plus root (a root `tailscaled` connects
    /// regardless of mode).
    OwnerOnly,
    /// `0660`: also the socket's group, for a non-root `tailscaled` that shares
    /// a group with offscript.
    OwnerAndGroup,
}

impl SocketMode {
    pub const fn bits(self) -> u32 {
        match self {
            SocketMode::OwnerOnly => 0o600,
            SocketMode::OwnerAndGroup => 0o660,
        }
    }
}

/// Where a request's tailnet identity comes from.
#[derive(Clone)]
pub enum IdentitySource {
    /// No identity. All `Tailscale-*` headers are removed.
    Anonymous,
    /// Trust the `Tailscale-User-*` headers that `tailscale serve` injects.
    /// Serve removes client copies first, so they are trustworthy only when
    /// nobody but `tailscaled` can connect; binding requires
    /// [`ListenerOptions::trusted_peer_uids`] for this mode. Serve sets no user
    /// headers for tagged source devices, so tag rules need `LocalApiWhoIs`.
    ServeHeaders,
    /// Ask `tailscaled` who owns the caller address that serve forwards in
    /// `X-Forwarded-For`, through the bounded TTL cache in the client.
    LocalApiWhoIs(Arc<LocalApiWhoIsClient>),
}

/// Per-app access rule checked before the app handler runs.
///
/// With both lists empty any caller is admitted, subject to
/// `require_tailscale_identity`. Otherwise a caller is admitted when its login
/// is in `allowed_logins` (ASCII case-insensitive) or one of its node tags is
/// in `allowed_tags`.
#[derive(Clone, Debug, Default)]
pub struct TailscaleAclCheck {
    pub allowed_logins: Vec<String>,
    pub allowed_tags: Vec<String>,
    pub require_tailscale_identity: bool,
}

impl TailscaleAclCheck {
    fn needs_identity(&self) -> bool {
        self.require_tailscale_identity || !self.allowed_logins.is_empty() || !self.allowed_tags.is_empty()
    }

    fn is_open(&self) -> bool {
        self.allowed_logins.is_empty() && self.allowed_tags.is_empty()
    }

    fn admits_login(&self, login: &[u8]) -> bool {
        self.allowed_logins.iter().any(|allowed| allowed.as_bytes().eq_ignore_ascii_case(login))
    }

    fn admits_peer(&self, peer: &TailscalePeer) -> bool {
        self.is_open()
            || peer.login.as_deref().is_some_and(|login| self.admits_login(login.as_bytes()))
            || peer.tags.iter().any(|tag| self.allowed_tags.iter().any(|allowed| allowed == &**tag))
    }
}

#[derive(Clone)]
pub struct TailscaleAuthPolicy {
    pub identity: IdentitySource,
    pub acl: TailscaleAclCheck,
}

impl Default for TailscaleAuthPolicy {
    fn default() -> Self {
        Self { identity: IdentitySource::Anonymous, acl: TailscaleAclCheck::default() }
    }
}

/// One hosted app and its listener policy.
#[derive(Clone)]
pub struct AppListenerConfig {
    /// DNS label (`[a-z0-9-]`, 1..=63 characters, no leading or trailing
    /// `-`). It names the socket file and the `svc:<app>` Tailscale Service.
    pub app: String,
    pub mode: SocketMode,
    pub policy: TailscaleAuthPolicy,
    /// Accepted `Host` values, port and trailing dot ignored. When empty the
    /// host is not checked; routing is pinned to the socket either way.
    pub allowed_hosts: Vec<String>,
}

impl AppListenerConfig {
    pub fn new(app: impl Into<String>) -> Self {
        Self {
            app: app.into(),
            mode: SocketMode::OwnerOnly,
            policy: TailscaleAuthPolicy::default(),
            allowed_hosts: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ListenerOptions {
    /// When set, connections whose `SO_PEERCRED` uid is not listed are closed
    /// before any byte is read. Use `[0]` for a root `tailscaled`.
    pub trusted_peer_uids: Option<Vec<u32>>,
    /// How long a connection may wait for the next request head (default
    /// [`DEFAULT_IDLE_TIMEOUT`]).
    pub idle_timeout: Option<Duration>,
    /// Tracks connections for [`ConnectionSet::drain`]; share one set across
    /// listeners to drain them together.
    pub connections: ConnectionSet,
}

/// How long a connection may sit between requests, and how long a request
/// head may take to arrive. Both are hyper's `header_read_timeout`, which
/// hyper 1.x re-arms whenever a keep-alive connection goes idle, so they
/// cannot be set separately.
///
/// `tailscaled`'s serve proxy pools connections in a Go `http.Transport` with
/// `IdleConnTimeout: 90s` (tailscale v1.104.5, `ipn/ipnlocal/serve.go`).
/// 120 s outlasts that by 30 s, so `tailscaled` always closes an idle pooled
/// connection first, and never sends a request into a connection we are
/// closing. A peer that starts a request head and stalls is still cut off,
/// after 120 s.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(120);

/// The connections served by one or more listeners, for a graceful drain.
/// Cost per connection: one counter update at open and close and one watch
/// receiver; nothing per request.
#[derive(Clone)]
pub struct ConnectionSet(Arc<ConnectionsInner>);

/// [`ConnectionsInner::stop`] phases.
const SERVING: u8 = 0;
const DRAINING: u8 = 1;
const CLOSING: u8 = 2;

struct ConnectionsInner {
    stop: tokio::sync::watch::Sender<u8>,
    active: std::sync::atomic::AtomicUsize,
    closed: tokio::sync::Notify,
}

impl Default for ConnectionSet {
    fn default() -> Self {
        Self(Arc::new(ConnectionsInner {
            stop: tokio::sync::watch::channel(SERVING).0,
            active: std::sync::atomic::AtomicUsize::new(0),
            closed: tokio::sync::Notify::new(),
        }))
    }
}

impl std::fmt::Debug for ConnectionSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionSet").field("active", &self.active()).finish()
    }
}

impl ConnectionSet {
    /// Open connections.
    pub fn active(&self) -> usize {
        self.0.active.load(Ordering::Acquire)
    }

    /// Asks every connection to finish the request it is serving and close;
    /// idle ones close at once. Waits until none is left or `grace` has
    /// passed; then closes the rest and returns how many that was. Stop
    /// accepting first (`ServeHandle::shutdown`), or new connections join
    /// the count.
    pub async fn drain(&self, grace: Duration) -> usize {
        self.0.stop.send_replace(DRAINING);
        let deadline = tokio::time::Instant::now() + grace;
        loop {
            let closed = self.0.closed.notified();
            tokio::pin!(closed);
            closed.as_mut().enable();
            let active = self.active();
            if active == 0 {
                return 0;
            }
            if tokio::time::timeout_at(deadline, closed).await.is_err() {
                self.0.stop.send_replace(CLOSING);
                return self.active();
            }
        }
    }
}

async fn reached(stop: &mut tokio::sync::watch::Receiver<u8>, phase: u8) {
    let _ = stop.wait_for(|p| *p >= phase).await;
}

struct ConnectionGuard(ConnectionSet);

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        if self.0.0.active.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.0.0.closed.notify_waiters();
        }
    }
}

/// Serves one HTTP/1.1 connection (with upgrades) as part of `connections`.
/// With `idle_timeout`, the connection is closed after that long without a
/// complete request head (see [`DEFAULT_IDLE_TIMEOUT`]). On
/// [`ConnectionSet::drain`] the current request finishes and the connection
/// closes; one still open when the grace runs out is dropped.
pub async fn serve_connection<I, S, B>(io: I, service: S, idle_timeout: Option<Duration>, connections: ConnectionSet)
where
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
    S: hyper::service::HttpService<Incoming, ResBody = B>,
    S::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    B: Body + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    connections.0.active.fetch_add(1, Ordering::AcqRel);
    let mut stop = connections.0.stop.subscribe();
    let _guard = ConnectionGuard(connections);
    let mut builder = hyper::server::conn::http1::Builder::new();
    builder.keep_alive(true);
    if let Some(timeout) = idle_timeout {
        builder.timer(TokioTimer::new()).header_read_timeout(timeout);
    }
    // `with_upgrades` lets handlers take over WebSocket / CONNECT upgrades.
    let conn = builder.serve_connection(io, service).with_upgrades();
    tokio::pin!(conn);
    tokio::select! {
        _ = conn.as_mut() => {}
        _ = reached(&mut stop, DRAINING) => {
            conn.as_mut().graceful_shutdown();
            tokio::select! {
                _ = conn.as_mut() => {}
                _ = reached(&mut stop, CLOSING) => {}
            }
        }
    }
}

/// The app a socket is bound to, with its admission policy.
pub struct AppRoute {
    app: Box<str>,
    socket_path: PathBuf,
    policy: TailscaleAuthPolicy,
    allowed_hosts: Box<[Box<str>]>,
}

impl AppRoute {
    pub fn app(&self) -> &str {
        &self.app
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

/// A tailnet caller as reported by LocalAPI WhoIs.
#[derive(Debug)]
pub struct TailscalePeer {
    /// `None` for tagged devices, which have no user identity.
    pub login: Option<Box<str>>,
    pub display_name: Box<str>,
    /// MagicDNS name of the calling node, without the trailing dot.
    pub node_name: Box<str>,
    pub tags: Box<[Box<str>]>,
    login_header: Option<HeaderValue>,
    name_header: Option<HeaderValue>,
}

/// How the caller of an admitted request was identified.
#[derive(Clone, Debug)]
pub enum RequestIdentity {
    Anonymous,
    /// The request carries the `Tailscale-User-*` headers set by `tailscale
    /// serve`; any other `Tailscale-*` header was removed.
    ServeHeaders,
    /// Identified through LocalAPI WhoIs. `Tailscale-User-Login` and
    /// `Tailscale-User-Name` were replaced with values from this peer.
    Verified(Arc<TailscalePeer>),
}

/// What the app handler receives besides the request.
pub struct AppRequestContext {
    pub route: Arc<AppRoute>,
    pub identity: RequestIdentity,
}

struct BoundApp {
    route: Arc<AppRoute>,
    listener: std::os::unix::net::UnixListener,
    guard: SocketFileGuard,
}

/// The bound per-app sockets. Socket files are removed when the listeners (or
/// the serve tasks that own them) are dropped.
pub struct IsolatedUnixListeners {
    apps: Vec<BoundApp>,
    trusted_peer_uids: Option<Arc<[u32]>>,
    idle_timeout: Duration,
    connections: ConnectionSet,
}

impl IsolatedUnixListeners {
    /// Binds `<socket_dir>/<app>.sock` for every app. Each socket is bound
    /// under a temporary name, given its mode, and renamed into place, so the
    /// public name never refers to a socket with umask permissions, and a
    /// stale socket from a previous run is replaced atomically. A socket at the
    /// name that still accepts connections, or a non-socket file, is an error.
    ///
    /// Creates `socket_dir` with mode `0750` if missing and refuses a directory
    /// that is group- or world-writable.
    pub fn bind(socket_dir: &Path, apps: Vec<AppListenerConfig>, options: ListenerOptions) -> io::Result<Self> {
        prepare_socket_dir(socket_dir)?;
        let mut bound: Vec<BoundApp> = Vec::with_capacity(apps.len());
        for config in apps {
            validate_app_name(&config.app)?;
            if bound.iter().any(|b| *b.route.app == *config.app) {
                return Err(invalid(format!("app {:?} is listed twice", config.app)));
            }
            if matches!(config.policy.identity, IdentitySource::ServeHeaders) {
                if options.trusted_peer_uids.is_none() {
                    return Err(invalid(format!(
                        "app {:?}: serve identity headers need trusted_peer_uids",
                        config.app
                    )));
                }
                if !config.policy.acl.allowed_tags.is_empty() {
                    return Err(invalid(format!(
                        "app {:?}: serve headers carry no tags; allowed_tags needs LocalApiWhoIs",
                        config.app
                    )));
                }
            }
            if matches!(config.policy.identity, IdentitySource::Anonymous) && config.policy.acl.needs_identity() {
                return Err(invalid(format!("app {:?}: the ACL needs an identity source", config.app)));
            }
            let path = socket_dir.join(format!("{}.sock", config.app));
            let (listener, guard) = bind_socket(socket_dir, &config.app, &path, config.mode)?;
            let allowed_hosts = config.allowed_hosts.iter().map(|h| normalize_host(h).to_ascii_lowercase().into()).collect();
            bound.push(BoundApp {
                route: Arc::new(AppRoute {
                    app: config.app.into(),
                    socket_path: path,
                    policy: config.policy,
                    allowed_hosts,
                }),
                listener,
                guard,
            });
        }
        Ok(Self {
            apps: bound,
            trusted_peer_uids: options.trusted_peer_uids.map(Into::into),
            idle_timeout: options.idle_timeout.unwrap_or(DEFAULT_IDLE_TIMEOUT),
            connections: options.connections,
        })
    }

    pub fn routes(&self) -> impl Iterator<Item = &Arc<AppRoute>> {
        self.apps.iter().map(|b| &b.route)
    }

    /// Serves HTTP/1.1 on every socket. Rejected requests get a short
    /// plain-text response and never reach `handler`.
    pub fn serve<H, F, B>(self, handler: H) -> io::Result<ServeHandle>
    where
        H: Fn(AppRequestContext, Request<Incoming>) -> F + Send + Sync + 'static,
        F: Future<Output = Response<B>> + Send + 'static,
        B: Body<Data = Bytes> + Send + 'static,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let handler = Arc::new(handler);
        let mut tasks = Vec::with_capacity(self.apps.len());
        let mut sockets = Vec::with_capacity(self.apps.len());
        for app in self.apps {
            app.listener.set_nonblocking(true)?;
            let listener = UnixListener::from_std(app.listener)?;
            sockets.push(app.guard.identity());
            tasks.push(tokio::spawn(accept_loop(
                listener,
                app.guard,
                app.route,
                self.trusted_peer_uids.clone(),
                handler.clone(),
                self.idle_timeout,
                self.connections.clone(),
            )));
        }
        Ok(ServeHandle { tasks, sockets })
    }
}

/// Serves a local control endpoint (health, metrics) on `<socket_dir>/<file_name>`
/// with the given mode. There is no tailnet admission: `handler` sees every
/// request from any process that can connect, so do not publish this socket
/// through `tailscale serve`.
///
/// `file_name` must start with `_` and contain no `/`. App names never
/// contain `_` and temporary names start with `.`, so the control socket
/// cannot collide with `<app>.sock` or a bind in progress.
pub fn serve_control_socket<H, F, B>(
    socket_dir: &Path,
    file_name: &str,
    mode: SocketMode,
    connections: ConnectionSet,
    handler: H,
) -> io::Result<ServeHandle>
where
    H: Fn(Request<Incoming>) -> F + Send + Sync + 'static,
    F: Future<Output = Response<B>> + Send + 'static,
    B: Body<Data = Bytes> + Send + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    if !file_name.starts_with('_') || file_name.contains('/') || file_name.len() > 64 {
        return Err(invalid(format!("control socket name {file_name:?} must start with _ and contain no /")));
    }
    prepare_socket_dir(socket_dir)?;
    let path = socket_dir.join(file_name);
    let (listener, guard) = bind_socket(socket_dir, file_name, &path, mode)?;
    listener.set_nonblocking(true)?;
    let listener = UnixListener::from_std(listener)?;
    let socket = guard.identity();
    let handler = Arc::new(handler);
    let task = tokio::spawn(async move {
        let _guard = guard;
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            };
            let handler = handler.clone();
            let service = hyper::service::service_fn(move |req| {
                let response = handler(req);
                async move { Ok::<_, Infallible>(response.await) }
            });
            tokio::spawn(serve_connection(
                TokioIo::new(stream),
                service,
                Some(Duration::from_secs(30)),
                connections.clone(),
            ));
        }
    });
    Ok(ServeHandle { tasks: vec![task], sockets: vec![socket] })
}

/// Why a served socket can no longer be reached by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketFault {
    /// Nothing at the path (unlinked by a tmp cleaner, an operator, or a
    /// recreated runtime directory). The listener still holds a nameless
    /// inode that nobody can connect to.
    Missing,
    /// The path names another file or socket now.
    Replaced,
    /// The path cannot be inspected (for example the directory became
    /// unreadable).
    Inaccessible,
    /// The accept task ended (panic or abort).
    AcceptTaskEnded,
}

impl std::fmt::Display for SocketFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            SocketFault::Missing => "socket file missing",
            SocketFault::Replaced => "socket path replaced",
            SocketFault::Inaccessible => "socket path inaccessible",
            SocketFault::AcceptTaskEnded => "accept task ended",
        })
    }
}

/// Path and inode of a socket this process bound.
struct SocketIdentity {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

/// Stops accepting and removes the socket files when shut down or dropped.
/// Connections already accepted finish on their own.
pub struct ServeHandle {
    tasks: Vec<JoinHandle<()>>,
    /// Parallel to `tasks`.
    sockets: Vec<SocketIdentity>,
}

impl ServeHandle {
    /// Checks that every socket path still names the inode bound here and
    /// that every accept task runs: one `lstat` per socket, no allocation.
    pub fn check(&self) -> Result<(), SocketFault> {
        for (task, socket) in self.tasks.iter().zip(&self.sockets) {
            if task.is_finished() {
                return Err(SocketFault::AcceptTaskEnded);
            }
            match fs::symlink_metadata(&socket.path) {
                Ok(meta) if meta.dev() == socket.dev && meta.ino() == socket.ino => {}
                Ok(_) => return Err(SocketFault::Replaced),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(SocketFault::Missing),
                Err(_) => return Err(SocketFault::Inaccessible),
            }
        }
        Ok(())
    }

    /// Test hook: ends the accept tasks (as a panic would) but keeps the
    /// handle.
    #[cfg(test)]
    pub(crate) fn abort_accept_tasks(&self) {
        for task in &self.tasks {
            task.abort();
        }
    }

    pub async fn shutdown(mut self) {
        for task in &self.tasks {
            task.abort();
        }
        for task in self.tasks.drain(..) {
            let _ = task.await;
        }
    }
}

impl Drop for ServeHandle {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

async fn accept_loop<H, F, B>(
    listener: UnixListener,
    guard: SocketFileGuard,
    route: Arc<AppRoute>,
    trusted_peer_uids: Option<Arc<[u32]>>,
    handler: Arc<H>,
    idle_timeout: Duration,
    connections: ConnectionSet,
) where
    H: Fn(AppRequestContext, Request<Incoming>) -> F + Send + Sync + 'static,
    F: Future<Output = Response<B>> + Send + 'static,
    B: Body<Data = Bytes> + Send + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    // Dropped (removing the socket file) when this task ends or is aborted.
    let _guard = guard;
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(_) => {
                // EMFILE and friends: back off instead of spinning.
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            }
        };
        if let Some(uids) = &trusted_peer_uids {
            match stream.peer_cred() {
                Ok(cred) if uids.contains(&cred.uid()) => {}
                _ => continue,
            }
        }
        let route = route.clone();
        let handler = handler.clone();
        let service = hyper::service::service_fn(move |req| {
            let route = route.clone();
            let handler = handler.clone();
            async move { Ok::<_, Infallible>(handle_request(route, &*handler, req).await) }
        });
        tokio::spawn(serve_connection(TokioIo::new(stream), service, Some(idle_timeout), connections.clone()));
    }
}

async fn handle_request<H, F, B>(
    route: Arc<AppRoute>,
    handler: &H,
    mut req: Request<Incoming>,
) -> Response<Either<Full<Bytes>, B>>
where
    H: Fn(AppRequestContext, Request<Incoming>) -> F,
    F: Future<Output = Response<B>>,
{
    match admit(&route, req.headers_mut()).await {
        Ok(identity) => handler(AppRequestContext { route, identity }, req).await.map(Either::Right),
        Err((status, message)) => {
            let mut response = Response::new(Either::Left(Full::new(Bytes::from_static(message.as_bytes()))));
            *response.status_mut() = status;
            response.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
            response
        }
    }
}

type Rejection = (StatusCode, &'static str);

const FORBIDDEN: Rejection = (StatusCode::FORBIDDEN, "forbidden\n");

/// Checks the host, removes untrusted `Tailscale-*` headers, identifies the
/// caller, and applies the app's ACL.
async fn admit(route: &AppRoute, headers: &mut HeaderMap) -> Result<RequestIdentity, Rejection> {
    if !route.allowed_hosts.is_empty() {
        let host = headers.get(HOST).and_then(|v| v.to_str().ok()).map(normalize_host);
        if !host.is_some_and(|h| route.allowed_hosts.iter().any(|a| a.eq_ignore_ascii_case(h))) {
            return Err((StatusCode::MISDIRECTED_REQUEST, "misdirected request\n"));
        }
    }
    let acl = &route.policy.acl;
    match &route.policy.identity {
        IdentitySource::Anonymous => {
            strip_tailscale_headers(headers, false);
            Ok(RequestIdentity::Anonymous)
        }
        IdentitySource::ServeHeaders => {
            strip_tailscale_headers(headers, true);
            let mut logins = headers.get_all(USER_LOGIN).iter();
            let login = logins.next();
            if logins.next().is_some() {
                return Err((StatusCode::BAD_REQUEST, "ambiguous tailscale identity\n"));
            }
            match login {
                Some(login) if acl.is_open() || acl.admits_login(login.as_bytes()) => Ok(RequestIdentity::ServeHeaders),
                Some(_) => Err(FORBIDDEN),
                None if acl.needs_identity() => Err(FORBIDDEN),
                None => Ok(RequestIdentity::Anonymous),
            }
        }
        IdentitySource::LocalApiWhoIs(client) => {
            let caller = forwarded_tailnet_addr(headers);
            strip_tailscale_headers(headers, false);
            let peer = match caller {
                Some(addr) => match client.whois(addr).await {
                    Ok(peer) => peer,
                    Err(_) if acl.needs_identity() => {
                        return Err((StatusCode::SERVICE_UNAVAILABLE, "tailscale identity unavailable\n"));
                    }
                    Err(_) => None,
                },
                None => None,
            };
            match peer {
                Some(peer) if acl.admits_peer(&peer) => {
                    if let Some(login) = &peer.login_header {
                        headers.insert(USER_LOGIN, login.clone());
                    }
                    if let Some(name) = &peer.name_header {
                        headers.insert(USER_NAME, name.clone());
                    }
                    Ok(RequestIdentity::Verified(peer))
                }
                Some(_) => Err(FORBIDDEN),
                None if acl.needs_identity() => Err(FORBIDDEN),
                None => Ok(RequestIdentity::Anonymous),
            }
        }
    }
}

/// Removes `tailscale-*` and `x-tailscale-*` headers, except the ones
/// `tailscale serve` sets when `keep_serve` is true. Allocates only when a
/// header must be removed.
fn strip_tailscale_headers(headers: &mut HeaderMap, keep_serve: bool) {
    let mut doomed: Option<Vec<HeaderName>> = None;
    for name in headers.keys() {
        let n = name.as_str();
        if (n.starts_with("tailscale-") || n.starts_with("x-tailscale-")) && !(keep_serve && SERVE_HEADERS.contains(&n)) {
            doomed.get_or_insert_with(Vec::new).push(name.clone());
        }
    }
    for name in doomed.into_iter().flatten() {
        headers.remove(&name);
    }
}

/// The caller address appended by the nearest proxy (`tailscaled`), if it is
/// a Tailscale address (100.64.0.0/10 or fd7a:115c:a1e0::/48).
fn forwarded_tailnet_addr(headers: &HeaderMap) -> Option<IpAddr> {
    let last = headers.get_all(X_FORWARDED_FOR).iter().next_back()?;
    let entry = last.to_str().ok()?.rsplit(',').next()?.trim();
    let addr: IpAddr = entry.parse().ok()?;
    is_tailnet_addr(addr).then_some(addr)
}

fn is_tailnet_addr(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 100 && (o[1] & 0xc0) == 64
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
        }
    }
}

/// `Host` without port or trailing dot.
fn normalize_host(host: &str) -> &str {
    let host = if host.starts_with('[') {
        host.find(']').map_or(host, |end| &host[..=end])
    } else {
        match host.rsplit_once(':') {
            Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
            _ => host,
        }
    };
    host.strip_suffix('.').unwrap_or(host)
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn validate_app_name(app: &str) -> io::Result<()> {
    let ok = !app.is_empty()
        && app.len() <= 63
        && !app.starts_with('-')
        && !app.ends_with('-')
        && app.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok { Ok(()) } else { Err(invalid(format!("app name {app:?} is not a lowercase DNS label"))) }
}

fn prepare_socket_dir(dir: &Path) -> io::Result<()> {
    match fs::metadata(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::DirBuilder::new().recursive(true).mode(0o750).create(dir)?,
        Err(e) => return Err(e),
        Ok(_) => {}
    }
    let meta = fs::metadata(dir)?;
    if !meta.is_dir() {
        return Err(invalid(format!("{} is not a directory", dir.display())));
    }
    if meta.mode() & 0o022 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("socket dir {} is group- or world-writable", dir.display()),
        ));
    }
    Ok(())
}

/// Removes a socket file on drop if the name still refers to the inode this
/// process bound, so a successor's socket is left alone.
struct SocketFileGuard {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl SocketFileGuard {
    fn identity(&self) -> SocketIdentity {
        SocketIdentity { path: self.path.clone(), dev: self.dev, ino: self.ino }
    }
}

impl Drop for SocketFileGuard {
    fn drop(&mut self) {
        if let Ok(meta) = fs::symlink_metadata(&self.path)
            && meta.dev() == self.dev
            && meta.ino() == self.ino
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn bind_socket(
    dir: &Path,
    app: &str,
    path: &Path,
    mode: SocketMode,
) -> io::Result<(std::os::unix::net::UnixListener, SocketFileGuard)> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        Ok(meta) if !meta.file_type().is_socket() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} exists and is not a socket", path.display()),
            ));
        }
        Ok(_) => {
            if socket_accepts(path)? {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!("{} is served by a live process", path.display()),
                ));
            }
            // Stale: replaced by the rename below.
        }
    }
    let tmp = dir.join(format!(".{app}.sock.{}.tmp", std::process::id()));
    if fs::symlink_metadata(&tmp).is_ok_and(|m| m.file_type().is_socket()) {
        fs::remove_file(&tmp)?;
    }
    let listener = std::os::unix::net::UnixListener::bind(&tmp)?;
    let placed = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode.bits()))
        .and_then(|()| fs::rename(&tmp, path))
        .and_then(|()| fs::symlink_metadata(path));
    match placed {
        Ok(meta) => Ok((listener, SocketFileGuard { path: path.to_owned(), dev: meta.dev(), ino: meta.ino() })),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Non-blocking connect probe: true when a process is listening on `path`
/// (including a full backlog), false when the socket is stale.
fn socket_accepts(path: &Path) -> io::Result<bool> {
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: sockaddr_un is plain old data; all-zero is a valid value.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.len() >= addr.sun_path.len() {
        return Err(invalid(format!("socket path {} is too long", path.display())));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (dst, src) in addr.sun_path.iter_mut().zip(bytes) {
        *dst = *src as libc::c_char;
    }
    // SAFETY: plain socket(2) call; the result is checked before use.
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fd is a fresh descriptor owned by nothing else.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let len = (std::mem::size_of::<libc::sa_family_t>() + bytes.len()) as libc::socklen_t;
    // SAFETY: addr is a valid sockaddr_un and len covers the family and path.
    let rc = unsafe { libc::connect(fd.as_raw_fd(), (&raw const addr).cast::<libc::sockaddr>(), len) };
    if rc == 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    match err.raw_os_error() {
        Some(libc::ECONNREFUSED | libc::ENOENT) => Ok(false),
        Some(libc::EAGAIN | libc::EINPROGRESS) => Ok(true),
        _ => Err(err),
    }
}

struct CacheEntry {
    expires: Instant,
    peer: Option<Arc<TailscalePeer>>,
}

/// LocalAPI WhoIs client over `tailscaled`'s Unix socket, with a bounded TTL
/// cache keyed by caller address. Addresses `tailscaled` does not know are
/// cached for `negative_ttl` so unknown callers cannot force a query per
/// request. Concurrent misses for one address may each query.
pub struct LocalApiWhoIsClient {
    socket_path: PathBuf,
    capacity: usize,
    ttl: Duration,
    negative_ttl: Duration,
    timeout: Duration,
    cache: Mutex<HashMap<IpAddr, CacheEntry>>,
    queries: AtomicU64,
    /// Time and message of the most recent failed query.
    last_error: Mutex<Option<(std::time::SystemTime, String)>>,
}

impl LocalApiWhoIsClient {
    /// 256 entries, 60 s TTL, 5 s for unknown addresses, 2 s query timeout.
    pub fn new(socket_path: impl Into<PathBuf>) -> Self {
        Self {
            socket_path: socket_path.into(),
            capacity: 256,
            ttl: Duration::from_secs(60),
            negative_ttl: Duration::from_secs(5),
            timeout: Duration::from_secs(2),
            cache: Mutex::new(HashMap::new()),
            queries: AtomicU64::new(0),
            last_error: Mutex::new(None),
        }
    }

    pub fn with_cache(mut self, capacity: usize, ttl: Duration, negative_ttl: Duration) -> Self {
        self.capacity = capacity.max(1);
        self.ttl = ttl;
        self.negative_ttl = negative_ttl;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// LocalAPI queries made so far (cache misses).
    pub fn queries(&self) -> u64 {
        self.queries.load(Ordering::Relaxed)
    }

    /// When and why the most recent query failed, if any ever did.
    pub fn last_error(&self) -> Option<(std::time::SystemTime, String)> {
        self.last_error.lock().unwrap().clone()
    }

    /// The `tailscaled` socket this client queries.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// The peer owning `addr`, or `None` if `tailscaled` does not know it.
    pub async fn whois(&self, addr: IpAddr) -> io::Result<Option<Arc<TailscalePeer>>> {
        let now = Instant::now();
        if let Some(entry) = self.cache.lock().unwrap().get(&addr)
            && entry.expires > now
        {
            return Ok(entry.peer.clone());
        }
        self.queries.fetch_add(1, Ordering::Relaxed);
        let peer = match tokio::time::timeout(self.timeout, self.query(addr)).await {
            Ok(Ok(peer)) => peer,
            Ok(Err(e)) => return Err(self.record_error(e)),
            Err(_) => return Err(self.record_error(io::Error::new(io::ErrorKind::TimedOut, "tailscaled whois timed out"))),
        };
        let ttl = if peer.is_some() { self.ttl } else { self.negative_ttl };
        let mut cache = self.cache.lock().unwrap();
        if cache.len() >= self.capacity && !cache.contains_key(&addr) {
            cache.retain(|_, e| e.expires > now);
            if cache.len() >= self.capacity
                && let Some(oldest) = cache.iter().min_by_key(|(_, e)| e.expires).map(|(k, _)| *k)
            {
                cache.remove(&oldest);
            }
        }
        cache.insert(addr, CacheEntry { expires: now + ttl, peer: peer.clone() });
        Ok(peer)
    }

    fn record_error(&self, e: io::Error) -> io::Error {
        *self.last_error.lock().unwrap() = Some((std::time::SystemTime::now(), e.to_string()));
        e
    }

    async fn query(&self, addr: IpAddr) -> io::Result<Option<Arc<TailscalePeer>>> {
        let response = local_api_get(&self.socket_path, &format!("/localapi/v0/whois?addr={addr}")).await?;
        parse_whois_response(&response)
    }
}

/// One LocalAPI `GET` (HTTP/1.0, so the reply ends at EOF); returns the raw
/// response, at most [`MAX_WHOIS_RESPONSE`] bytes.
async fn local_api_get(socket: &Path, path_and_query: &str) -> io::Result<Vec<u8>> {
    let mut stream = UnixStream::connect(socket).await?;
    let request =
        format!("GET {path_and_query} HTTP/1.0\r\nHost: local-tailscaled.sock\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut response = Vec::new();
    (&mut stream).take(MAX_WHOIS_RESPONSE as u64 + 1).read_to_end(&mut response).await?;
    if response.len() > MAX_WHOIS_RESPONSE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "LocalAPI response too large"));
    }
    Ok(response)
}

/// What `tailscaled` reports about this host, from [`probe_tailscaled`].
#[derive(Clone, Debug)]
pub struct TailscaledProbe {
    /// `BackendState` from `/localapi/v0/status`: `Running` when serving;
    /// otherwise `NeedsLogin`, `NeedsMachineAuth`, `Stopped`, `Starting`, ….
    pub backend_state: String,
    pub serve: ServeTargets,
}

/// The Unix sockets that `tailscale serve` (node or Services entries)
/// proxies to, from `/localapi/v0/serve-config`. `Known` paths are sorted.
#[derive(Clone, Debug)]
pub enum ServeTargets {
    Known(Vec<PathBuf>),
    /// The serve config could not be read (`403` for a user that is
    /// neither root nor `tailscale set --operator`), with the reason.
    Unknown(String),
}

impl ServeTargets {
    /// `Some(true)` when some serve handler proxies to `unix:<socket>`;
    /// `None` when the config is unreadable.
    pub fn publishes(&self, socket: &Path) -> Option<bool> {
        match self {
            // Sorted by `probe_tailscaled`: O(log targets) per app.
            ServeTargets::Known(paths) => Some(paths.binary_search_by(|p| p.as_path().cmp(socket)).is_ok()),
            ServeTargets::Unknown(_) => None,
        }
    }
}

/// Reads the backend state and serve targets from `tailscaled`, each request
/// bounded by `timeout`. Changes nothing.
pub async fn probe_tailscaled(socket: &Path, timeout: Duration) -> io::Result<TailscaledProbe> {
    let get = |path: &'static str| async move {
        tokio::time::timeout(timeout, local_api_get(socket, path))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, format!("tailscaled {path} timed out")))?
    };
    let response = get("/localapi/v0/status?peers=false").await?;
    let (status, body) = parse_http_response(&response)?;
    if status != 200 {
        return Err(bad_data(&format!("status returned HTTP {status}")));
    }
    #[derive(serde::Deserialize)]
    struct Status {
        #[serde(rename = "BackendState")]
        backend_state: String,
    }
    let backend_state = serde_json::from_slice::<Status>(&body).map_err(|e| bad_data(&format!("status JSON: {e}")))?.backend_state;
    let response = get("/localapi/v0/serve-config").await?;
    let (status, body) = parse_http_response(&response)?;
    let serve = if status == 200 {
        let config: serde_json::Value =
            serde_json::from_slice(&body).map_err(|e| bad_data(&format!("serve-config JSON: {e}")))?;
        let mut paths = Vec::new();
        collect_unix_proxies(&config, &mut paths);
        paths.sort();
        paths.dedup();
        ServeTargets::Known(paths)
    } else {
        let reason = String::from_utf8_lossy(&body);
        ServeTargets::Unknown(format!("serve-config returned HTTP {status}: {}", reason.trim()))
    };
    Ok(TailscaledProbe { backend_state, serve })
}

/// Every `unix:<path>` target, wherever it sits: HTTP handlers
/// (`"Proxy"`, in node `Web`, `Services.<svc>.Web` and `Foreground`
/// sessions) and raw TCP forwards (`"TCPForward"`). In tailscale v1.104.5
/// (`ipn/serve.go`) both store the target as the literal `unix:/path` string.
fn collect_unix_proxies(value: &serde_json::Value, out: &mut Vec<PathBuf>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, v) in map {
                if (key == "Proxy" || key == "TCPForward")
                    && let Some(path) = v.as_str().and_then(|p| p.strip_prefix("unix:"))
                {
                    out.push(PathBuf::from(path));
                } else {
                    collect_unix_proxies(v, out);
                }
            }
        }
        serde_json::Value::Array(items) => items.iter().for_each(|v| collect_unix_proxies(v, out)),
        _ => {}
    }
}

fn bad_data(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

fn parse_whois_response(response: &[u8]) -> io::Result<Option<Arc<TailscalePeer>>> {
    let (status, body) = parse_http_response(response)?;
    match status {
        200 => {}
        404 => return Ok(None),
        _ => return Err(bad_data(&format!("whois returned HTTP {status}"))),
    }
    let parsed: WhoIsResponse = serde_json::from_slice(&body).map_err(|e| bad_data(&format!("whois JSON: {e}")))?;
    Ok(Some(Arc::new(parsed.into_peer())))
}

/// Status and (de-chunked) body of a LocalAPI response.
fn parse_http_response(response: &[u8]) -> io::Result<(u16, std::borrow::Cow<'_, [u8]>)> {
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| bad_data("LocalAPI response has no header terminator"))?;
    let head = std::str::from_utf8(&response[..split]).map_err(|_| bad_data("LocalAPI headers are not UTF-8"))?;
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| bad_data("LocalAPI response has no status"))?;
    let chunked = lines.any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.trim().eq_ignore_ascii_case("transfer-encoding") && value.trim().eq_ignore_ascii_case("chunked")
        })
    });
    let body = &response[split + 4..];
    Ok((status, if chunked { dechunk(body)?.into() } else { body.into() }))
}

fn dechunk(mut body: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(body.len());
    loop {
        let line_end = body.windows(2).position(|w| w == b"\r\n").ok_or_else(|| bad_data("truncated chunk"))?;
        let size_text = std::str::from_utf8(&body[..line_end]).map_err(|_| bad_data("bad chunk size"))?;
        let size_text = size_text.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16).map_err(|_| bad_data("bad chunk size"))?;
        body = &body[line_end + 2..];
        if size == 0 {
            return Ok(out);
        }
        if body.len() < size + 2 {
            return Err(bad_data("truncated chunk"));
        }
        out.extend_from_slice(&body[..size]);
        body = &body[size + 2..];
    }
}

#[derive(serde::Deserialize)]
struct WhoIsResponse {
    #[serde(rename = "Node")]
    node: Option<WhoIsNode>,
    #[serde(rename = "UserProfile")]
    user: Option<WhoIsUser>,
}

#[derive(serde::Deserialize)]
struct WhoIsNode {
    #[serde(rename = "Name", default)]
    name: String,
    #[serde(rename = "Tags", default)]
    tags: Option<Vec<String>>,
}

#[derive(serde::Deserialize)]
struct WhoIsUser {
    #[serde(rename = "LoginName", default)]
    login_name: String,
    #[serde(rename = "DisplayName", default)]
    display_name: String,
}

impl WhoIsResponse {
    fn into_peer(self) -> TailscalePeer {
        let (node_name, tags) = match self.node {
            Some(node) => (node.name, node.tags.unwrap_or_default()),
            None => (String::new(), Vec::new()),
        };
        let (login, display_name) = match self.user {
            // Tagged nodes report the "tagged-devices" pseudo-user.
            Some(user) if tags.is_empty() && !user.login_name.is_empty() => (Some(user.login_name), user.display_name),
            Some(user) => (None, user.display_name),
            None => (None, String::new()),
        };
        let login_header = login.as_deref().and_then(|l| HeaderValue::from_str(&q_encode(l)).ok());
        let name_header = (login.is_some() && !display_name.is_empty())
            .then(|| HeaderValue::from_str(&q_encode(&display_name)).ok())
            .flatten();
        TailscalePeer {
            login: login.map(Into::into),
            display_name: display_name.into(),
            node_name: node_name.strip_suffix('.').unwrap_or(&node_name).into(),
            tags: tags.into_iter().map(Into::into).collect(),
            login_header,
            name_header,
        }
    }
}

/// RFC 2047 "Q" encoding for non-ASCII header values, matching what
/// `tailscale serve` emits (`=?utf-8?q?Ferris_B=C3=BCller?=`). Printable ASCII
/// is returned unchanged.
fn q_encode(value: &str) -> String {
    if value.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        return value.to_owned();
    }
    let mut out = String::with_capacity(value.len() * 3 + 12);
    out.push_str("=?utf-8?q?");
    for b in value.bytes() {
        match b {
            b' ' => out.push('_'),
            b'=' | b'?' | b'_' => out.push_str(&format!("={b:02X}")),
            b'!'..=b'~' => out.push(b as char),
            _ => out.push_str(&format!("={b:02X}")),
        }
    }
    out.push_str("?=");
    out
}

/// One app to publish on the tailnet.
#[derive(Clone, Debug)]
pub struct TailscaleServiceSpec {
    /// App name; also the `svc:<app>` name and the MagicDNS label.
    pub app: String,
    /// HTTPS port on the app's own service VIP (normally 443).
    pub https_port: u16,
    /// HTTPS port on the host node in the single-node `tailscale serve`
    /// fallback, where all apps share one name and need distinct ports.
    pub fallback_https_port: u16,
    /// Grant sources, such as `tag:personal`, `group:family`, or
    /// `alice@example.com`.
    pub allowed_src: Vec<String>,
}

/// Setup steps for publishing per-app sockets on the tailnet.
#[derive(Clone, Debug)]
pub struct TailscaleServiceConfig {
    /// Run on the host (as root; serving a Unix socket requires it) to
    /// configure Tailscale Services backed by the app sockets.
    pub service_commands: Vec<String>,
    /// Policy-file fragment: host tag owner, service auto-approval, and one
    /// grant per app.
    pub policy_json: String,
    /// Fallback without Tailscale Services: one node, one HTTPS port per app.
    pub serve_fallback_commands: Vec<String>,
    /// Hostnames the apps answer on, for `AppListenerConfig::allowed_hosts`.
    pub service_urls: Vec<String>,
}

/// Builds the CLI commands and policy fragment that map
/// `https://<app>.<tailnet>` to `unix:<socket_dir>/<app>.sock`.
///
/// `tailnet` is the tailnet DNS suffix (`example-tailnet.ts.net`), `host_tag`
/// the tag of the service host (`tag:offscript-host`); service hosts must be
/// tagged. The Services configuration file (`tailscale serve set-config`)
/// documents only `http`, `https` and `tcp` host:port targets, so the Unix
/// sockets are configured through the CLI; `tailscale serve get-config --all`
/// captures the result for later `set-config` use.
pub fn generate_tailscale_service_config(
    socket_dir: &Path,
    tailnet: &str,
    host_tag: &str,
    specs: &[TailscaleServiceSpec],
) -> io::Result<TailscaleServiceConfig> {
    if !host_tag.starts_with("tag:") {
        return Err(invalid(format!("host tag {host_tag:?} must start with tag:")));
    }
    let tailnet = tailnet.trim_end_matches('.');
    let mut service_commands = Vec::with_capacity(specs.len());
    let mut serve_fallback_commands = Vec::with_capacity(specs.len());
    let mut service_urls = Vec::with_capacity(specs.len());
    let mut approvers = serde_json::Map::new();
    let mut grants = Vec::with_capacity(specs.len());
    let mut fallback_ports = Vec::with_capacity(specs.len());
    for spec in specs {
        validate_app_name(&spec.app)?;
        if spec.allowed_src.is_empty() {
            return Err(invalid(format!("app {:?} has no grant sources", spec.app)));
        }
        if fallback_ports.contains(&spec.fallback_https_port) {
            return Err(invalid(format!(
                "app {:?}: fallback HTTPS port {} is shared; the serve fallback needs one port per app",
                spec.app, spec.fallback_https_port
            )));
        }
        fallback_ports.push(spec.fallback_https_port);
        let socket = socket_dir.join(format!("{}.sock", spec.app));
        let socket = socket.to_str().ok_or_else(|| invalid("socket path is not UTF-8".into()))?;
        service_commands.push(format!(
            "tailscale serve --service=svc:{} --https={} unix:{socket}",
            spec.app, spec.https_port
        ));
        serve_fallback_commands.push(format!("tailscale serve --bg --https={} unix:{socket}", spec.fallback_https_port));
        service_urls.push(format!("{}.{tailnet}", spec.app));
        approvers.insert(format!("svc:{}", spec.app), serde_json::json!([host_tag]));
        grants.push(serde_json::json!({
            "src": spec.allowed_src,
            "dst": [format!("svc:{}", spec.app)],
            "ip": [spec.https_port.to_string()],
        }));
    }
    let policy = serde_json::json!({
        "tagOwners": { host_tag: ["autogroup:admin"] },
        "autoApprovers": { "services": approvers },
        "grants": grants,
    });
    Ok(TailscaleServiceConfig {
        service_commands,
        policy_json: serde_json::to_string_pretty(&policy).expect("policy JSON serializes"),
        serve_fallback_commands,
        service_urls,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    /// Short private directory: sun_path is limited to 108 bytes.
    fn test_dir() -> PathBuf {
        let dir = PathBuf::from(format!(
            "/tmp/ots-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn own_uid() -> u32 {
        // SAFETY: geteuid has no preconditions.
        unsafe { libc::geteuid() }
    }

    /// Sends one HTTP/1.1 request and returns (status, body).
    async fn request(path: &Path, host: &str, headers: &[(&str, &str)]) -> (u16, String) {
        let mut stream = UnixStream::connect(path).await.unwrap();
        let mut text = format!("GET / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
        for (name, value) in headers {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
        text.push_str("\r\n");
        stream.write_all(text.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        // A connection closed unread (untrusted peer) may reset.
        match stream.read_to_end(&mut response).await {
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => response.clear(),
            result => {
                result.unwrap();
            }
        }
        let response = String::from_utf8(response).unwrap();
        let status = response.split(' ').nth(1).unwrap_or("0").parse().unwrap();
        let body = response.split_once("\r\n\r\n").map(|(_, b)| b.to_owned()).unwrap_or_default();
        (status, body)
    }

    /// Echoes the pinned app, the identity, and the Tailscale headers the
    /// handler sees, and counts handler calls (VM wakeups).
    fn echo_handler(
        calls: Arc<AtomicUsize>,
    ) -> impl Fn(AppRequestContext, Request<Incoming>) -> std::future::Ready<Response<Full<Bytes>>> + Send + Sync + 'static
    {
        move |ctx, req| {
            calls.fetch_add(1, Ordering::Relaxed);
            let mut seen: Vec<String> = req
                .headers()
                .iter()
                .filter(|(n, _)| n.as_str().contains("tailscale"))
                .map(|(n, v)| format!("{}={}", n, v.to_str().unwrap_or("?")))
                .collect();
            seen.sort();
            let identity = match &ctx.identity {
                RequestIdentity::Anonymous => "anonymous".to_owned(),
                RequestIdentity::ServeHeaders => "serve".to_owned(),
                RequestIdentity::Verified(peer) => format!("verified:{}:{}", peer.node_name, peer.tags.join("+")),
            };
            let body = format!("app={} identity={} headers=[{}]", ctx.route.app(), identity, seen.join(","));
            std::future::ready(Response::new(Full::new(Bytes::from(body))))
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn per_app_sockets_pin_routing_and_reject_misdirected_hosts() {
        let dir = test_dir();
        let mut vaultwarden = AppListenerConfig::new("vaultwarden");
        vaultwarden.allowed_hosts = vec!["vaultwarden.tailnet.ts.net".into(), "vaultwarden".into()];
        let notes = AppListenerConfig::new("notes");
        let listeners = IsolatedUnixListeners::bind(
            &dir,
            vec![vaultwarden, notes],
            ListenerOptions { trusted_peer_uids: Some(vec![own_uid()]), ..Default::default() },
        )
        .unwrap();
        let vw_sock = dir.join("vaultwarden.sock");
        let notes_sock = dir.join("notes.sock");
        for sock in [&vw_sock, &notes_sock] {
            let meta = fs::symlink_metadata(sock).unwrap();
            assert!(meta.file_type().is_socket());
            assert_eq!(meta.mode() & 0o777, 0o600);
        }
        assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o750);
        let calls = Arc::new(AtomicUsize::new(0));
        let handle = listeners.serve(echo_handler(calls.clone())).unwrap();

        let mut tasks = Vec::new();
        for i in 0..16 {
            let (sock, host, app) = if i % 2 == 0 {
                (vw_sock.clone(), "vaultwarden.tailnet.ts.net:443", "vaultwarden")
            } else {
                (notes_sock.clone(), "notes.tailnet.ts.net", "notes")
            };
            tasks.push(tokio::spawn(async move {
                let (status, body) = request(&sock, host, &[]).await;
                assert_eq!(status, 200, "{body}");
                assert!(body.starts_with(&format!("app={app} ")), "{body}");
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }

        // A notes request claiming the vaultwarden host still reaches notes.
        let (status, body) = request(&notes_sock, "vaultwarden.tailnet.ts.net", &[]).await;
        assert_eq!(status, 200);
        assert!(body.starts_with("app=notes "), "{body}");
        // With allowed_hosts the mismatch is refused outright.
        let before = calls.load(Ordering::Relaxed);
        let (status, _) = request(&vw_sock, "notes.tailnet.ts.net", &[]).await;
        assert_eq!(status, 421);
        let (status, _) = request(&vw_sock, "VaultWarden.tailnet.ts.net.", &[]).await;
        assert_eq!(status, 200);
        assert_eq!(calls.load(Ordering::Relaxed), before + 1);

        // Anonymous apps drop every Tailscale header.
        let (_, body) = request(&notes_sock, "notes", &[("Tailscale-User-Login", "mallory@evil")]).await;
        assert!(body.ends_with("identity=anonymous headers=[]"), "{body}");

        handle.shutdown().await;
        assert!(!vw_sock.exists() && !notes_sock.exists(), "sockets removed on shutdown");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn serve_config_unix_targets_are_found_wherever_they_are() {
        // Shapes from tailscale v1.104.5 `ipn/serve.go`.
        let config = serde_json::json!({
            "TCP": { "443": { "HTTPS": true }, "5432": { "TCPForward": "unix:/run/apps/db.sock" } },
            "Web": { "host.t.ts.net:443": { "Handlers": {
                "/": { "Proxy": "http://127.0.0.1:3773" },
                "/notes": { "Proxy": "unix:/run/apps/notes.sock" }
            } } },
            "Services": { "svc:vault": { "TCP": { "443": { "HTTPS": true } }, "Web": {
                "vault.t.ts.net:443": { "Handlers": { "/": { "Proxy": "unix:/run/apps/vault.sock" } } }
            } } },
            "Foreground": { "session": { "Web": { "host.t.ts.net:8443": { "Handlers": {
                "/": { "Proxy": "unix:/run/apps/fg.sock" }
            } } } } }
        });
        let mut paths = Vec::new();
        collect_unix_proxies(&config, &mut paths);
        paths.sort();
        let expected: Vec<PathBuf> =
            ["db", "fg", "notes", "vault"].iter().map(|a| PathBuf::from(format!("/run/apps/{a}.sock"))).collect();
        assert_eq!(paths, expected);
        let targets = ServeTargets::Known(paths);
        assert_eq!(targets.publishes(Path::new("/run/apps/vault.sock")), Some(true));
        assert_eq!(targets.publishes(Path::new("/run/apps/other.sock")), Some(false));
        assert_eq!(ServeTargets::Unknown("403".into()).publishes(Path::new("/x")), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn serve_handle_check_detects_unlinked_and_replaced_sockets() {
        let dir = test_dir();
        let listeners = IsolatedUnixListeners::bind(&dir, vec![AppListenerConfig::new("app")], ListenerOptions::default()).unwrap();
        let handle = listeners.serve(echo_handler(Arc::new(AtomicUsize::new(0)))).unwrap();
        let sock = dir.join("app.sock");
        assert_eq!(handle.check(), Ok(()));
        fs::remove_file(&sock).unwrap();
        assert_eq!(handle.check(), Err(SocketFault::Missing));
        fs::write(&sock, b"not a socket").unwrap();
        assert_eq!(handle.check(), Err(SocketFault::Replaced));
        fs::remove_file(&sock).unwrap();
        let control = serve_control_socket(&dir, "_admin.sock", SocketMode::OwnerOnly, ConnectionSet::default(), |_req: Request<Incoming>| {
            std::future::ready(Response::new(Full::new(Bytes::from_static(b"ok"))))
        })
        .unwrap();
        assert_eq!(control.check(), Ok(()));
        assert_eq!(request(&dir.join("_admin.sock"), "x", &[]).await, (200, "ok".to_owned()));
        assert!(serve_control_socket(&dir, "app.sock", SocketMode::OwnerOnly, ConnectionSet::default(), |_req: Request<Incoming>| {
            std::future::ready(Response::new(Full::new(Bytes::new())))
        })
        .is_err());
        handle.shutdown().await;
        control.shutdown().await;
        assert!(!dir.join("_admin.sock").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// The idle close must come after `tailscaled`'s pool gives up on a
    /// connection (Go `IdleConnTimeout: 90s`), with margin.
    const _: () = assert!(DEFAULT_IDLE_TIMEOUT.as_secs() >= 90 + 15);

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn idle_connections_close_after_the_idle_timeout_and_busy_ones_stay() {
        let dir = test_dir();
        let idle_timeout = Duration::from_millis(400);
        let listeners = IsolatedUnixListeners::bind(
            &dir,
            vec![AppListenerConfig::new("app")],
            ListenerOptions { idle_timeout: Some(idle_timeout), ..Default::default() },
        )
        .unwrap();
        let handle = listeners.serve(echo_handler(Arc::new(AtomicUsize::new(0)))).unwrap();
        let sock = dir.join("app.sock");
        let get = b"GET / HTTP/1.1\r\nHost: app\r\n\r\n";
        let mut buf = [0u8; 4096];
        let start = Instant::now();
        // Idle after one request.
        let mut idle = UnixStream::connect(&sock).await.unwrap();
        idle.write_all(get).await.unwrap();
        assert!(idle.read(&mut buf).await.unwrap() > 0);
        // Head started, never finished.
        let mut stalled = UnixStream::connect(&sock).await.unwrap();
        stalled.write_all(b"GET / HTTP/1.1\r\nHo").await.unwrap();
        // Busy: a request every 150 ms, past several idle timeouts.
        let mut busy = UnixStream::connect(&sock).await.unwrap();
        for _ in 0..8 {
            tokio::time::sleep(Duration::from_millis(150)).await;
            busy.write_all(get).await.unwrap();
            assert!(busy.read(&mut buf).await.unwrap() > 0, "busy connection kept");
        }
        assert!(start.elapsed() > idle_timeout * 2);
        for (name, conn) in [("idle", &mut idle), ("stalled", &mut stalled)] {
            let n = tokio::time::timeout(Duration::from_secs(2), conn.read(&mut buf)).await.unwrap().unwrap_or(0);
            // The stalled peer may get a 408 before the close.
            assert!(n == 0 || buf[..n].starts_with(b"HTTP/1.1 408"), "{name} connection closed");
        }
        handle.shutdown().await;
        let _ = fs::remove_dir_all(&dir);
    }

    /// Read-only probe of the host's real `tailscaled`:
    /// `--include-ignored --nocapture live_tailscaled`.
    #[tokio::test]
    #[ignore]
    async fn live_tailscaled_probe() {
        let socket = Path::new(DEFAULT_TAILSCALED_SOCKET);
        let probe = probe_tailscaled(socket, Duration::from_secs(2)).await.unwrap();
        eprintln!("backend_state={} serve={:?}", probe.backend_state, probe.serve);
        let me = LocalApiWhoIsClient::new(socket);
        let status = local_api_get(socket, "/localapi/v0/status?peers=false").await.unwrap();
        let (_, body) = parse_http_response(&status).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let ip: IpAddr = v["TailscaleIPs"][0].as_str().unwrap().parse().unwrap();
        let peer = me.whois(ip).await.unwrap().expect("whois of this node");
        eprintln!("whois {ip}: login={:?} node={} tags={:?}", peer.login, peer.node_name, peer.tags);
    }

    /// A stand-in for tailscaled's LocalAPI WhoIs endpoint.
    pub(crate) async fn mock_tailscaled(path: PathBuf, hits: Arc<AtomicUsize>) -> JoinHandle<()> {
        let listener = UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let hits = hits.clone();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        let n = stream.read(&mut buf).await.unwrap();
                        if n == 0 {
                            return;
                        }
                        request.extend_from_slice(&buf[..n]);
                    }
                    let request = String::from_utf8(request).unwrap();
                    assert!(request.contains("Host: local-tailscaled.sock\r\n"), "{request}");
                    let addr = request.split("addr=").nth(1).unwrap().split(' ').next().unwrap().to_owned();
                    hits.fetch_add(1, Ordering::Relaxed);
                    let user = |login: &str, name: &str, node: &str, tags: &str| {
                        format!(
                            r#"{{"Node":{{"ID":1,"Name":"{node}.tailnet.ts.net.","Tags":{tags},"Addresses":["{addr}/32"]}},"UserProfile":{{"ID":7,"LoginName":"{login}","DisplayName":"{name}"}},"CapMap":{{}}}}"#
                        )
                    };
                    let (status, body, chunked) = match addr.as_str() {
                        "100.64.0.1" => ("200 OK", user("alice@example.com", "Ferris Büller", "alice-laptop", "null"), false),
                        "100.64.0.2" => ("200 OK", user("mallory@example.com", "Mallory", "mallory-pc", "null"), true),
                        "100.64.0.3" => (
                            "200 OK",
                            user("tagged-devices", "tagged-devices", "phone", r#"["tag:personal"]"#),
                            false,
                        ),
                        _ => ("404 Not Found", "no match for IP:port\n".to_owned(), false),
                    };
                    let response = if chunked {
                        let (a, b) = body.split_at(body.len() / 2);
                        format!(
                            "HTTP/1.1 {status}\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{a}\r\n{:x}\r\n{b}\r\n0\r\n\r\n",
                            a.len(),
                            b.len()
                        )
                    } else {
                        format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}", body.len())
                    };
                    stream.write_all(response.as_bytes()).await.unwrap();
                });
            }
        })
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn forged_identity_headers_are_replaced_and_unauthorized_peers_never_reach_the_app() {
        let dir = test_dir();
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let mock = mock_tailscaled(dir.join("tailscaled.sock"), hits.clone()).await;
        let whois = Arc::new(LocalApiWhoIsClient::new(dir.join("tailscaled.sock")));

        let mut vaultwarden = AppListenerConfig::new("vaultwarden");
        vaultwarden.policy = TailscaleAuthPolicy {
            identity: IdentitySource::LocalApiWhoIs(whois.clone()),
            acl: TailscaleAclCheck {
                allowed_logins: vec!["Alice@Example.com".into()],
                allowed_tags: vec!["tag:personal".into()],
                require_tailscale_identity: true,
            },
        };
        let mut share = AppListenerConfig::new("share");
        share.mode = SocketMode::OwnerAndGroup;
        share.policy = TailscaleAuthPolicy {
            identity: IdentitySource::ServeHeaders,
            acl: TailscaleAclCheck {
                allowed_logins: vec!["bob@example.com".into()],
                ..Default::default()
            },
        };
        let listeners = IsolatedUnixListeners::bind(
            &dir,
            vec![vaultwarden, share],
            ListenerOptions { trusted_peer_uids: Some(vec![own_uid()]), ..Default::default() },
        )
        .unwrap();
        assert_eq!(fs::metadata(dir.join("share.sock")).unwrap().mode() & 0o777, 0o660);
        let calls = Arc::new(AtomicUsize::new(0));
        let handle = listeners.serve(echo_handler(calls.clone())).unwrap();
        let vw = dir.join("vaultwarden.sock");
        let share_sock = dir.join("share.sock");

        // Forged login and arbitrary X-Tailscale-* headers are replaced by the
        // WhoIs identity of the forwarded address (the last XFF entry).
        let forged = [
            ("X-Forwarded-For", "100.64.0.2, 100.64.0.1"),
            ("Tailscale-User-Login", "mallory@example.com"),
            ("X-Tailscale-Admin", "1"),
        ];
        let (status, body) = request(&vw, "vaultwarden", &forged).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            body,
            "app=vaultwarden identity=verified:alice-laptop.tailnet.ts.net: headers=[tailscale-user-login=alice@example.com,tailscale-user-name==?utf-8?q?Ferris_B=C3=BCller?=]"
        );
        let (status, _) = request(&vw, "vaultwarden", &[("X-Forwarded-For", "100.64.0.1")]).await;
        assert_eq!(status, 200);
        assert_eq!(hits.load(Ordering::Relaxed), 1, "WhoIs result cached");
        assert_eq!(whois.queries(), 1);

        // Tagged device admitted by tag, with no user headers.
        let (status, body) = request(&vw, "vaultwarden", &[("X-Forwarded-For", "100.64.0.3")]).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body, "app=vaultwarden identity=verified:phone.tailnet.ts.net:tag:personal headers=[]");

        // Refused before the handler (VM) runs: a known but unlisted user even
        // with a forged allowed login, an address tailscaled does not know, a
        // non-tailnet address, and no address at all.
        let calls_before = calls.load(Ordering::Relaxed);
        let refused: [&[(&str, &str)]; 4] = [
            &[("X-Forwarded-For", "100.64.0.2"), ("Tailscale-User-Login", "alice@example.com")],
            &[("X-Forwarded-For", "100.100.1.1")],
            &[("X-Forwarded-For", "8.8.8.8"), ("Tailscale-User-Login", "alice@example.com")],
            &[("Tailscale-User-Login", "alice@example.com")],
        ];
        for headers in refused {
            let (status, body) = request(&vw, "vaultwarden", headers).await;
            assert_eq!(status, 403, "{headers:?}: {body}");
            assert_eq!(body, "forbidden\n");
        }
        assert_eq!(calls.load(Ordering::Relaxed), calls_before, "no handler call for refused peers");
        // Looked up once each: 100.64.0.1, 100.64.0.3, 100.64.0.2 (chunked
        // reply), and 100.100.1.1 (404); never 8.8.8.8.
        assert_eq!(hits.load(Ordering::Relaxed), 4);

        // Unreachable tailscaled fails closed.
        let offline = Arc::new(
            LocalApiWhoIsClient::new(dir.join("missing.sock")).with_timeout(Duration::from_millis(200)),
        );
        assert!(offline.whois("100.64.0.1".parse().unwrap()).await.is_err());

        // Serve-header mode: serve's identity headers are trusted, other
        // Tailscale-* headers are removed, the login is checked.
        let (status, body) = request(
            &share_sock,
            "share",
            &[("Tailscale-User-Login", "bob@example.com"), ("Tailscale-User-Name", "Bob"), ("X-Tailscale-Admin", "1")],
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            body,
            "app=share identity=serve headers=[tailscale-user-login=bob@example.com,tailscale-user-name=Bob]"
        );
        let (status, _) = request(&share_sock, "share", &[("Tailscale-User-Login", "alice@example.com")]).await;
        assert_eq!(status, 403);
        let (status, _) = request(&share_sock, "share", &[]).await;
        assert_eq!(status, 403);
        let (status, _) = request(
            &share_sock,
            "share",
            &[("Tailscale-User-Login", "bob@example.com"), ("Tailscale-User-Login", "alice@example.com")],
        )
        .await;
        assert_eq!(status, 400);

        handle.shutdown().await;
        mock.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn stale_sockets_are_replaced_and_untrusted_peers_are_dropped() {
        let dir = test_dir();
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let path = dir.join("vaultwarden.sock");

        // A socket left behind by a crashed run is replaced.
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        let listeners =
            IsolatedUnixListeners::bind(&dir, vec![AppListenerConfig::new("vaultwarden")], ListenerOptions::default())
                .unwrap();
        assert_eq!(fs::symlink_metadata(&path).unwrap().mode() & 0o777, 0o600);
        let route = listeners.routes().next().unwrap();
        assert_eq!((route.app(), route.socket_path()), ("vaultwarden", path.as_path()));

        // While it is live, a second bind is refused and leaves it intact.
        let err =
            IsolatedUnixListeners::bind(&dir, vec![AppListenerConfig::new("vaultwarden")], ListenerOptions::default())
                .err()
                .unwrap();
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
        assert!(std::os::unix::net::UnixStream::connect(&path).is_ok());
        drop(listeners);
        assert!(!path.exists(), "socket removed on drop");

        // Non-socket files, bad names, duplicates, unsafe dirs, and policies
        // that cannot be enforced are refused.
        fs::write(&path, b"not a socket").unwrap();
        let err =
            IsolatedUnixListeners::bind(&dir, vec![AppListenerConfig::new("vaultwarden")], ListenerOptions::default())
                .err()
                .unwrap();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        fs::remove_file(&path).unwrap();
        for app in ["", "../etc", "Vault", "-x", "a.b"] {
            assert!(IsolatedUnixListeners::bind(&dir, vec![AppListenerConfig::new(app)], ListenerOptions::default()).is_err());
        }
        let twice = vec![AppListenerConfig::new("a"), AppListenerConfig::new("a")];
        assert!(IsolatedUnixListeners::bind(&dir, twice, ListenerOptions::default()).is_err());
        let mut serve = AppListenerConfig::new("serve");
        serve.policy.identity = IdentitySource::ServeHeaders;
        assert!(IsolatedUnixListeners::bind(&dir, vec![serve], ListenerOptions::default()).is_err());
        let mut anonymous_acl = AppListenerConfig::new("acl");
        anonymous_acl.policy.acl.allowed_logins = vec!["alice@example.com".into()];
        assert!(IsolatedUnixListeners::bind(&dir, vec![anonymous_acl], ListenerOptions::default()).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        let err = IsolatedUnixListeners::bind(&dir, vec![AppListenerConfig::new("x")], ListenerOptions::default())
            .err()
            .unwrap();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();

        // Peers whose uid is not trusted are closed without a response.
        let untrusted = own_uid().wrapping_add(1);
        let listeners = IsolatedUnixListeners::bind(
            &dir,
            vec![AppListenerConfig::new("vaultwarden")],
            ListenerOptions { trusted_peer_uids: Some(vec![untrusted]), ..Default::default() },
        )
        .unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let handle = listeners.serve(echo_handler(calls.clone())).unwrap();
        let (status, body) = request(&path, "vaultwarden", &[]).await;
        assert_eq!((status, body.as_str()), (0, ""));
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        handle.shutdown().await;
        let _ = fs::remove_dir_all(&dir);
    }

    fn rss_kib() -> u64 {
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|l| l.starts_with("VmRSS:")).unwrap();
        line.split_whitespace().nth(1).unwrap().parse().unwrap()
    }

    /// Footprint and latency figures for docs/unikernel-tailscale-isolation.md:
    /// `--ignored --nocapture measure_isolated_listener_cost`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "measurement"]
    async fn measure_isolated_listener_cost() {
        const APPS: usize = 1000;
        const REQUESTS: usize = 2000;
        let dir = test_dir();
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let mock = mock_tailscaled(dir.join("tailscaled.sock"), hits.clone()).await;
        let whois = Arc::new(LocalApiWhoIsClient::new(dir.join("tailscaled.sock")));
        let fds = || fs::read_dir("/proc/self/fd").unwrap().count();
        let policy = TailscaleAuthPolicy {
            identity: IdentitySource::LocalApiWhoIs(whois.clone()),
            acl: TailscaleAclCheck { allowed_logins: vec!["alice@example.com".into()], ..Default::default() },
        };
        let handler = || echo_handler(Arc::new(AtomicUsize::new(0)));
        // Warm-up batch: runtime, allocator arenas, and the measured paths.
        let mut warm: Vec<_> = (0..64).map(|i| AppListenerConfig::new(format!("warm{i}"))).collect();
        warm[1].policy = policy.clone();
        let warm = IsolatedUnixListeners::bind(&dir, warm, ListenerOptions::default()).unwrap().serve(handler()).unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut handles = vec![warm];
        for _ in 0..3 {
            let (rss_before, fds_before) = (rss_kib(), fds());
            let batch = handles.len();
            let apps = (0..APPS).map(|i| AppListenerConfig::new(format!("b{batch}-{i}"))).collect();
            handles.push(IsolatedUnixListeners::bind(&dir, apps, ListenerOptions::default()).unwrap().serve(handler()).unwrap());
            tokio::time::sleep(Duration::from_millis(50)).await;
            let (rss_after, fds_after) = (rss_kib(), fds());
            println!(
                "+{APPS} apps: +{} KiB RSS ({:.2} KiB/app), +{} fds",
                rss_after - rss_before,
                (rss_after - rss_before) as f64 / APPS as f64,
                fds_after - fds_before
            );
        }
        for (label, sock, headers) in [
            ("anonymous", dir.join("warm0.sock"), &[][..]),
            ("whois (cached)", dir.join("warm1.sock"), &[("X-Forwarded-For", "100.64.0.1")][..]),
        ] {
            let mut samples = Vec::with_capacity(REQUESTS);
            for _ in 0..REQUESTS {
                let start = Instant::now();
                let (status, _) = request(&sock, "x", headers).await;
                samples.push(start.elapsed());
                assert_eq!(status, 200);
            }
            samples.sort();
            println!(
                "{label}: connect+request p50 {:?} p99 {:?}",
                samples[REQUESTS / 2],
                samples[REQUESTS * 99 / 100]
            );
        }
        assert_eq!(hits.load(Ordering::Relaxed), 1);
        for handle in handles {
            handle.shutdown().await;
        }
        mock.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn service_config_maps_each_app_to_its_socket() {
        let specs = vec![
            TailscaleServiceSpec {
                app: "vaultwarden".into(),
                https_port: 443,
                fallback_https_port: 443,
                allowed_src: vec!["tag:personal".into()],
            },
            TailscaleServiceSpec {
                app: "share".into(),
                https_port: 443,
                fallback_https_port: 8443,
                allowed_src: vec!["autogroup:member".into()],
            },
        ];
        let config = generate_tailscale_service_config(
            Path::new("/run/offscript/apps"),
            "example-tailnet.ts.net.",
            "tag:offscript-host",
            &specs,
        )
        .unwrap();
        assert_eq!(
            config.service_commands,
            [
                "tailscale serve --service=svc:vaultwarden --https=443 unix:/run/offscript/apps/vaultwarden.sock",
                "tailscale serve --service=svc:share --https=443 unix:/run/offscript/apps/share.sock",
            ]
        );
        assert_eq!(
            config.serve_fallback_commands,
            [
                "tailscale serve --bg --https=443 unix:/run/offscript/apps/vaultwarden.sock",
                "tailscale serve --bg --https=8443 unix:/run/offscript/apps/share.sock",
            ]
        );
        assert_eq!(config.service_urls, ["vaultwarden.example-tailnet.ts.net", "share.example-tailnet.ts.net"]);
        let policy: serde_json::Value = serde_json::from_str(&config.policy_json).unwrap();
        assert_eq!(
            policy,
            serde_json::json!({
                "tagOwners": { "tag:offscript-host": ["autogroup:admin"] },
                "autoApprovers": { "services": {
                    "svc:vaultwarden": ["tag:offscript-host"],
                    "svc:share": ["tag:offscript-host"],
                } },
                "grants": [
                    { "src": ["tag:personal"], "dst": ["svc:vaultwarden"], "ip": ["443"] },
                    { "src": ["autogroup:member"], "dst": ["svc:share"], "ip": ["443"] },
                ],
            })
        );
        let bad = |app: &str, port: u16, src: &[&str]| TailscaleServiceSpec {
            app: app.into(),
            https_port: 443,
            fallback_https_port: port,
            allowed_src: src.iter().map(|s| s.to_string()).collect(),
        };
        let dir = Path::new("/run/offscript/apps");
        assert!(generate_tailscale_service_config(dir, "t.ts.net", "offscript", &specs).is_err());
        assert!(generate_tailscale_service_config(dir, "t.ts.net", "tag:h", &[bad("Bad", 443, &["tag:a"])]).is_err());
        assert!(generate_tailscale_service_config(dir, "t.ts.net", "tag:h", &[bad("a", 443, &[])]).is_err());
        let shared_port = [bad("a", 443, &["tag:a"]), bad("b", 443, &["tag:a"])];
        assert!(generate_tailscale_service_config(dir, "t.ts.net", "tag:h", &shared_port).is_err());

        assert_eq!(q_encode("Bob"), "Bob");
        assert_eq!(q_encode("Ferris Büller"), "=?utf-8?q?Ferris_B=C3=BCller?=");
        assert_eq!(normalize_host("[fd7a::1]:443"), "[fd7a::1]");
        assert_eq!(normalize_host("a.ts.net.:8443"), "a.ts.net");
        assert!(is_tailnet_addr("100.127.255.255".parse().unwrap()));
        assert!(!is_tailnet_addr("100.128.0.1".parse().unwrap()));
        assert!(is_tailnet_addr("fd7a:115c:a1e0::1".parse().unwrap()));
    }
}
