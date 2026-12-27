//! Outbound `fetch()` for `Host::start_fetch` over `reqwest`.
//!
//! Requests run on one shared background Tokio runtime. Each finished request
//! leaves one buffered completion on this executor's queue; the host delivers
//! completions between guest turns with [`HttpFetch::drain_into`] or
//! [`HttpFetch::wait_and_drain`], then runs the guest's microtask checkpoint
//! (`offscript.promise_drain` / `func/fs_promise_drain`), as for any
//! host-delivered fetch.
use crate::embedding::{FetchHead, FetchId, FetchKind, FetchReply, FetchRequest, Host, RealmId};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Decides whether a connection may go to an address.
pub type IpFilter = Arc<dyn Fn(IpAddr) -> bool + Send + Sync>;

/// Default cap on a buffered response body.
pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 64 << 20;
/// Default cap on requests in flight (and so on queued completions).
pub const DEFAULT_MAX_IN_FLIGHT: usize = 256;

type Outcome = Result<(FetchHead, Vec<u8>), String>;

struct Shared {
    /// Requests started and not yet completed or cancelled. A task sends its
    /// completion while holding this lock, so `pending` empty and an empty
    /// queue together mean nothing will arrive.
    pending: Mutex<HashMap<FetchId, tokio::task::AbortHandle>>,
    sender: Sender<(FetchId, Outcome)>,
    // Only a CLI HTTP listener multiplexes this queue with incoming sockets.
    ready: OnceLock<Box<tokio::sync::Notify>>,
}

/// A reusable outbound HTTP(S) executor for [`FetchRequest`]s.
pub struct HttpFetch {
    shared: Arc<Shared>,
    receiver: Mutex<Receiver<(FetchId, Outcome)>>,
    follow: OnceLock<Result<reqwest::Client, String>>,
    manual: OnceLock<Result<reqwest::Client, String>>,
    max_response_bytes: usize,
    max_in_flight: usize,
    timeout: Duration,
    ip_filter: Option<IpFilter>,
}

impl Default for HttpFetch {
    fn default() -> Self {
        Self::new()
    }
}

/// One background runtime for every executor in the process; its worker
/// threads idle when no request is in flight.
fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| crate::affinity::unpinned(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("offscript-fetch")
            .enable_all()
            .build()
            .expect("fetch runtime")
    }))
}

/// Resolves names with the system resolver, then drops filtered addresses.
struct FilteredResolver(IpFilter);

impl reqwest::dns::Resolve for FilteredResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let filter = self.0.clone();
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            let allowed: Vec<SocketAddr> = found.into_iter().filter(|a| filter(a.ip())).collect();
            if allowed.is_empty() {
                return Err(format!("{host}: no permitted address").into());
            }
            Ok(Box::new(allowed.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// An IP literal URL host bypasses the resolver; check it directly.
fn literal_allowed(url: &reqwest::Url, filter: &Option<IpFilter>) -> bool {
    let Some(filter) = filter else { return true };
    let host = url.host_str().unwrap_or("");
    let host = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    host.parse::<IpAddr>().map_or(true, |ip| filter(ip))
}

/// A Fetch byte string (code points 0..=255) as bytes.
fn byte_string(value: &str) -> Vec<u8> {
    if value.chars().all(|c| (c as u32) < 256) {
        value.chars().map(|c| c as u8).collect()
    } else {
        value.as_bytes().to_vec()
    }
}

fn transport_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "connection" | "keep-alive" | "transfer-encoding" | "content-length" | "te" | "trailer" | "upgrade" | "host"
    )
}

impl HttpFetch {
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        Self {
            shared: Arc::new(Shared { pending: Mutex::new(HashMap::new()), sender, ready: OnceLock::new() }),
            receiver: Mutex::new(receiver),
            follow: OnceLock::new(),
            manual: OnceLock::new(),
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            max_in_flight: DEFAULT_MAX_IN_FLIGHT,
            timeout: Duration::from_secs(300),
            ip_filter: None,
        }
    }

    /// Largest buffered response body; a larger one is a network error.
    pub fn with_max_response_bytes(mut self, limit: usize) -> Self {
        self.max_response_bytes = limit;
        self
    }

    /// Most requests in flight; `start` refuses more.
    pub fn with_max_in_flight(mut self, limit: usize) -> Self {
        self.max_in_flight = limit.max(1);
        self
    }

    /// Whole-request timeout (default five minutes).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Connect only to addresses `allow` accepts: URL host literals, every
    /// resolved address and every redirect target are checked.
    pub fn with_ip_filter(mut self, allow: IpFilter) -> Self {
        self.ip_filter = Some(allow);
        self
    }

    fn client(&self, follow: bool) -> Result<&reqwest::Client, String> {
        let cell = if follow { &self.follow } else { &self.manual };
        cell.get_or_init(|| {
            let filter = self.ip_filter.clone();
            let policy = if follow {
                reqwest::redirect::Policy::custom(move |attempt| {
                    if attempt.previous().len() >= 20 {
                        attempt.error("too many redirects")
                    } else if !literal_allowed(attempt.url(), &filter) {
                        attempt.error("redirect target address is not permitted")
                    } else {
                        attempt.follow()
                    }
                })
            } else {
                reqwest::redirect::Policy::none()
            };
            let mut builder = crate::http::outbound::builder()?
                .redirect(policy)
                .timeout(self.timeout)
                .connect_timeout(self.timeout.min(Duration::from_secs(30)));
            if let Some(filter) = &self.ip_filter {
                builder = builder.no_proxy().dns_resolver(Arc::new(FilteredResolver(filter.clone())));
            }
            builder.build().map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
    }

    /// Requests started and not yet delivered or cancelled.
    pub fn in_flight(&self) -> usize {
        self.shared.pending.lock().unwrap().len()
    }

    /// `Host::start_fetch`: start `request`; false refuses it (a scheme
    /// other than http(s), a filtered address, too many in flight).
    pub fn start(&self, _realm: RealmId, id: FetchId, request: FetchRequest) -> bool {
        let Ok(url) = reqwest::Url::parse(&request.url) else { return false };
        if !matches!(url.scheme(), "http" | "https") || !literal_allowed(&url, &self.ip_filter) {
            return false;
        }
        let Ok(method) = reqwest::Method::from_bytes(request.method.as_bytes()) else { return false };
        let redirect = request.redirect.clone();
        let Ok(client) = self.client(redirect == "follow" || redirect.is_empty()) else { return false };
        let mut builder = client.request(method, url.clone());
        for pair in request.headers.chunks_exact(2) {
            if transport_header(&pair[0]) {
                continue;
            }
            let Ok(value) = reqwest::header::HeaderValue::from_bytes(&byte_string(&pair[1])) else { return false };
            builder = builder.header(pair[0].as_str(), value);
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let limit = self.max_response_bytes;
        let shared = self.shared.clone();
        let mut pending = self.shared.pending.lock().unwrap();
        if pending.len() >= self.max_in_flight || pending.contains_key(&id) {
            return false;
        }
        let task = runtime().spawn(async move {
            let outcome = perform(builder, &url, &redirect, limit).await;
            let mut pending = shared.pending.lock().unwrap();
            // Cancelled meanwhile: nobody waits for this answer.
            if pending.remove(&id).is_some() {
                let _ = shared.sender.send((id, outcome));
                if let Some(ready) = shared.ready.get() {
                    ready.notify_one();
                }
            }
        });
        pending.insert(id, task.abort_handle());
        true
    }

    /// `Host::fetch_event` for `Aborted`/`Cancelled`/`Retired`: stop the
    /// request and drop its answer.
    pub fn cancel(&self, id: FetchId) {
        if let Some(handle) = self.shared.pending.lock().unwrap().remove(&id) {
            handle.abort();
        }
    }

    fn deliver<T: Host>(
        store: &mut impl wasmtime::AsContextMut<Data = T>,
        id: FetchId,
        outcome: Outcome,
    ) -> anyhow::Result<()> {
        let reply = match &outcome {
            Ok((head, body)) => FetchReply::Complete(
                FetchHead {
                    kind: head.kind,
                    status: head.status,
                    status_text: head.status_text.clone(),
                    url: head.url.clone(),
                    redirected: head.redirected,
                    headers: head.headers.clone(),
                },
                Some(body.as_slice()),
            ),
            Err(_) => FetchReply::NetworkError,
        };
        // A ticket the guest already aborted or retired answers false.
        crate::embedding::deliver_fetch(store, id, reply).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        Ok(())
    }

    /// Register before checking in_flight and draining the queue. notify_one
    /// retains a permit if a completion races the next call to notified().
    pub(crate) fn completion_signal(&self) -> &tokio::sync::Notify {
        self.shared.ready.get_or_init(Box::default)
    }

    /// Deliver every completion already queued; returns how many.
    pub fn drain_into<T: Host>(&self, store: &mut impl wasmtime::AsContextMut<Data = T>) -> anyhow::Result<usize> {
        let mut delivered = 0;
        loop {
            let next = self.receiver.lock().unwrap().try_recv();
            let Ok((id, outcome)) = next else { return Ok(delivered) };
            Self::deliver(store, id, outcome)?;
            delivered += 1;
        }
    }

    /// Block until at least one completion arrives (when any request is in
    /// flight), then deliver every queued one. Returns 0 at once when nothing
    /// is in flight or queued, or after `timeout` without a completion.
    pub fn wait_and_drain<T: Host>(
        &self,
        store: &mut impl wasmtime::AsContextMut<Data = T>,
        timeout: Option<Duration>,
    ) -> anyhow::Result<usize> {
        let first = {
            let receiver = self.receiver.lock().unwrap();
            match receiver.try_recv() {
                Ok(item) => Some(item),
                Err(_) if self.in_flight() == 0 => {
                    // A completion may have been queued after try_recv.
                    receiver.try_recv().ok()
                }
                Err(_) => match timeout {
                    Some(timeout) => receiver.recv_timeout(timeout).ok(),
                    None => receiver.recv().ok(),
                },
            }
        };
        let Some((id, outcome)) = first else { return Ok(0) };
        Self::deliver(store, id, outcome)?;
        Ok(1 + self.drain_into(store)?)
    }
}

#[cfg(test)]
impl HttpFetch {
    /// The next completion without a Store: its ticket and error, if any.
    pub(super) fn next_completion(&self, timeout: Duration) -> Option<(FetchId, Result<u16, String>)> {
        let (id, outcome) = self.receiver.lock().unwrap().recv_timeout(timeout).ok()?;
        Some((id, outcome.map(|(head, _)| head.status)))
    }
}

impl Drop for HttpFetch {
    fn drop(&mut self) {
        for (_, handle) in self.shared.pending.lock().unwrap().drain() {
            handle.abort();
        }
    }
}

async fn perform(builder: reqwest::RequestBuilder, url: &reqwest::Url, redirect: &str, limit: usize) -> Outcome {
    let mut response = builder.send().await.map_err(|e| e.to_string())?;
    let status = response.status();
    if redirect == "error" && status.is_redirection() && response.headers().contains_key(reqwest::header::LOCATION) {
        return Err("redirect refused by request mode".into());
    }
    if response.content_length().is_some_and(|length| length > limit as u64) {
        return Err("response body exceeds the limit".into());
    }
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| (name.as_str().to_owned(), value.as_bytes().iter().map(|&b| char::from(b)).collect()))
        .collect();
    let final_url = response.url().clone();
    let redirected = final_url != *url;
    let mut body = Vec::with_capacity(response.content_length().map_or(0, |n| n as usize).min(limit));
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if body.len() + chunk.len() > limit {
            return Err("response body exceeds the limit".into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok((
        FetchHead {
            kind: FetchKind::Basic,
            status: status.as_u16(),
            status_text: status.canonical_reason().unwrap_or("").to_owned(),
            url: redirected.then(|| final_url.to_string()),
            redirected,
            headers,
        },
        body,
    ))
}
