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
        Ok(Self { apps: bound, trusted_peer_uids: options.trusted_peer_uids.map(Into::into) })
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
        for app in self.apps {
            app.listener.set_nonblocking(true)?;
            let listener = UnixListener::from_std(app.listener)?;
            tasks.push(tokio::spawn(accept_loop(
                listener,
                app.guard,
                app.route,
                self.trusted_peer_uids.clone(),
                handler.clone(),
            )));
        }
        Ok(ServeHandle { tasks })
    }
}

/// Stops accepting and removes the socket files when shut down or dropped.
/// Connections already accepted finish on their own.
pub struct ServeHandle {
    tasks: Vec<JoinHandle<()>>,
}

impl ServeHandle {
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
        tokio::spawn(async move {
            let service = hyper::service::service_fn(move |req| {
                let route = route.clone();
                let handler = handler.clone();
                async move { Ok::<_, Infallible>(handle_request(route, &*handler, req).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(30))
                .keep_alive(true)
                .serve_connection(TokioIo::new(stream), service)
                // Lets handlers take over WebSocket / CONNECT upgrades.
                .with_upgrades()
                .await;
        });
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

    /// The peer owning `addr`, or `None` if `tailscaled` does not know it.
    pub async fn whois(&self, addr: IpAddr) -> io::Result<Option<Arc<TailscalePeer>>> {
        let now = Instant::now();
        if let Some(entry) = self.cache.lock().unwrap().get(&addr)
            && entry.expires > now
        {
            return Ok(entry.peer.clone());
        }
        self.queries.fetch_add(1, Ordering::Relaxed);
        let peer = tokio::time::timeout(self.timeout, self.query(addr))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "tailscaled whois timed out"))??;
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

    async fn query(&self, addr: IpAddr) -> io::Result<Option<Arc<TailscalePeer>>> {
        let mut stream = UnixStream::connect(&self.socket_path).await?;
        let request = format!(
            "GET /localapi/v0/whois?addr={addr} HTTP/1.0\r\nHost: local-tailscaled.sock\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await?;
        let mut response = Vec::new();
        (&mut stream).take(MAX_WHOIS_RESPONSE as u64 + 1).read_to_end(&mut response).await?;
        if response.len() > MAX_WHOIS_RESPONSE {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "whois response too large"));
        }
        parse_whois_response(&response)
    }
}

fn bad_data(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

fn parse_whois_response(response: &[u8]) -> io::Result<Option<Arc<TailscalePeer>>> {
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| bad_data("whois response has no header terminator"))?;
    let head = std::str::from_utf8(&response[..split]).map_err(|_| bad_data("whois headers are not UTF-8"))?;
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| bad_data("whois response has no status"))?;
    match status {
        200 => {}
        404 => return Ok(None),
        _ => return Err(bad_data(&format!("whois returned HTTP {status}"))),
    }
    let chunked = lines.any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.trim().eq_ignore_ascii_case("transfer-encoding") && value.trim().eq_ignore_ascii_case("chunked")
        })
    });
    let body = &response[split + 4..];
    let parsed: WhoIsResponse = if chunked {
        serde_json::from_slice(&dechunk(body)?)
    } else {
        serde_json::from_slice(body)
    }
    .map_err(|e| bad_data(&format!("whois JSON: {e}")))?;
    Ok(Some(Arc::new(parsed.into_peer())))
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
mod tests {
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
            ListenerOptions { trusted_peer_uids: Some(vec![own_uid()]) },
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

    /// A stand-in for tailscaled's LocalAPI WhoIs endpoint.
    async fn mock_tailscaled(path: PathBuf, hits: Arc<AtomicUsize>) -> JoinHandle<()> {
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
            ListenerOptions { trusted_peer_uids: Some(vec![own_uid()]) },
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
            ListenerOptions { trusted_peer_uids: Some(vec![untrusted]) },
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
