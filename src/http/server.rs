//! Each worker thread owns one guest and a single-threaded Tokio runtime that
//! serves the HTTP/1 connections assigned to it. A request whose body is
//! already complete is dispatched in place; when the guest answers it with one
//! complete response, that response goes straight back to the connection with
//! no cross-thread hop or shared table. Everything else (streaming bodies,
//! timers, fetches, later responses) registers in the worker's tables and
//! continues through the command/event state machine on the same thread.
use super::{
    protocol::{CHUNK_SIZE, Packet, RequestHead, latin1_text, transport_header},
    session::{CompleteResponse, Dispatched, Session, SessionMetrics},
    trim,
};
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::{
    Request, Response,
    body::{Body, Frame, Incoming},
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    convert::Infallible,
    net::SocketAddr,
    pin::Pin,
    rc::Rc,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    task::{Context as TaskContext, Poll},
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    sync::{Notify, Semaphore, mpsc, oneshot},
    task::JoinHandle,
};
use tokio_util::either::Either;

#[cfg(not(offscript_compact))]
mod node;
// The standalone runner loads this file by path, which moves its child modules.
#[path = "server/rare.rs"]
mod rare;

type Key = (usize, u32);
type ResponseSender = oneshot::Sender<(u16, Vec<(String, String)>, Option<Bytes>)>;
#[derive(Clone, Copy, Debug)]
pub enum EngineKind {
    Wasm,
    #[cfg(not(offscript_compact))]
    Native,
}
#[derive(Clone)]
pub struct ServerConfig {
    pub listen: SocketAddr,
    /// TLS termination shared by all workers on this listener.
    pub tls: Option<super::ServerTls>,
    pub workers: usize,
    pub engine: EngineKind,
    #[cfg(not(offscript_compact))]
    pub source: String,
    pub max_requests: usize,
    pub timeout: Duration,
    pub metrics_endpoint: bool,
    /// Enable the idle-only POST diagnostic GC endpoint. Disabled by default.
    pub memory_diagnostics: bool,
    /// Opt-in GET memory snapshot; no guest execution or forced collection.
    pub memory_details: bool,
    pub count_allocations: bool,
    /// A module compiled with `prepared::engine`, optionally in another process.
    /// Supplying it avoids compilation in the serving process. Only Wasm uses it.
    pub prepared_module: Option<wasmtime::Module>,
    /// Initial GC heap bytes per Wasm worker; None uses the runtime default.
    /// Prepared modules carry their own engine setting, so these cannot combine.
    pub gc_heap_initial_bytes: Option<u64>,
    /// Override the automatic growth target (50% below 8 MiB per Store, 65%
    /// above). Generational Node workers with at least 8 MiB in old space
    /// and 32 MiB capacity after startup switch to 32% and a larger nursery
    /// for request handling, or to 40% if the heap is too small for that.
    /// Includes copying reserve. This is a heuristic, not a memory limit.
    pub gc_target_percent: Option<u8>,
    /// Experimental: mark in slices before full collections, for shorter
    /// pauses, in this server's worker Stores only. Off by default. The
    /// `offscript serve` CLI sets it from `OFFSCRIPT_SERVE_GC=1`; nothing
    /// here reads the environment, so embedders and standalone executables
    /// are unaffected. Needs the experimental Wasmtime GC build.
    #[cfg(offscript_latency_gc)]
    pub latency_gc: bool,
    /// Collect and discard unused GC pages once after this idle period. None disables it.
    pub gc_idle_after: Option<Duration>,
    /// Opt-in, process-wide glibc page reclamation once per idle period. Runs
    /// after idle GC, outside the async executor. None leaves allocator policy alone.
    pub native_heap_idle_after: Option<Duration>,
}
impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            listen: ([127, 0, 0, 1], 0).into(),
            tls: None,
            workers: 1,
            engine: EngineKind::Wasm,
            #[cfg(not(offscript_compact))]
            source: "serve(function () { return new Response('Hello, world!'); });".into(),
            max_requests: 256,
            timeout: Duration::from_secs(30),
            metrics_endpoint: false,
            memory_diagnostics: false,
            memory_details: false,
            count_allocations: false,
            prepared_module: None,
            gc_heap_initial_bytes: None,
            gc_target_percent: None,
            #[cfg(offscript_latency_gc)]
            latency_gc: false,
            gc_idle_after: Some(Duration::from_secs(1)),
            native_heap_idle_after: None,
        }
    }
}
/// One worker's counters. Only that worker's thread writes the transport
/// counters; the guest's cumulative metrics are published by plain stores.
#[derive(Default)]
struct Counters {
    requests: AtomicU64,
    completed: AtomicU64,
    errors: AtomicU64,
    commands: AtomicU64,
    fetches: AtomicU64,
    body_pulls: AtomicU64,
    // SessionMetrics since startup, in `session_values` order.
    session: [AtomicU64; 11],
}
fn session_values(m: &SessionMetrics) -> [u64; 11] {
    [
        m.dispatches,
        m.guest_nanoseconds,
        m.host_calls,
        m.application_host_calls,
        m.boundary_bytes,
        m.guest_copy_bytes,
        m.gc_allocations,
        m.number_allocations,
        m.bulk_input_packets,
        m.bulk_output_bodies,
        m.bulk_copy_bytes,
    ]
}
const SESSION_NAMES: [&str; 11] = [
    "dispatches",
    "guest_nanoseconds",
    "host_calls",
    "application_host_calls",
    "boundary_bytes",
    "guest_copy_bytes",
    "gc_allocations",
    "number_allocations",
    "bulk_input_packets",
    "bulk_output_bodies",
    "bulk_copy_bytes",
];
enum WorkerMessage {
    Event(Packet),
    Connection(std::net::TcpStream, Option<tokio::sync::OwnedSemaphorePermit>),
    IdleMaintenance(Option<(Duration, oneshot::Sender<bool>)>),
    CollectMemory(oneshot::Sender<Result<Value>>),
    TrimMemory(
        trim::TrimLevel,
        oneshot::Sender<Result<trim::TrimReport>>,
        Arc<tokio::sync::OwnedSemaphorePermit>,
    ),
    MemoryDetails(
        oneshot::Sender<Result<Value>>,
        Arc<tokio::sync::OwnedSemaphorePermit>,
    ),
    Stop,
}
#[derive(Default)]
struct WorkerMemory {
    gc_heap: AtomicU64,
    linear: AtomicU64,
    idle_reclaims: AtomicU64,
    idle_discard_bytes: AtomicU64,
    idle_gc_ns: AtomicU64,
    idle_check_pending: AtomicBool,
}
impl WorkerMemory {
    fn update(&self, guest: &Worker) {
        // A shard belongs to one worker. The native reference worker has
        // no guest mappings and keeps the initial zero counters.
        if let Some(session) = guest.session() {
            let (gc_heap, linear) = session.memory_capacities();
            self.gc_heap.store(gc_heap, Ordering::Relaxed);
            self.linear.store(linear, Ordering::Relaxed);
            self.idle_reclaims
                .store(session.idle_reclaims, Ordering::Relaxed);
            self.idle_discard_bytes
                .store(session.idle_discard_bytes, Ordering::Relaxed);
            self.idle_gc_ns.store(session.idle_gc_ns, Ordering::Relaxed);
        }
    }
}
// One ordered queue and waiting task per worker. Callbacks remain in the guest.
#[derive(Default)]
struct TimerQueue {
    deadlines: BTreeMap<(tokio::time::Instant, u64), (u32, u32)>,
    ids: HashMap<u32, (tokio::time::Instant, u64)>,
    sequence: u64,
}
impl TimerQueue {
    fn remove(&mut self, id: u32) {
        if let Some(key) = self.ids.remove(&id) {
            self.deadlines.remove(&key);
        }
    }
    fn insert(&mut self, deadline: tokio::time::Instant, id: u32, owner: u32) {
        self.remove(id);
        self.sequence = self.sequence.wrapping_add(1);
        let key = (deadline, self.sequence);
        self.ids.insert(id, key);
        self.deadlines.insert(key, (id, owner));
    }
}
/// Requests, streams and fetches that outlive one dispatch, keyed by the
/// worker-local request or fetch id. Only the owning worker's thread changes
/// them; other threads read them for metrics and maintenance.
#[derive(Default)]
struct Tables {
    active: HashSet<u32>,
    pending: HashMap<u32, ResponseSender>,
    responses: HashMap<u32, mpsc::Sender<std::result::Result<Bytes, String>>>,
    inputs: HashMap<u32, mpsc::Sender<bool>>,
    owners: HashMap<u32, u32>,
    aborts: HashMap<u32, tokio::task::AbortHandle>,
}
impl Tables {
    fn is_empty(&self) -> bool {
        self.active.is_empty()
            && self.pending.is_empty()
            && self.responses.is_empty()
            && self.inputs.is_empty()
            && self.owners.is_empty()
            && self.aborts.is_empty()
    }
    /// Close a guest input stream (request body or fetch response) and its
    /// I/O task. Returns the task to abort once the lock is released.
    fn cancel_input(&mut self, id: u32) -> Option<tokio::task::AbortHandle> {
        self.inputs.remove(&id);
        if id & 1 == 1 {
            self.responses.remove(&id);
        }
        self.owners.remove(&id);
        self.aborts.remove(&id)
    }
}
/// Per-worker state, padded so workers never share a cache line.
#[repr(align(128))]
struct Shard {
    sender: mpsc::UnboundedSender<WorkerMessage>,
    tables: Mutex<Tables>,
    // Fetch mirrors tables.active.len() under the lock. Node counts requests
    // until Hyper takes or drops each buffered response.
    active: AtomicUsize,
    stats: Counters,
    memory: WorkerMemory,
    timers: Mutex<TimerQueue>,
    timer_wake: Notify,
    // Built on first fetch, so each worker's pooled upstream connections live
    // on (and are driven by) that worker's own runtime.
    client: OnceLock<std::result::Result<reqwest::Client, String>>,
}
async fn run_timers(hub: Arc<Hub>, worker: usize) {
    let shard = &hub.shards[worker];
    loop {
        let notified = shard.timer_wake.notified();
        let deadline = shard
            .timers
            .lock()
            .unwrap()
            .deadlines
            .first_key_value()
            .map(|(key, _)| key.0);
        if let Some(deadline) = deadline {
            tokio::select! {
                _ = notified => continue,
                _ = tokio::time::sleep_until(deadline) => {}
            }
            let due = {
                let mut timers = shard.timers.lock().unwrap();
                let now = tokio::time::Instant::now();
                let mut due = Vec::new();
                while timers
                    .deadlines
                    .first_key_value()
                    .is_some_and(|(key, _)| key.0 <= now)
                {
                    let (_, (id, owner)) = timers.deadlines.pop_first().unwrap();
                    timers.ids.remove(&id);
                    due.push((id, owner));
                }
                due
            };
            for (id, owner) in due {
                hub.timers_fired.fetch_add(1, Ordering::Relaxed);
                hub.event((worker, id), Packet::new(8, id, owner, json!({}), vec![]));
            }
        } else {
            notified.await;
        }
    }
}
async fn run_native_heap_maintenance(hub: Arc<Hub>, delay: Duration) {
    let mut interval = tokio::time::interval(delay.min(Duration::from_millis(250)));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut activity = hub.activity();
    let mut last_activity = Instant::now();
    let mut trimmed = false;
    loop {
        interval.tick().await;
        if hub.stopping.load(Ordering::Relaxed) {
            break;
        }
        let observed = hub.activity();
        if observed != activity || !hub.native_heap_idle() {
            activity = observed;
            last_activity = Instant::now();
            trimmed = false;
            continue;
        }
        if trimmed || last_activity.elapsed() < delay {
            continue;
        }
        // At most one barrier outstanding per worker. Await all replies, even
        // when one says busy; there is no timeout/retry queue that can accumulate.
        let mut replies = Vec::with_capacity(hub.shards.len());
        for shard in &hub.shards {
            let (send, receive) = oneshot::channel();
            if shard
                .sender
                .send(WorkerMessage::IdleMaintenance(Some((delay, send))))
                .is_err()
            {
                return;
            }
            replies.push(receive);
        }
        let mut ready = true;
        for reply in replies {
            ready &= reply.await.unwrap_or(false);
        }
        if !ready {
            continue;
        }
        let trim_hub = hub.clone();
        trimmed = tokio::task::spawn_blocking(move || {
            // Process-wide allocator, serialized across Server instances. New
            // traffic is never blocked/rejected for maintenance. It can race
            // this final check; malloc_trim is thread-safe, but may contend.
            static TRIM: Mutex<()> = Mutex::new(());
            let Ok(_guard) = TRIM.try_lock() else {
                return false;
            };
            if trim_hub.activity() != activity || !trim_hub.native_heap_idle() {
                return false;
            }
            #[cfg(all(target_os = "linux", target_env = "gnu", not(feature = "jemalloc")))]
            {
                let start = Instant::now();
                let released = crate::native_allocator::purge_unused_memory().purge_result;
                let ns = start.elapsed().as_nanos().min(u64::MAX as u128) as u64;
                trim_hub.native_idle_trim_ns.fetch_add(ns, Ordering::Relaxed);
                trim_hub
                    .native_idle_trim_max_ns
                    .fetch_max(ns, Ordering::Relaxed);
                trim_hub
                    .native_idle_trim_released
                    .fetch_add(u64::from(released), Ordering::Relaxed);
                trim_hub.native_idle_trims.fetch_add(1, Ordering::Relaxed);
            }
            true
        })
        .await
        .unwrap_or(false);
    }
}

#[repr(align(128))]
struct PaddedAtomicUsize(AtomicUsize);
impl std::ops::Deref for PaddedAtomicUsize {
    type Target = AtomicUsize;
    #[inline]
    fn deref(&self) -> &AtomicUsize {
        &self.0
    }
}

struct Hub {
    shards: Vec<Shard>,
    tls: Option<super::ServerTls>,
    timers_started: AtomicU64,
    timers_fired: AtomicU64,
    native_idle_trims: AtomicU64,
    native_idle_trim_released: AtomicU64,
    native_idle_trim_ns: AtomicU64,
    native_idle_trim_max_ns: AtomicU64,
    timeout: Duration,
    max_requests: usize,
    metrics: bool,
    diagnostic_permits: Option<u32>,
    memory_details: Option<Arc<Semaphore>>,
    stopping: AtomicBool,
    // Admission: requests in flight, bounded by max_requests. Padded onto its
    // own cache line so multi-worker RMWs never bounce read-only Hub fields.
    in_flight: PaddedAtomicUsize,
}
/// All admission permits at once, for the idle-only diagnostic GC.
struct AdmissionGuard<'a>(&'a Hub, usize);
impl Drop for AdmissionGuard<'_> {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(self.1, Ordering::Release);
    }
}

type Socket = Either<
    tokio::net::TcpStream,
    Box<tokio_rustls::server::TlsStream<tokio::net::TcpStream>>,
>;

impl Hub {
    async fn socket(
        &self,
        stream: std::net::TcpStream,
        slot: Option<tokio::sync::OwnedSemaphorePermit>,
    ) -> Option<super::read_window::ReadWindow<Socket>> {
        let stream = tokio::net::TcpStream::from_std(stream).ok()?;
        let socket = match &self.tls {
            // Keep the TLS session and large handshake state out of the
            // ordinary HTTP connection future.
            Some(tls) => {
                let stream = Box::pin(tls.accept(stream)).await.ok()?;
                Either::Right(Box::new(stream))
            }
            None => Either::Left(stream),
        };
        Some(super::read_window::ReadWindow::new(socket, slot))
    }

    fn try_admit(&self, permits: usize) -> bool {
        let mut current = self.in_flight.load(Ordering::Relaxed);
        loop {
            if current + permits > self.max_requests {
                return false;
            }
            match self.in_flight.compare_exchange_weak(
                current,
                current + permits,
                Ordering::Acquire,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(observed) => current = observed,
            }
        }
    }
    fn tables(&self, worker: usize) -> std::sync::MutexGuard<'_, Tables> {
        self.shards[worker].tables.lock().unwrap()
    }
    fn stats(&self, worker: usize) -> &Counters {
        &self.shards[worker].stats
    }
    fn activity(&self) -> (u64, u64) {
        self.shards.iter().fold((0, 0), |(requests, dispatches), shard| {
            (
                requests + shard.stats.requests.load(Ordering::Relaxed),
                dispatches + shard.stats.session[0].load(Ordering::Relaxed),
            )
        })
    }
    fn no_active_requests(&self) -> bool {
        self.shards
            .iter()
            .all(|shard| shard.tables.lock().unwrap().active.is_empty())
    }
    // Maintenance only: no extra clocks, allocation or atomics on request paths.
    fn native_heap_idle(&self) -> bool {
        !self.stopping.load(Ordering::Relaxed)
            && self.in_flight.load(Ordering::Acquire) == 0
            && self.shards.iter().all(|shard| {
                shard.tables.lock().unwrap().is_empty()
                    && shard.timers.lock().unwrap().ids.is_empty()
            })
    }
    fn sum_tables(&self, f: impl Fn(&Tables) -> usize) -> usize {
        self.shards
            .iter()
            .map(|shard| f(&shard.tables.lock().unwrap()))
            .sum()
    }
    fn snapshot(&self) -> Value {
        let sum = |f: &dyn Fn(&Counters) -> &AtomicU64| -> u64 {
            self.shards
                .iter()
                .map(|shard| f(&shard.stats).load(Ordering::Relaxed))
                .sum()
        };
        let mut result = json!({
            "requests": sum(&|c| &c.requests),
            "completed": sum(&|c| &c.completed),
            "errors": sum(&|c| &c.errors),
            "commands": sum(&|c| &c.commands),
            "fetches": sum(&|c| &c.fetches),
            "body_pulls": sum(&|c| &c.body_pulls),
        });
        for (index, name) in SESSION_NAMES.iter().enumerate() {
            result[*name] = json!(sum(&|c| &c.session[index]));
        }
        result["native_idle_trims"] = json!(self.native_idle_trims.load(Ordering::Relaxed));
        // Number of calls that released pages, not a byte count.
        result["native_idle_trim_released"] =
            json!(self.native_idle_trim_released.load(Ordering::Relaxed));
        result["native_idle_trim_nanoseconds"] =
            json!(self.native_idle_trim_ns.load(Ordering::Relaxed));
        result["native_idle_trim_max_nanoseconds"] =
            json!(self.native_idle_trim_max_ns.load(Ordering::Relaxed));
        let memory: Vec<_> = self
            .shards
            .iter()
            .map(|shard| {
                (
                    shard.memory.gc_heap.load(Ordering::Relaxed),
                    shard.memory.linear.load(Ordering::Relaxed),
                )
            })
            .collect();
        let memory_sum = |f: &dyn Fn(&WorkerMemory) -> &AtomicU64| -> u64 {
            self.shards
                .iter()
                .map(|shard| f(&shard.memory).load(Ordering::Relaxed))
                .sum()
        };
        result["gc_heap_capacity_bytes"] = json!(memory.iter().map(|m| m.0).sum::<u64>());
        result["idle_gc_reclaims"] = json!(memory_sum(&|m| &m.idle_reclaims));
        result["idle_gc_discard_bytes"] = json!(memory_sum(&|m| &m.idle_discard_bytes));
        result["idle_gc_nanoseconds"] = json!(memory_sum(&|m| &m.idle_gc_ns));
        result["linear_memory_bytes"] = json!(memory.iter().map(|m| m.1).sum::<u64>());
        #[cfg(not(offscript_compact))]
        {
            result["tier2"] = crate::tier2::metrics();
        }
        result["worker_memory"] = json!(
            memory
                .iter()
                .map(|m| { json!({"gc_heap_capacity_bytes":m.0, "linear_memory_bytes":m.1}) })
                .collect::<Vec<_>>()
        );
        result["active_inputs"] = json!(self.sum_tables(|t| t.inputs.len()));
        result["active_requests"] = json!(self.shards.iter()
            .map(|shard| shard.active.load(Ordering::Relaxed)).sum::<usize>());
        result["active_fetches"] = json!(self.sum_tables(|t| t.owners.len()));
        result["active_io_tasks"] = json!(self.sum_tables(|t| t.aborts.len()));
        result["active_timers"] = json!(
            self.shards
                .iter()
                .map(|shard| shard.timers.lock().unwrap().ids.len())
                .sum::<usize>()
        );
        result["timers_started"] = json!(self.timers_started.load(Ordering::Relaxed));
        result["timers_fired"] = json!(self.timers_fired.load(Ordering::Relaxed));
        result["pending_responses"] = json!(self.sum_tables(|t| t.pending.len()));
        result["streaming_responses"] = json!(self.sum_tables(|t| t.responses.len()));
        #[cfg(feature = "http-memory-diagnostics")]
        if self.diagnostic_permits.is_some() || self.memory_details.is_some() {
            result["rust_allocator"] = super::memory_diagnostics::snapshot();
        }
        result
    }
    async fn trim_memory(
        &self,
        level: trim::TrimLevel,
        permit: Arc<tokio::sync::OwnedSemaphorePermit>,
    ) -> Result<Value> {
        let mut replies = Vec::with_capacity(self.shards.len());
        for shard in &self.shards {
            let (send, receive) = oneshot::channel();
            shard
                .sender
                .send(WorkerMessage::TrimMemory(level, send, permit.clone()))
                .map_err(|_| anyhow::anyhow!("trim worker stopped"))?;
            replies.push(receive);
        }
        let mut workers = Vec::with_capacity(replies.len());
        for reply in replies {
            workers.push(reply.await??);
        }
        let allocator = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            crate::native_allocator::purge_unused_memory()
        })
        .await?;
        Ok(json!({"workers":workers, "allocator":allocator}))
    }

    async fn memory_report(
        &self,
        read_only: Option<Arc<tokio::sync::OwnedSemaphorePermit>>,
    ) -> Result<Value> {
        let mut replies = Vec::with_capacity(self.shards.len());
        for shard in &self.shards {
            let (send, receive) = oneshot::channel();
            shard
                .sender
                .send(match &read_only {
                    Some(permit) => WorkerMessage::MemoryDetails(send, permit.clone()),
                    None => WorkerMessage::CollectMemory(send),
                })
                .map_err(|_| anyhow::anyhow!("diagnostic worker stopped"))?;
            replies.push(receive);
        }
        let mut workers = Vec::with_capacity(replies.len());
        for reply in replies {
            workers.push(reply.await??);
        }
        #[cfg(feature = "http-memory-diagnostics")]
        let rust_allocator = super::memory_diagnostics::snapshot();
        #[cfg(not(feature = "http-memory-diagnostics"))]
        let rust_allocator = Value::Null;
        let mut tables = serde_json::Map::new();
        macro_rules! table {
            ($name:ident) => {{
                let length = self.sum_tables(|t| t.$name.len());
                let capacity = self.sum_tables(|t| t.$name.capacity());
                tables.insert(
                    stringify!($name).into(),
                    json!({"length":length,"capacity":capacity}),
                );
            }};
        }
        table!(active);
        table!(pending);
        table!(responses);
        table!(inputs);
        table!(owners);
        table!(aborts);
        Ok(
            json!({"pid":std::process::id(), "forced_gc":read_only.is_none(),
            "workers":workers,"rust_allocator":rust_allocator,
            "host_tables":tables,"metrics":self.snapshot()}),
        )
    }
    fn event(&self, key: Key, packet: Packet) {
        let _ = self.shards[key.0]
            .sender
            .send(WorkerMessage::Event(packet));
    }
    fn error(&self, key: Key, message: String) {
        self.event(
            key,
            Packet::new(5, key.1, 0, json!({"error":message}), vec![]),
        );
    }
    fn cancel_input(&self, key: Key) {
        let task = self.tables(key.0).cancel_input(key.1);
        if let Some(task) = task {
            task.abort();
        }
    }
    fn cancel_request(&self, key: Key) {
        let (worker, id) = key;
        let mut tasks = Vec::new();
        let guest_live = {
            let mut tables = self.tables(worker);
            if tables.active.remove(&id) {
                self.shards[worker]
                    .active
                    .store(tables.active.len(), Ordering::Relaxed);
            }
            let children: Vec<u32> = tables
                .owners
                .iter()
                .filter_map(|(child, owner)| (*owner == id).then_some(*child))
                .collect();
            let guest_live = tables.inputs.contains_key(&id)
                || tables.responses.contains_key(&id)
                || !children.is_empty()
                || tables.pending.contains_key(&id);
            tables.pending.remove(&id);
            tables.responses.remove(&id);
            tasks.extend(tables.cancel_input(id));
            for child in children {
                tasks.extend(tables.cancel_input(child));
            }
            guest_live
        };
        for task in tasks {
            task.abort();
        }
        if guest_live {
            self.event(key, Packet::new(7, id, 0, json!({}), vec![]));
        }
    }
    fn commands(self: &Arc<Self>, worker: usize, packets: Vec<Packet>) {
        let stats = self.stats(worker);
        for packet in packets {
            stats.commands.fetch_add(1, Ordering::Relaxed);
            let key = (worker, packet.id);
            match packet.kind {
                1 => {
                    let headers = match headers(&packet.meta) {
                        Ok(h) => h,
                        Err(e) => {
                            self.fail_response(key, format!("{e}: {}", packet.meta));
                            continue;
                        }
                    };
                    if !(200..=599).contains(&packet.aux) {
                        self.fail_response(key, "Invalid response status".into());
                        continue;
                    }
                    let complete = packet.meta["complete"].as_bool().unwrap_or(false);
                    let pending = self.tables(worker).pending.remove(&packet.id);
                    if let Some(tx) = pending {
                        let _ =
                            tx.send((packet.aux as u16, headers, complete.then_some(packet.body)));
                    }
                }
                2 => {
                    stats.fetches.fetch_add(1, Ordering::Relaxed);
                    let owner = packet.aux;
                    let owned = {
                        let mut tables = self.tables(worker);
                        let owned = tables.owners.values().filter(|k| **k == owner).count();
                        if owned < 64 {
                            tables.owners.insert(packet.id, owner);
                        }
                        owned
                    };
                    if owned >= 64 {
                        self.error(key, "Concurrent fetch limit".into());
                        continue;
                    }
                    let hub = self.clone();
                    let (start, started) = oneshot::channel();
                    let task = tokio::spawn(async move {
                        let _ = started.await;
                        hub.fetch(key, packet).await;
                    });
                    self.tables(worker)
                        .aborts
                        .insert(key.1, task.abort_handle());
                    let _ = start.send(());
                }
                3 => {
                    stats.body_pulls.fetch_add(1, Ordering::Relaxed);
                    let tx = self.tables(worker).inputs.get(&packet.id).cloned();
                    if let Some(tx) = tx {
                        if tx.try_send(true).is_err() {
                            self.error(key, "Concurrent body pull".into());
                        }
                    } else {
                        self.error(key, "Closed body".into());
                    }
                }
                4 => self.cancel_input(key),
                6 => {
                    let message = packet.meta["error"]
                        .as_str()
                        .unwrap_or("Guest failure")
                        .to_owned();
                    if self.tables(worker).owners.contains_key(&packet.id) {
                        self.error(key, message);
                        self.cancel_input(key);
                    } else {
                        self.fail_response(key, message);
                    }
                }
                7 => {
                    let tx = self.tables(worker).responses.get(&packet.id).cloned();
                    if let Some(tx) = tx
                        && tx.try_send(Ok(packet.body)).is_err()
                    {
                        self.cancel_request(key);
                    }
                }
                8 => {
                    self.tables(worker).responses.remove(&packet.id);
                }
                9 => {
                    let shard = &self.shards[worker];
                    let delay = packet.meta["delay"].as_u64();
                    let count = shard.timers.lock().unwrap().ids.len();
                    if key.1 == 0
                        || count >= 4096
                        || delay.is_none_or(|n| n > 9_007_199_254_740_991)
                    {
                        self.fail_response(
                            (worker, packet.aux),
                            "Invalid timer or pending timer limit".into(),
                        );
                        continue;
                    }
                    let deadline = tokio::time::Instant::now()
                        .checked_add(Duration::from_millis(delay.unwrap()));
                    let Some(deadline) = deadline else {
                        self.fail_response((worker, packet.aux), "Timer deadline overflow".into());
                        continue;
                    };
                    let mut timers = shard.timers.lock().unwrap();
                    if self.stopping.load(Ordering::Relaxed) {
                        continue;
                    }
                    timers.insert(deadline, key.1, packet.aux);
                    drop(timers);
                    self.timers_started.fetch_add(1, Ordering::Relaxed);
                    shard.timer_wake.notify_one();
                }
                10 => {
                    let shard = &self.shards[worker];
                    shard.timers.lock().unwrap().remove(key.1);
                    shard.timer_wake.notify_one();
                }
                _ => self.fail_response(key, format!("Unknown guest command {}", packet.kind)),
            }
        }
    }
    fn fail_response(&self, key: Key, message: String) {
        self.stats(key.0).errors.fetch_add(1, Ordering::Relaxed);
        let (pending, response) = {
            let mut tables = self.tables(key.0);
            (tables.pending.remove(&key.1), tables.responses.remove(&key.1))
        };
        if let Some(tx) = pending {
            let _ = tx.send((
                500,
                vec![("content-type".into(), "text/plain".into())],
                Some(Bytes::copy_from_slice(message.as_bytes())),
            ));
        }
        if let Some(tx) = response {
            let _ = tx.try_send(Err(message));
        }
        self.cancel_input(key);
    }
    fn client(&self, worker: usize) -> Result<reqwest::Client> {
        let timeout = self.timeout;
        self.shards[worker]
            .client
            .get_or_init(|| {
                crate::http::outbound::builder()?
                    // Hyper's default HTTP/1 read-buffer limit (~400 KiB) already
                    // exceeds the 64 KiB guest metadata budget for response heads.
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(timeout.min(Duration::from_secs(5)))
                    .timeout(timeout)
                    .build()
                    .map_err(|e| e.to_string())
            })
            .clone()
            .map_err(|e| anyhow::anyhow!(e))
    }
    async fn fetch(self: Arc<Self>, key: Key, packet: Packet) {
        let result: Result<reqwest::Response> = async {
            let url = packet.meta["url"].as_str().context("fetch URL")?;
            let method = packet.meta["method"]
                .as_str()
                .unwrap_or("GET")
                .parse::<reqwest::Method>()?;
            let upload = if packet.meta["complete"].as_bool().unwrap_or(true) {
                reqwest::Body::from(packet.body)
            } else {
                let (tx, rx) = mpsc::channel(1);
                self.tables(key.0).responses.insert(key.1, tx);
                let body = HostBody {
                    full: None,
                    receiver: Some(rx),
                    hub: Some(self.clone()),
                    key,
                    pulling: false,
                    done: false,
                    outbound_upload: true,
                };
                reqwest::Body::wrap_stream(http_body_util::BodyDataStream::new(body))
            };
            let mut request = self.client(key.0)?.request(method, url).body(upload);
            for (name, value) in headers(&packet.meta)? {
                if transport_header(&name) {
                    continue;
                }
                request = request.header(name, header_value(&value)?);
            }
            Ok(request.send().await?)
        }
        .await;
        match result {
            Err(e) => {
                self.error(key, e.to_string());
            }
            Ok(mut response) => {
                let status = response.status().as_u16();
                let hs: Vec<_> = response
                    .headers()
                    .iter()
                    .map(|(k, v)| (k.as_str().to_owned(), latin1_text(v.as_bytes())))
                    .collect();
                let (tx, mut pulls) = mpsc::channel(1);
                self.tables(key.0).inputs.insert(key.1, tx);
                self.event(
                    key,
                    Packet::new(
                        2,
                        key.1,
                        status.into(),
                        json!({"headers":hs,"complete":false}),
                        vec![],
                    ),
                );
                let mut pending = Bytes::new();
                while pulls.recv().await.is_some() {
                    if pending.is_empty() {
                        match tokio::time::timeout(self.timeout, response.chunk()).await {
                            Ok(Ok(Some(bytes))) => pending = bytes,
                            Ok(Ok(None)) => {
                                self.event(key, Packet::new(4, key.1, 0, json!({}), vec![]));
                                break;
                            }
                            Ok(Err(e)) => {
                                self.error(key, e.to_string());
                                break;
                            }
                            Err(_) => {
                                self.error(key, "Body read timeout".into());
                                break;
                            }
                        }
                    }
                    let size = pending.len().min(CHUNK_SIZE);
                    let chunk = if size == pending.len() {
                        std::mem::take(&mut pending)
                    } else {
                        pending.split_to(size)
                    };
                    self.event(key, Packet::from_bytes(3, key.1, 0, json!({}), chunk));
                }
            }
        }
        let mut tables = self.tables(key.0);
        tables.inputs.remove(&key.1);
        tables.owners.remove(&key.1);
        tables.aborts.remove(&key.1);
    }
    fn incoming(self: &Arc<Self>, key: Key, mut body: Incoming) {
        let (tx, mut pulls) = mpsc::channel(1);
        self.tables(key.0).inputs.insert(key.1, tx);
        let hub = self.clone();
        let task = tokio::spawn(async move {
            let mut pending = Bytes::new();
            'pull: while pulls.recv().await.is_some() {
                while pending.is_empty() {
                    match tokio::time::timeout(hub.timeout, body.frame()).await {
                        Ok(Some(Ok(frame))) => {
                            if let Ok(data) = frame.into_data() {
                                pending = data;
                            }
                        }
                        Ok(None) => {
                            hub.event(key, Packet::new(4, key.1, 0, json!({}), vec![]));
                            break 'pull;
                        }
                        Ok(Some(Err(e))) => {
                            hub.error(key, e.to_string());
                            break 'pull;
                        }
                        Err(_) => {
                            hub.error(key, "Body read timeout".into());
                            break 'pull;
                        }
                    }
                }
                let size = pending.len().min(CHUNK_SIZE);
                let chunk = if size == pending.len() {
                    std::mem::take(&mut pending)
                } else {
                    pending.split_to(size)
                };
                hub.event(key, Packet::from_bytes(3, key.1, 0, json!({}), chunk));
            }
            let mut tables = hub.tables(key.0);
            tables.inputs.remove(&key.1);
            tables.aborts.remove(&key.1);
        });
        self.tables(key.0)
            .aborts
            .insert(key.1, task.abort_handle());
    }
}
fn header_value(value: &str) -> Result<hyper::header::HeaderValue> {
    let bytes = value
        .chars()
        .map(|c| u8::try_from(c as u32))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(hyper::header::HeaderValue::from_bytes(&bytes)?)
}
fn headers(meta: &Value) -> Result<Vec<(String, String)>> {
    let mut result = Vec::new();
    if let Some(pairs) = meta["headers"].as_array() {
        ensure!(pairs.len() <= 256, "Header count limit");
        for pair in pairs {
            let name = pair[0].as_str().context("Header name")?;
            let value = pair[1].as_str().context("Header value")?;
            hyper::header::HeaderName::from_bytes(name.as_bytes())?;
            header_value(value)?;
            result.push((name.into(), value.into()));
        }
    }
    Ok(result)
}
/// The lone complete response packet an engine without direct response
/// decoding produced for request `id`, validated as `commands` would.
fn complete_packet(packets: Vec<Packet>, id: u32) -> Dispatched {
    if let [packet] = &packets[..]
        && packet.kind == 1
        && packet.id == id
        && (200..=599).contains(&packet.aux)
        && packet.meta["complete"].as_bool() == Some(true)
        && let Ok(list) = headers(&packet.meta)
    {
        let mut headers = hyper::HeaderMap::with_capacity(list.len());
        for (name, value) in list {
            if transport_header(&name) {
                continue;
            }
            headers.append(
                hyper::header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                header_value(&value).unwrap(),
            );
        }
        let packet = packets.into_iter().next().unwrap();
        return Dispatched::Complete(CompleteResponse {
            status: packet.aux as u16,
            headers,
            body: packet.body,
        });
    }
    Dispatched::Commands(packets)
}
struct HostBody {
    full: Option<Bytes>,
    receiver: Option<mpsc::Receiver<std::result::Result<Bytes, String>>>,
    hub: Option<Arc<Hub>>,
    key: Key,
    pulling: bool,
    done: bool,
    outbound_upload: bool,
}
impl HostBody {
    fn full(bytes: Bytes) -> Self {
        Self {
            full: Some(bytes),
            receiver: None,
            hub: None,
            key: (0, 0),
            pulling: false,
            done: false,
            outbound_upload: false,
        }
    }
}
impl Body for HostBody {
    type Data = Bytes;
    type Error = std::io::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<Option<std::result::Result<Frame<Bytes>, Self::Error>>> {
        if self.done {
            return Poll::Ready(None);
        }
        if let Some(bytes) = self.full.take() {
            self.done = true;
            return Poll::Ready(Some(Ok(Frame::data(bytes))));
        }
        if self.receiver.is_none() {
            self.done = true;
            return Poll::Ready(None);
        }
        if !self.pulling {
            self.pulling = true;
            if let Some(hub) = &self.hub {
                hub.event(self.key, Packet::new(6, self.key.1, 0, json!({}), vec![]));
            }
        }
        match self.receiver.as_mut().unwrap().poll_recv(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Some(Ok(bytes))) => {
                self.pulling = false;
                Poll::Ready(Some(Ok(Frame::data(bytes))))
            }
            Poll::Ready(Some(Err(e))) => {
                self.done = true;
                Poll::Ready(Some(Err(std::io::Error::other(e))))
            }
            Poll::Ready(None) => {
                self.done = true;
                Poll::Ready(None)
            }
        }
    }
    fn is_end_stream(&self) -> bool {
        self.done
    }
    fn size_hint(&self) -> hyper::body::SizeHint {
        let mut hint = hyper::body::SizeHint::new();
        if let Some(bytes) = &self.full {
            hint.set_exact(bytes.len() as u64);
        } else if self.done {
            hint.set_exact(0);
        }
        hint
    }
}
impl Drop for HostBody {
    fn drop(&mut self) {
        if let Some(hub) = &self.hub {
            if self.outbound_upload {
                hub.tables(self.key.0).responses.remove(&self.key.1);
                if !self.done {
                    hub.event(self.key, Packet::new(7, self.key.1, 0, json!({}), vec![]));
                }
            } else {
                if self.done {
                    hub.stats(self.key.0)
                        .completed
                        .fetch_add(1, Ordering::Relaxed);
                }
                hub.cancel_request(self.key);
            }
        }
    }
}
/// One admitted request, released when its response body is dropped.
struct Permit(Rc<Local>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.hub.in_flight.fetch_sub(1, Ordering::Release);
    }
}
/// A response on a worker's connection. Admitted responses hold their permit;
/// `counted` marks a response finished in place, which only counts completion
/// (a tracked HostBody also cancels the guest's request state).
struct ResponseBody {
    inner: HostBody,
    permit: Option<Permit>,
    counted: bool,
}
impl ResponseBody {
    fn plain(bytes: Vec<u8>) -> Self {
        Self {
            inner: HostBody::full(Bytes::from(bytes)),
            permit: None,
            counted: false,
        }
    }
}
impl Drop for ResponseBody {
    fn drop(&mut self) {
        if self.counted
            && self.inner.done
            && let Some(permit) = &self.permit
        {
            permit
                .0
                .shard()
                .stats
                .completed
                .fetch_add(1, Ordering::Relaxed);
        }
    }
}
impl Body for ResponseBody {
    type Data = Bytes;
    type Error = std::io::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<Option<std::result::Result<Frame<Bytes>, Self::Error>>> {
        Pin::new(&mut self.inner).poll_frame(cx)
    }
    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
    fn size_hint(&self) -> hyper::body::SizeHint {
        self.inner.size_hint()
    }
}
type ResponseReceiver = oneshot::Receiver<(u16, Vec<(String, String)>, Option<Bytes>)>;
/// A request registered in its worker's tables, waiting for commands to
/// deliver its response. Dropping it unanswered (a disconnect or timeout)
/// cancels the request and tells the guest.
struct PendingRequest {
    local: Rc<Local>,
    key: Key,
    rx: Option<ResponseReceiver>,
    armed: bool,
}
impl Local {
    fn register(self: &Rc<Self>, id: u32) -> PendingRequest {
        let (tx, rx) = oneshot::channel();
        {
            let mut tables = self.hub.tables(self.index);
            tables.active.insert(id);
            self.shard().active.store(tables.active.len(), Ordering::Relaxed);
            tables.pending.insert(id, tx);
        }
        PendingRequest {
            local: self.clone(),
            key: (self.index, id),
            rx: Some(rx),
            armed: true,
        }
    }
}
impl Drop for PendingRequest {
    fn drop(&mut self) {
        if self.armed {
            self.local.hub.cancel_request(self.key);
        }
    }
}
/// A request with a complete body, queued for its worker's guest.
struct Job {
    id: u32,
    parts: hyper::http::request::Parts,
    body: Bytes,
    reply: oneshot::Sender<Outcome>,
}
enum Outcome {
    Complete(CompleteResponse),
    Pending(PendingRequest),
    Failed,
}
const DISPATCH_FAILURE: &str = "Internal Server Error";
/// A worker thread's guest and the state its connections share. Lives on
/// that thread only; dispatch borrows the guest for one synchronous call.
struct Local {
    index: usize,
    hub: Arc<Hub>,
    guest: RefCell<Worker>,
    next: Cell<u32>,
    last_event: Cell<Instant>,
    last_failure_log: Cell<Option<Instant>>,
    idle_reclaimed: Cell<bool>,
    // Startup dispatch is excluded from serving counters.
    baseline: [u64; 11],
    trace_gc: bool,
    // Requests ready for the guest. Connections queue them and one local task
    // dispatches every queued request back to back, keeping the guest's code
    // and data hot instead of interleaving it with parsing and socket calls.
    jobs: RefCell<Vec<Job>>,
    jobs_ready: Notify,
}
impl Local {
    fn shard(&self) -> &Shard {
        &self.hub.shards[self.index]
    }
    fn publish(&self, guest: &Worker) {
        let shard = self.shard();
        shard.memory.update(guest);
        let values = session_values(guest.metrics());
        for ((counter, value), base) in shard.stats.session.iter().zip(values).zip(self.baseline) {
            counter.store(value.saturating_sub(base), Ordering::Relaxed);
        }
    }
    fn trace(&self, guest: &mut Worker) {
        if self.trace_gc
            && let Some(session) = guest.session_mut()
        {
            let requests = self.hub.sum_tables(|t| t.active.len());
            let fetches = self.hub.sum_tables(|t| t.owners.len());
            session.trace_gc_context(requests, fetches);
        }
    }
    /// An id no live request or stream of this worker uses. Incoming requests
    /// use even ids; guest fetches use odd ones.
    fn reserve(&self) -> u32 {
        if self.shard().active.load(Ordering::Relaxed) == 0 {
            let id = self.next.get();
            self.next.set(id.wrapping_add(2));
            if id != 0 {
                return id;
            }
        }
        let tables = self.hub.tables(self.index);
        loop {
            let id = self.next.get();
            self.next.set(id.wrapping_add(2));
            if id != 0 && !tables.active.contains(&id) {
                return id;
            }
        }
    }
    fn dispatch_request(
        &self,
        id: u32,
        head: &RequestHead,
        body: &Bytes,
        complete: bool,
    ) -> Result<Dispatched> {
        let mut guest = self.guest.borrow_mut();
        self.idle_reclaimed.set(false);
        self.trace(&mut guest);
        let result = match &mut *guest {
            Worker::Wasm(session) => session
                .dispatch_request(id, head, body, complete, complete)
                .map(|output| match output {
                    Dispatched::Commands(packets) if complete => complete_packet(packets, id),
                    output => output,
                }),
            #[cfg(not(offscript_compact))]
            Worker::Native(native) => native
                .dispatch(&head.packet(id, complete, body.clone()))
                .map(|packets| {
                    if complete {
                        complete_packet(packets, id)
                    } else {
                        Dispatched::Commands(packets)
                    }
                }),
        };
        self.publish(&guest);
        drop(guest);
        self.last_event.set(Instant::now());
        result
    }
    fn event(&self, packet: Packet) {
        let result = {
            let mut guest = self.guest.borrow_mut();
            self.idle_reclaimed.set(false);
            self.trace(&mut guest);
            let result = guest.dispatch(&packet);
            self.publish(&guest);
            result
        };
        match result {
            Ok(commands) => self.hub.commands(self.index, commands),
            Err(error) => {
                let key = (self.index, packet.id);
                let owner = if packet.kind == 8 {
                    (self.index, packet.aux)
                } else {
                    let owner = self.hub.tables(self.index).owners.get(&packet.id).copied();
                    owner.map_or(key, |owner| (self.index, owner))
                };
                self.failed(owner, packet.kind, error);
            }
        }
        self.last_event.set(Instant::now());
    }
    // This is a dispatch failure, distinct from a valid JS Response, an
    // application exception, or an explicit handler error. The HTTP client
    // gets no engine details, even when the operator opts into backtraces.
    #[cold]
    fn log_dispatch_failure(&self, error: &anyhow::Error) {
        let now = Instant::now();
        if self.last_failure_log.get().is_some_and(|last| now.duration_since(last) < Duration::from_secs(1)) {
            return;
        }
        self.last_failure_log.set(Some(now));
        let worker = self.index;
        if std::env::var_os("OFFSCRIPT_WASM_BACKTRACE").as_deref() == Some(std::ffi::OsStr::new("1")) {
            eprintln!("HTTP worker {worker}: {error:#}");
            return;
        }
        let trap = error.downcast_ref::<wasmtime::Error>()
            .and_then(|guest| guest.downcast_ref::<wasmtime::Trap>());
        match trap {
            Some(wasmtime::Trap::Interrupt) => eprintln!(
                "HTTP worker {worker}: handler exceeded the {} ms request deadline",
                self.hub.timeout.as_millis()
            ),
            Some(trap) => eprintln!("HTTP worker {worker}: {trap}"),
            None => eprintln!("HTTP worker {worker}: {error}. Set OFFSCRIPT_WASM_BACKTRACE=1 for details."),
        }
    }
    fn failed(&self, owner: Key, kind: u32, error: anyhow::Error) {
        self.log_dispatch_failure(&error);
        self.hub.fail_response(owner, DISPATCH_FAILURE.into());
        self.hub.cancel_request(owner);
        // Traps bypass the guest's JS error handler. Clear its
        // request state even if the host has already sent a 500.
        if kind != 7 {
            self.hub
                .event(owner, Packet::new(7, owner.1, 0, json!({}), vec![]));
        }
    }
    fn idle_maintenance(
        &self,
        reply: Option<(Duration, oneshot::Sender<bool>)>,
        gc_idle_after: Option<Duration>,
    ) {
        let shard = self.shard();
        if reply.is_none() {
            shard.memory.idle_check_pending.store(false, Ordering::Relaxed);
        }
        let mut guest = self.guest.borrow_mut();
        if !self.idle_reclaimed.get()
            && gc_idle_after.is_some_and(|delay| self.last_event.get().elapsed() >= delay)
            && self.hub.no_active_requests()
            && let Some(session) = guest.session_mut()
        {
            match session.reclaim_idle_memory() {
                Ok(()) => self.idle_reclaimed.set(true),
                Err(error) => eprintln!("idle GC: {error:#}"),
            }
            shard.memory.update(&guest);
        }
        if let Some((delay, reply)) = reply {
            // This FIFO acknowledgement also ensures each worker's
            // GC has finished before the process-wide trim.
            let gc_ready = guest.session().is_none()
                || gc_idle_after.is_none()
                || self.idle_reclaimed.get();
            let _ = reply.send(gc_ready && self.last_event.get().elapsed() >= delay);
        }
    }
}
fn reply(status: u16, body: Vec<u8>) -> Response<ResponseBody> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(ResponseBody::plain(body))
        .unwrap()
}
fn text_reply(status: u16, body: &'static [u8]) -> Response<ResponseBody> {
    Response::builder()
        .status(status)
        .body(ResponseBody::plain(body.to_vec()))
        .unwrap()
}
fn complete_reply(response: CompleteResponse, permit: Permit) -> Response<ResponseBody> {
    let mut result = Response::new(ResponseBody {
        inner: HostBody::full(response.body),
        permit: Some(permit),
        counted: true,
    });
    *result.status_mut() =
        hyper::StatusCode::from_u16(response.status).expect("validated response status");
    *result.headers_mut() = response.headers;
    result
}
async fn handle(
    request: Request<Incoming>,
    local: Rc<Local>,
) -> std::result::Result<Response<ResponseBody>, Infallible> {
    let hub = &*local.hub;
    if let Some(slots) = &hub.memory_details
        && request.uri().path() == "/__offscript/diagnostics/trim"
    {
        if request.method() != hyper::Method::POST {
            return Ok(reply(405, br#"{"error":"POST required"}"#.to_vec()));
        }
        let level = match request.uri().query().unwrap_or("level=light") {
            "level=light" => trim::TrimLevel::Light,
            "level=full" => trim::TrimLevel::Full,
            _ => {
                return Ok(reply(
                    400,
                    br#"{"error":"level must be light or full"}"#.to_vec(),
                ));
            }
        };
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            return Ok(reply(
                429,
                br#"{"error":"Memory maintenance already pending"}"#.to_vec(),
            ));
        };
        return Ok(
            match tokio::time::timeout(hub.timeout, hub.trim_memory(level, Arc::new(permit))).await
            {
                Ok(Ok(report)) => reply(200, serde_json::to_vec(&report).unwrap()),
                Ok(Err(error)) => reply(
                    500,
                    serde_json::to_vec(&json!({"error":format!("{error:#}")})).unwrap(),
                ),
                Err(_) => reply(504, br#"{"error":"Memory trim timeout"}"#.to_vec()),
            },
        );
    }
    if let Some(slots) = &hub.memory_details
        && request.uri().path() == "/__offscript/diagnostics/memory"
    {
        if request.method() != hyper::Method::GET {
            return Ok(reply(405, br#"{"error":"GET required"}"#.to_vec()));
        }
        // Keep admission bounded even if a caller times out while a worker is
        // executing. Each queued message retains this permit until consumed.
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            return Ok(reply(
                429,
                br#"{"error":"Memory snapshot already pending"}"#.to_vec(),
            ));
        };
        return Ok(
            match tokio::time::timeout(hub.timeout, hub.memory_report(Some(Arc::new(permit)))).await
            {
                Ok(Ok(report)) => reply(200, serde_json::to_vec(&report).unwrap()),
                Ok(Err(error)) => reply(
                    500,
                    serde_json::to_vec(&json!({"error":format!("{error:#}")})).unwrap(),
                ),
                Err(_) => reply(504, br#"{"error":"Memory snapshot timeout"}"#.to_vec()),
            },
        );
    }
    if let Some(permits) = hub.diagnostic_permits
        && request.uri().path() == "/__offscript/diagnostics/gc"
    {
        if request.method() != hyper::Method::POST {
            return Ok(reply(405, br#"{"error":"POST required"}"#.to_vec()));
        }
        // Hold all request permits through both workers' FIFO barriers and GC.
        // New application traffic receives Busy while this explicit diagnostic
        // is active. Existing traffic must have drained before admission.
        // `permits` is the whole admission limit: only nothing in flight admits it.
        let permits = permits as usize;
        if !hub.try_admit(permits) {
            return Ok(reply(
                409,
                br#"{"error":"Drain requests before diagnostic GC"}"#.to_vec(),
            ));
        }
        let _guard = AdmissionGuard(hub, permits);
        let metrics = hub.snapshot();
        if [
            "active_requests",
            "active_inputs",
            "active_fetches",
            "active_io_tasks",
            "active_timers",
            "pending_responses",
            "streaming_responses",
        ]
        .iter()
        .any(|key| metrics[key].as_u64() != Some(0))
        {
            return Ok(reply(
                409,
                br#"{"error":"Drain resources before diagnostic GC"}"#.to_vec(),
            ));
        }
        return Ok(
            match tokio::time::timeout(hub.timeout, hub.memory_report(None)).await {
                Ok(Ok(report)) => reply(200, serde_json::to_vec(&report).unwrap()),
                Ok(Err(error)) => reply(
                    500,
                    serde_json::to_vec(&json!({"error":format!("{error:#}")})).unwrap(),
                ),
                Err(_) => reply(504, br#"{"error":"Diagnostic GC timeout"}"#.to_vec()),
            },
        );
    }
    if hub.metrics && request.uri().path() == "/__offscript/metrics" {
        return Ok(Response::new(ResponseBody::plain(
            serde_json::to_vec(&hub.snapshot()).unwrap(),
        )));
    }
    if hub.stopping.load(Ordering::Relaxed) || !hub.try_admit(1) {
        return Ok(text_reply(503, b"Busy"));
    }
    let permit = Permit(local.clone());
    let id = local.reserve();
    let key = (local.index, id);
    local.shard().stats.requests.fetch_add(1, Ordering::Relaxed);
    let (parts, body) = request.into_parts();
    let known = body.size_hint().exact();
    if known.is_some_and(|n| n <= CHUNK_SIZE as u64) {
        let body = if known == Some(0) {
            Bytes::new()
        } else {
            match tokio::time::timeout(hub.timeout, body.collect()).await {
                Ok(Ok(bytes)) => bytes.to_bytes(),
                _ => return Ok(text_reply(400, b"Body read failed")),
            }
        };
        let outcome = if hub.in_flight.load(Ordering::Relaxed) == 1 && local.jobs.borrow().is_empty() {
            Ok(local.dispatch_complete_job(id, &parts, &body))
        } else {
            let (reply, outcome) = oneshot::channel();
            local.jobs.borrow_mut().push(Job {
                id,
                parts,
                body,
                reply,
            });
            local.jobs_ready.notify_one();
            outcome.await
        };
        Ok(match outcome {
            Ok(Outcome::Complete(response)) => complete_reply(response, permit),
            Ok(Outcome::Pending(pending)) => wait(pending, permit).await,
            Ok(Outcome::Failed) => {
                let mut headers = hyper::HeaderMap::new();
                headers.insert(
                    hyper::header::CONTENT_TYPE,
                    hyper::header::HeaderValue::from_static("text/plain"),
                );
                complete_reply(
                    CompleteResponse {
                        status: 500,
                        headers,
                        body: Bytes::from_static(DISPATCH_FAILURE.as_bytes()),
                    },
                    permit,
                )
            }
            // The worker is stopping.
            Err(_) => text_reply(503, b"Busy"),
        })
    } else {
        let head = RequestHead {
            encrypted: hub.tls.is_some(),
            method: parts.method.as_str(),
            uri: &parts.uri,
            headers: &parts.headers,
        };
        let pending = local.register(id);
        local.hub.incoming(key, body);
        match local.dispatch_request(id, &head, &Bytes::new(), false) {
            Ok(Dispatched::Commands(commands)) => local.hub.commands(local.index, commands),
            Ok(Dispatched::Complete(_)) => unreachable!("streaming requests decode commands"),
            Err(error) => local.failed(key, 1, error),
        }
        Ok(wait(pending, permit).await)
    }
}
/// Dispatch every queued complete request, then hand each its outcome.
async fn run_jobs(local: Rc<Local>) {
    let mut batch = Vec::new();
    loop {
        local.jobs_ready.notified().await;
        std::mem::swap(&mut batch, &mut *local.jobs.borrow_mut());
        for job in batch.drain(..) {
            local.run_job(job);
        }
    }
}
impl Local {
    fn dispatch_complete_job(
        self: &Rc<Self>,
        id: u32,
        parts: &hyper::http::request::Parts,
        body: &Bytes,
    ) -> Outcome {
        let head = RequestHead {
            encrypted: self.hub.tls.is_some(),
            method: parts.method.as_str(),
            uri: &parts.uri,
            headers: &parts.headers,
        };
        let key = (self.index, id);
        match self.dispatch_request(id, &head, body, true) {
            Ok(Dispatched::Complete(response)) => Outcome::Complete(response),
            Ok(Dispatched::Commands(commands)) => {
                let pending = self.register(id);
                self.hub.commands(self.index, commands);
                Outcome::Pending(pending)
            }
            Err(error) => {
                // The guest never registered this request (its commands were
                // lost with the trap): answer directly, then let it clear state.
                self.shard().stats.errors.fetch_add(1, Ordering::Relaxed);
                self.hub
                    .event(key, Packet::new(7, id, 0, json!({}), vec![]));
                self.log_dispatch_failure(&error);
                Outcome::Failed
            }
        }
    }
    fn run_job(self: &Rc<Self>, job: Job) {
        let outcome = self.dispatch_complete_job(job.id, &job.parts, &job.body);
        // A disconnected request's outcome drops here; a pending one cancels.
        let _ = job.reply.send(outcome);
    }
}
/// The general path: a response that commands deliver later, possibly streamed.
async fn wait(mut pending: PendingRequest, permit: Permit) -> Response<ResponseBody> {
    let hub = &pending.local.hub;
    let key = pending.key;
    let rx = pending.rx.take().unwrap();
    match tokio::time::timeout(hub.timeout, rx).await {
        Ok(Ok((status, headers, full))) => {
            let receiver = if full.is_none() {
                let (tx, rx) = mpsc::channel(1);
                hub.tables(key.0).responses.insert(key.1, tx);
                Some(rx)
            } else {
                None
            };
            let mut response = Response::builder().status(status);
            for (name, value) in headers {
                if transport_header(&name) {
                    continue;
                }
                response = response.header(
                    name,
                    header_value(&value).expect("validated response header"),
                );
            }
            let body = ResponseBody {
                inner: HostBody {
                    full,
                    receiver,
                    hub: Some(hub.clone()),
                    key,
                    pulling: false,
                    done: false,
                    outbound_upload: false,
                },
                permit: Some(permit),
                counted: false,
            };
            pending.armed = false;
            response.body(body).unwrap_or_else(|_| {
                Response::builder()
                    .status(500)
                    .body(ResponseBody::plain(b"Invalid response".to_vec()))
                    .unwrap()
            })
        }
        _ => {
            hub.stats(key.0).errors.fetch_add(1, Ordering::Relaxed);
            text_reply(504, b"Handler timeout")
        }
    }
}
/// A worker thread's event loop: guest events, accepted connections and
/// maintenance arrive in one FIFO queue; connections run as local tasks.
async fn run_worker(
    local: Rc<Local>,
    mut receiver: mpsc::UnboundedReceiver<WorkerMessage>,
    gc_idle_after: Option<Duration>,
) {
    tokio::task::spawn_local(run_jobs(local.clone()));
    while let Some(message) = receiver.recv().await {
        if local.hub.stopping.load(Ordering::Relaxed) {
            break;
        }
        match message {
            WorkerMessage::Stop => break,
            WorkerMessage::Connection(stream, slot) => {
                let local = local.clone();
                tokio::task::spawn_local(async move {
                    let Some(stream) = local.hub.socket(stream, slot).await else {
                        return;
                    };
                    let mut builder = hyper::server::conn::http1::Builder::new();
                    if local.hub.tls.is_some() {
                        builder
                            .timer(hyper_util::rt::TokioTimer::new())
                            .header_read_timeout(Duration::from_secs(30));
                    }
                    let _ = builder
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(move |request| handle(request, local.clone())),
                        )
                        .await;
                });
            }
            WorkerMessage::Event(packet) => local.event(packet),
            WorkerMessage::IdleMaintenance(reply) => local.idle_maintenance(reply, gc_idle_after),
            WorkerMessage::TrimMemory(level, reply, permit) => {
                if !reply.is_closed() {
                    let mut guest = local.guest.borrow_mut();
                    let result = guest.session_mut()
                        .context("memory trim requires the Wasm engine")
                        .and_then(|session| session.trim_memory(level));
                    local.shard().memory.update(&guest);
                    drop(permit);
                    let _ = reply.send(result);
                }
            }
            WorkerMessage::CollectMemory(reply) => {
                let mut guest = local.guest.borrow_mut();
                let result = guest.session_mut()
                    .context("diagnostic GC requires a guest engine")
                    .and_then(Session::collect_memory);
                local.shard().memory.update(&guest);
                let _ = reply.send(result);
            }
            WorkerMessage::MemoryDetails(reply, permit) => {
                if !reply.is_closed() {
                    let result = local.guest.borrow().session()
                        .context("memory details require a guest engine")
                        .map(Session::memory_details);
                    // Sending can wake the coordinator on another thread.
                    // Release this worker's share first, so the next request
                    // cannot see an already completed snapshot as pending.
                    drop(permit);
                    let _ = reply.send(result);
                }
                // Sampling is not application activity: leave the
                // idle clock and reclamation state untouched.
            }
        }
    }
}

pub struct Server {
    pub address: SocketAddr,
    pub compile_milliseconds: f64,
    pub startup_milliseconds: f64,
    hub: Arc<Hub>,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
    threads: Vec<std::thread::JoinHandle<()>>,
    ticker: Option<JoinHandle<()>>,
    timer_tasks: Vec<JoinHandle<()>>,
    interrupt: Option<(wasmtime::Engine, u64)>,
    #[cfg(not(offscript_compact))]
    node_exit: Option<mpsc::Receiver<Result<()>>>,
}
impl Server {
    /// A captured server can close itself, or lose its worker to a guest trap.
    #[cfg(not(offscript_compact))]
    #[doc(hidden)]
    pub async fn node_worker_exit(&mut self) -> Result<()> {
        match &mut self.node_exit {
            Some(rx) => rx.recv().await.context("Node HTTP workers stopped")?,
            None => std::future::pending().await,
        }
    }
    fn stop_workers(&self) {
        self.hub.stopping.store(true, Ordering::Relaxed);
        for shard in &self.hub.shards {
            let _ = shard.sender.send(WorkerMessage::Stop);
        }
        if let Some((engine, ticks)) = &self.interrupt {
            for _ in 0..=*ticks {
                engine.increment_epoch();
            }
        }
    }
    fn abort_io(&self) {
        for shard in &self.hub.shards {
            let tasks: Vec<_> = shard
                .tables
                .lock()
                .unwrap()
                .aborts
                .drain()
                .map(|(_, task)| task)
                .collect();
            for task in tasks {
                task.abort();
            }
        }
    }
    pub fn metrics(&self) -> Value {
        self.hub.snapshot()
    }
    pub async fn shutdown(mut self) -> Result<Value> {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        self.abort_io();
        self.stop_workers();
        for task in self.timer_tasks.drain(..) {
            task.abort();
        }
        for shard in &self.hub.shards {
            *shard.timers.lock().unwrap() = TimerQueue::default();
        }
        for thread in self.threads.drain(..) {
            thread
                .join()
                .map_err(|_| anyhow::anyhow!("HTTP worker panicked"))?;
        }
        if let Some(ticker) = self.ticker.take() {
            ticker.abort();
        }
        Ok(self.hub.snapshot())
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop_workers();
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Some(ticker) = self.ticker.take() {
            ticker.abort();
        }
        self.abort_io();
        for task in self.timer_tasks.drain(..) {
            task.abort();
        }
        for shard in &self.hub.shards {
            *shard.timers.lock().unwrap() = TimerQueue::default();
        }
        for shard in &self.hub.shards {
            let _ = shard.sender.send(WorkerMessage::Stop);
        }
    }
}
#[derive(Clone)]
enum Startup {
    Fetch(Option<Arc<super::TieredApplication>>),
    #[cfg(not(offscript_compact))]
    Node(Arc<crate::NodeServerProgram>),
}

pub async fn start(config: ServerConfig) -> Result<Server> {
    start_inner(config, Startup::Fetch(None)).await
}

/// Start a trusted Node program on the same HTTP listener and worker pool.
#[cfg(not(offscript_compact))]
pub async fn start_node(config: ServerConfig, mut program: crate::NodeServerProgram) -> Result<Server> {
    ensure!(matches!(config.engine, EngineKind::Wasm) && config.prepared_module.is_none()
        && config.gc_heap_initial_bytes.is_none(), "Node programs supply their own engine");
    ensure!(!config.memory_details && !config.memory_diagnostics && !config.count_allocations,
        "HTTP memory diagnostics require a Fetch application");
    if config.workers > 1 && std::env::var_os("OFFSCRIPT_LIVE_GROUPS").is_none_or(|v| v != "0") {
        program.plans = Some(Default::default());
    }
    start_inner(config, Startup::Node(Arc::new(program))).await
}

/// Start a source application against the shared HTTP runtime. Keep the
/// prepared-module API for standalone executables and embedders unchanged.
#[cfg(not(offscript_compact))]
pub async fn start_tiered(
    mut config: ServerConfig,
    application: super::TieredApplication,
) -> Result<Server> {
    ensure!(config.prepared_module.is_none() && !config.count_allocations,
        "a tiered application supplies its own uninstrumented module");
    config.prepared_module = Some(application.shell.clone());
    start_inner(config, Startup::Fetch(Some(Arc::new(application)))).await
}

async fn start_inner(config: ServerConfig, startup: Startup) -> Result<Server> {
    let is_node = !matches!(startup, Startup::Fetch(_));
    ensure!(
        config
            .native_heap_idle_after
            .is_none_or(|delay| !delay.is_zero()),
        "Native heap idle period must be positive"
    );
    ensure!(
        config.native_heap_idle_after.is_none() || crate::native_allocator::GLIBC_TRIM_SUPPORTED,
        "Native heap trimming requires Linux/glibc and a build without the jemalloc feature; jemalloc uses background decay"
    );
    ensure!(
        config
            .gc_target_percent
            .is_none_or(|percent| (1..=99).contains(&percent)),
        "GC target must be 1..=99 percent"
    );
    #[cfg(offscript_latency_gc)]
    ensure!(
        !config.latency_gc || matches!(config.engine, EngineKind::Wasm),
        "latency GC requires the Wasm engine"
    );
    ensure!(
        config.gc_idle_after.is_none_or(|delay| !delay.is_zero()),
        "GC idle period must be positive"
    );
    ensure!(
        config.workers > 0 && config.workers <= 256,
        "Invalid worker count"
    );
    ensure!(config.max_requests > 0, "Invalid concurrency limit");
    ensure!(
        !config.memory_details || matches!(config.engine, EngineKind::Wasm),
        "memory details require the Wasm engine"
    );
    ensure!(
        !config.memory_diagnostics || matches!(config.engine, EngineKind::Wasm),
        "diagnostic GC requires the Wasm engine"
    );
    let diagnostic_permits = if config.memory_diagnostics {
        Some(u32::try_from(config.max_requests).context("diagnostic concurrency limit")?)
    } else {
        None
    };
    ensure!(
        !config.timeout.is_zero() && config.timeout <= Duration::from_secs(3600),
        "Timeout must be between 1 ns and 1 hour"
    );
    ensure!(
        config.prepared_module.is_none() || matches!(config.engine, EngineKind::Wasm),
        "prepared modules require the Wasm engine"
    );
    ensure!(
        config.gc_heap_initial_bytes.is_none() || matches!(config.engine, EngineKind::Wasm),
        "GC heap configuration requires the Wasm engine"
    );
    ensure!(
        config.prepared_module.is_none() || config.gc_heap_initial_bytes.is_none(),
        "configure the GC heap on the prepared module's engine"
    );
    let placements = crate::affinity::http_placements(config.workers)?;
    let listener = TcpListener::bind(config.listen).await?;
    let address = listener.local_addr()?;
    let start = Instant::now();
    #[cfg(offscript_compact)]
    let module = Some(config.prepared_module.context("compact HTTP requires a precompiled application")?);
    #[cfg(not(offscript_compact))]
    let module = if !is_node && matches!(config.engine, EngineKind::Wasm) {
        if let Some(module) = config.prepared_module.clone() {
            Some(module)
        } else {
            let source = config.source.clone();
            Some(
                tokio::task::spawn_blocking(move || -> Result<_> {
                    Ok(super::prepared::compile_application_with_gc_heap(
                        &source,
                        config.count_allocations,
                        config.gc_heap_initial_bytes,
                    )?
                    .module)
                })
                .await??,
            )
        }
    } else {
        None
    };
    let engine = match &startup {
        Startup::Fetch(_) => module.as_ref().map(wasmtime::Module::engine),
        #[cfg(not(offscript_compact))]
        Startup::Node(program) => Some(program.engine()),
    };
    let epoch_ticks = (config.timeout.as_millis() / 10).max(1) as u64;
    let interrupt = engine.map(|e| (e.clone(), epoch_ticks));
    // Runs on the caller's runtime, never on a worker thread a guest can occupy.
    let ticker = engine.map(|engine| {
        let engine = engine.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(10));
            loop {
                interval.tick().await;
                engine.increment_epoch();
            }
        })
    });
    let compile_milliseconds = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let mut shards = Vec::new();
    let mut receivers = Vec::new();
    for _ in 0..config.workers {
        let (tx, rx) = mpsc::unbounded_channel();
        shards.push(Shard {
            sender: tx,
            tables: Mutex::default(),
            active: AtomicUsize::new(0),
            stats: Counters::default(),
            memory: WorkerMemory::default(),
            timers: Mutex::default(),
            timer_wake: Notify::new(),
            client: OnceLock::new(),
        });
        receivers.push(rx);
    }
    let hub = Arc::new(Hub {
        shards,
        tls: config.tls,
        timers_started: AtomicU64::new(0),
        timers_fired: AtomicU64::new(0),
        native_idle_trims: AtomicU64::new(0),
        native_idle_trim_released: AtomicU64::new(0),
        native_idle_trim_ns: AtomicU64::new(0),
        native_idle_trim_max_ns: AtomicU64::new(0),
        timeout: config.timeout,
        max_requests: config.max_requests,
        metrics: config.metrics_endpoint,
        diagnostic_permits,
        memory_details: config.memory_details.then(|| Arc::new(Semaphore::new(1))),
        stopping: AtomicBool::new(false),
        in_flight: PaddedAtomicUsize(AtomicUsize::new(0)),
    });
    // Wasmtime's call hook runs on every guest entry, exit and host call;
    // only reports read the count it maintains.
    let count_host_calls = config.metrics_endpoint
        || config.memory_diagnostics
        || config.memory_details
        || config.count_allocations;
    let mut threads = Vec::new();
    // Workers start one at a time and link the same modules. Share their
    // decoded units until the last one is ready, or until startup fails.
    #[cfg(not(offscript_compact))]
    let startup_reuse = match &startup {
        Startup::Node(program) => Some(crate::units::module_cache::StartupReuse::new(program.engine(), config.workers)),
        Startup::Fetch(_) => None,
    };
    #[cfg(not(offscript_compact))]
    let (exit_tx, node_exit) = is_node.then(|| mpsc::channel(1)).unzip();
    for (index, receiver) in receivers.into_iter().enumerate() {
        let thread_hub = hub.clone();
        let placement = placements.get(index).copied();
        let module = module.clone();
        let startup = startup.clone();
        #[cfg(not(offscript_compact))]
        let exit_tx = exit_tx.clone();
        let kind = config.engine;
        let timeout = config.timeout;
        let gc_target_percent = config.gc_target_percent;
        #[cfg(offscript_latency_gc)]
        let latency_gc = config.latency_gc;
        #[cfg(not(offscript_latency_gc))]
        let latency_gc = false;
        let gc_idle_after = config.gc_idle_after;
        let (ready_tx, ready_rx) = oneshot::channel();
        // The guest runs on this thread: it needs the stack Wasmtime's limit
        // assumes, not Rust's 2 MiB default (docs/stack-overflow.md).
        let thread = crate::host::guest_thread_builder()
            .name(format!("offscript-http-{index}"))
            .spawn(move || {
                let hub = thread_hub;
                let mut runtime = tokio::runtime::Builder::new_current_thread();
                if let Some(placement) = placement {
                    if let Err(error) = placement.pin() {
                        let _ = ready_tx.send(Err(anyhow::Error::new(error)
                            .context("could not place an HTTP worker (OFFSCRIPT_HTTP_AFFINITY=0 turns this off)")));
                        return;
                    }
                    // Blocking tasks such as DNS lookups start threads from here.
                    runtime.on_thread_start(move || placement.release());
                }
                let runtime = match runtime.enable_all().build() {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = ready_tx.send(Err(error.into()));
                        return;
                    }
                };
                let application = match startup {
                    Startup::Fetch(application) => application,
                    #[cfg(not(offscript_compact))]
                    Startup::Node(program) => {
                        let tasks = tokio::task::LocalSet::new();
                        let outcome = tasks.block_on(&runtime, node::run(
                            program, hub, index, receiver, address, gc_target_percent,
                            latency_gc, gc_idle_after, epoch_ticks, ready_tx,
                        ));
                        let _ = exit_tx.expect("Node worker exit channel").try_send(outcome);
                        return;
                    }
                };
                let entered = runtime.enter();
                let trace_gc = std::env::var_os("OFFSCRIPT_HTTP_GC_TRACE").is_some();
                let guest = Worker::new(kind, module.as_ref(), application.as_deref(), timeout, count_host_calls);
                // The store now owns its linked inputs. Release the shared
                // startup image before entering the worker event loop.
                drop(application);
                let guest = match guest {
                    Ok(mut g) => {
                        if let Some(session) = g.session_mut() {
                            if hub.memory_details.is_some() {
                                session.enable_memory_details();
                            }
                            if let Err(error) = session.set_gc_target_percent(gc_target_percent) {
                                let _ = ready_tx.send(Err(error));
                                return;
                            }
                            if latency_gc {
                                session.enable_latency_gc();
                            }
                        }
                        // Startup timers must be registered even before the first
                        // incoming request. Startup dispatch is excluded from serving counters.
                        if matches!(kind, EngineKind::Wasm) {
                            match g.dispatch(&Packet::new(9, 0, 0, json!({}), vec![])) {
                                Ok(commands) => hub.commands(index, commands),
                                Err(error) => {
                                    let _ = ready_tx.send(Err(error));
                                    return;
                                }
                            }
                        }
                        hub.shards[index].memory.update(&g);
                        g
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let local = Rc::new(Local {
                    index,
                    baseline: session_values(guest.metrics()),
                    hub,
                    guest: RefCell::new(guest),
                    next: Cell::new(2),
                    last_event: Cell::new(Instant::now()),
                    last_failure_log: Cell::new(None),
                    idle_reclaimed: Cell::new(false),
                    trace_gc,
                    jobs: RefCell::new(Vec::new()),
                    jobs_ready: Notify::new(),
                });
                let _ = ready_tx.send(Ok(()));
                drop(entered);
                let tasks = tokio::task::LocalSet::new();
                tasks.block_on(&runtime, run_worker(local, receiver, gc_idle_after));
                // Connections and their responses release their guest state
                // while the runtime still exists.
                let entered = runtime.enter();
                drop(tasks);
                drop(entered);
            })?;
        threads.push(thread);
        if let Err(error) = ready_rx
            .await
            .context("HTTP worker startup")
            .and_then(|r| r)
        {
            for shard in &hub.shards {
                let _ = shard.sender.send(WorkerMessage::Stop);
            }
            for thread in threads {
                let _ = thread.join();
            }
            if let Some(ticker) = ticker {
                ticker.abort();
            }
            return Err(error);
        }
    }
    #[cfg(not(offscript_compact))]
    drop(startup_reuse);
    let timer_workers = if is_node { 0 } else { config.workers };
    let mut timer_tasks: Vec<_> = (0..timer_workers)
        .map(|worker| tokio::spawn(run_timers(hub.clone(), worker)))
        .collect();
    if let Some(delay) = config
        .gc_idle_after
        .filter(|_| matches!(config.engine, EngineKind::Wasm))
    {
        let idle_hub = hub.clone();
        timer_tasks.push(tokio::spawn(async move {
            let mut interval = tokio::time::interval(delay);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                if idle_hub.stopping.load(Ordering::Relaxed) {
                    break;
                }
                for shard in &idle_hub.shards {
                    // At most one queued check per worker, even if guest code
                    // is busy for much longer than the maintenance interval.
                    if !shard
                        .memory
                        .idle_check_pending
                        .swap(true, Ordering::Relaxed)
                    {
                        let _ = shard.sender.send(WorkerMessage::IdleMaintenance(None));
                    }
                }
            }
        }));
    }
    if let Some(delay) = config.native_heap_idle_after {
        timer_tasks.push(tokio::spawn(run_native_heap_maintenance(
            hub.clone(),
            delay,
        )));
    }
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
    let task_hub = hub.clone();
    // Bound queued and idle connections as well as admitted requests.
    let sockets = (is_node || hub.tls.is_some())
        .then(|| Arc::new(Semaphore::new(config.max_requests.clamp(256, 65_536))));
    // Connections are assigned round-robin and stay on their worker, whose
    // thread parses, dispatches and writes every request they carry.
    let task = tokio::spawn(async move {
        let mut next = 0usize;
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { break; };
                    let slot = if let Some(slots) = &sockets {
                        let Ok(slot) = slots.clone().try_acquire_owned() else { continue };
                        Some(slot)
                    } else {
                        None
                    };
                    let _ = stream.set_nodelay(true);
                    let Ok(stream) = stream.into_std() else { continue; };
                    let shard = &task_hub.shards[next % task_hub.shards.len()];
                    next = next.wrapping_add(1);
                    let _ = shard.sender.send(WorkerMessage::Connection(stream, slot));
                }
            }
        }
    });
    Ok(Server {
        address,
        compile_milliseconds,
        startup_milliseconds: start.elapsed().as_secs_f64() * 1000.0,
        hub,
        shutdown: Some(shutdown_tx),
        task: Some(task),
        threads,
        ticker,
        timer_tasks,
        interrupt,
        #[cfg(not(offscript_compact))]
        node_exit,
    })
}
enum Worker {
    Wasm(Box<Session>),
    #[cfg(not(offscript_compact))]
    Native(super::reference::Native),
}
impl Worker {
    fn session(&self) -> Option<&Session> {
        match self {
            Self::Wasm(session) => Some(session),
            #[cfg(not(offscript_compact))]
            Self::Native(_) => None,
        }
    }
    fn session_mut(&mut self) -> Option<&mut Session> {
        match self {
            Self::Wasm(session) => Some(session),
            #[cfg(not(offscript_compact))]
            Self::Native(_) => None,
        }
    }
    fn new(
        kind: EngineKind,
        module: Option<&wasmtime::Module>,
        application: Option<&super::TieredApplication>,
        timeout: Duration,
        count_host_calls: bool,
    ) -> Result<Self> {
        match kind {
            EngineKind::Wasm => Ok(Self::Wasm(Box::new(Session::with_application(
                module.unwrap(),
                application,
                timeout,
                true,
                count_host_calls,
            )?))),
            #[cfg(not(offscript_compact))]
            EngineKind::Native => Ok(Self::Native(super::reference::Native::default())),
        }
    }
    fn dispatch(&mut self, p: &Packet) -> Result<Vec<Packet>> {
        match self {
            Self::Wasm(s) => s.dispatch(p),
            #[cfg(not(offscript_compact))]
            Self::Native(s) => s.dispatch(p),
        }
    }
    fn metrics(&self) -> &SessionMetrics {
        match self {
            Self::Wasm(s) => &s.metrics,
            #[cfg(not(offscript_compact))]
            Self::Native(s) => &s.metrics,
        }
    }
}

#[cfg(all(test, offscript_latency_gc))]
mod tests {
    use super::*;

    fn start_error(config: ServerConfig) -> Option<String> {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_stack_size(crate::GUEST_THREAD_STACK_BYTES)
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                match start(config).await {
                    Ok(server) => {
                        server.shutdown().await.unwrap();
                        None
                    }
                    Err(error) => Some(format!("{error:#}")),
                }
            })
    }

    #[test]
    fn latency_gc_is_opt_in_and_never_silently_ignored() {
        assert!(!ServerConfig::default().latency_gc);
        let native = start_error(ServerConfig {
            latency_gc: true,
            engine: EngineKind::Native,
            ..Default::default()
        });
        assert!(native.unwrap().contains("requires the Wasm engine"));
        let wasm = start_error(ServerConfig { latency_gc: true, ..Default::default() });
        assert_eq!(wasm, None);
    }
}
