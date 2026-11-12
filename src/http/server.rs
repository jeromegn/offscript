use super::{
    protocol::{CHUNK_SIZE, Packet},
    session::{Session, SessionMetrics},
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
    collections::{BTreeMap, HashMap, HashSet},
    convert::Infallible,
    net::SocketAddr,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    },
    task::{Context as TaskContext, Poll},
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    sync::{Notify, Semaphore, mpsc, oneshot},
    task::JoinHandle,
};

type Key = (usize, u32);
type ResponseSender = oneshot::Sender<(u16, Vec<(String, String)>, Option<Bytes>)>;
#[derive(Clone, Copy, Debug)]
pub enum EngineKind {
    Wasm,
    Native,
    #[cfg(feature = "http-quickjs")]
    QuickJs,
}
#[derive(Clone)]
pub struct ServerConfig {
    pub listen: SocketAddr,
    pub workers: usize,
    pub engine: EngineKind,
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
    /// above). Includes copying reserve. This is a heuristic, not a memory limit.
    pub gc_target_percent: Option<u8>,
    /// Collect and discard unused GC pages once after this idle period. None disables it.
    pub gc_idle_after: Option<Duration>,
    /// Opt-in, process-wide glibc page reclamation once per idle period. Runs
    /// after idle GC, outside the async executor. None leaves allocator policy alone.
    pub native_heap_idle_after: Option<Duration>,
    /// Reference-engine control: use QuickJS's own JSON implementation.
    pub quickjs_native_json: bool,
}
impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            listen: ([127, 0, 0, 1], 0).into(),
            workers: 1,
            engine: EngineKind::Wasm,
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
            gc_idle_after: Some(Duration::from_secs(1)),
            native_heap_idle_after: None,
            quickjs_native_json: false,
        }
    }
}
#[derive(Default)]
struct Counters {
    requests: AtomicU64,
    completed: AtomicU64,
    errors: AtomicU64,
    commands: AtomicU64,
    fetches: AtomicU64,
    body_pulls: AtomicU64,
    dispatches: AtomicU64,
    guest_ns: AtomicU64,
    host_calls: AtomicU64,
    application_host_calls: AtomicU64,
    host_copies: AtomicU64,
    guest_copies: AtomicU64,
    gc_allocations: AtomicU64,
    number_allocations: AtomicU64,
    native_idle_trims: AtomicU64,
    native_idle_trim_released: AtomicU64,
    native_idle_trim_ns: AtomicU64,
    native_idle_trim_max_ns: AtomicU64,
    bulk_input_packets: AtomicU64,
    bulk_output_bodies: AtomicU64,
    bulk_copy_bytes: AtomicU64,
}
impl Counters {
    fn snapshot(&self) -> Value {
        json!({"requests":self.requests.load(Ordering::Relaxed),"completed":self.completed.load(Ordering::Relaxed),"errors":self.errors.load(Ordering::Relaxed),"commands":self.commands.load(Ordering::Relaxed),"fetches":self.fetches.load(Ordering::Relaxed),"body_pulls":self.body_pulls.load(Ordering::Relaxed),"dispatches":self.dispatches.load(Ordering::Relaxed),"guest_nanoseconds":self.guest_ns.load(Ordering::Relaxed),"host_calls":self.host_calls.load(Ordering::Relaxed),"application_host_calls":self.application_host_calls.load(Ordering::Relaxed),"boundary_bytes":self.host_copies.load(Ordering::Relaxed),"guest_copy_bytes":self.guest_copies.load(Ordering::Relaxed),"gc_allocations":self.gc_allocations.load(Ordering::Relaxed),"number_allocations":self.number_allocations.load(Ordering::Relaxed),"bulk_input_packets":self.bulk_input_packets.load(Ordering::Relaxed),"bulk_output_bodies":self.bulk_output_bodies.load(Ordering::Relaxed),"bulk_copy_bytes":self.bulk_copy_bytes.load(Ordering::Relaxed)})
    }
    fn add(&self, a: &SessionMetrics, b: &SessionMetrics) {
        for (counter, value) in [
            (&self.dispatches, b.dispatches - a.dispatches),
            (&self.guest_ns, b.guest_nanoseconds - a.guest_nanoseconds),
            (&self.host_calls, b.host_calls - a.host_calls),
            (
                &self.application_host_calls,
                b.application_host_calls - a.application_host_calls,
            ),
            (&self.host_copies, b.boundary_bytes - a.boundary_bytes),
            (&self.guest_copies, b.guest_copy_bytes - a.guest_copy_bytes),
            (&self.gc_allocations, b.gc_allocations - a.gc_allocations),
            (
                &self.bulk_input_packets,
                b.bulk_input_packets - a.bulk_input_packets,
            ),
            (
                &self.bulk_output_bodies,
                b.bulk_output_bodies - a.bulk_output_bodies,
            ),
            (&self.bulk_copy_bytes, b.bulk_copy_bytes - a.bulk_copy_bytes),
            (
                &self.number_allocations,
                b.number_allocations - a.number_allocations,
            ),
        ] {
            counter.fetch_add(value, Ordering::Relaxed);
        }
    }
}
enum WorkerMessage {
    Event(Packet),
    IdleMaintenance(Option<(Duration, oneshot::Sender<bool>)>),
    CollectMemory(oneshot::Sender<Result<Value>>),
    TrimMemory(crate::embedding::TrimLevel, oneshot::Sender<Result<crate::embedding::TrimReport>>,
        Arc<tokio::sync::OwnedSemaphorePermit>),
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
        let (gc_heap, linear) = guest.memory_capacities();
        self.gc_heap.store(gc_heap, Ordering::Relaxed);
        self.linear.store(linear, Ordering::Relaxed);
        if let Worker::Wasm(session) = guest {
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
async fn run_timers(hub: Arc<Hub>, worker: usize) {
    loop {
        let notified = hub.timer_wake[worker].notified();
        let deadline = hub.timers[worker]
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
                let mut timers = hub.timers[worker].lock().unwrap();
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
        let mut replies = Vec::with_capacity(hub.workers.len());
        for worker in &hub.workers {
            let (send, receive) = oneshot::channel();
            if worker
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
                trim_hub
                    .stats
                    .native_idle_trim_ns
                    .fetch_add(ns, Ordering::Relaxed);
                trim_hub
                    .stats
                    .native_idle_trim_max_ns
                    .fetch_max(ns, Ordering::Relaxed);
                trim_hub
                    .stats
                    .native_idle_trim_released
                    .fetch_add(u64::from(released), Ordering::Relaxed);
                trim_hub
                    .stats
                    .native_idle_trims
                    .fetch_add(1, Ordering::Relaxed);
            }
            true
        })
        .await
        .unwrap_or(false);
    }
}

struct Hub {
    workers: Vec<mpsc::UnboundedSender<WorkerMessage>>,
    worker_memory: Vec<WorkerMemory>,
    pending: Mutex<HashMap<Key, ResponseSender>>,
    active: Mutex<HashSet<Key>>,
    responses: Mutex<HashMap<Key, mpsc::Sender<std::result::Result<Bytes, String>>>>,
    inputs: Mutex<HashMap<Key, mpsc::Sender<bool>>>,
    owners: Mutex<HashMap<Key, Key>>,
    aborts: Mutex<HashMap<Key, tokio::task::AbortHandle>>,
    timers: Vec<Mutex<TimerQueue>>,
    timer_wake: Vec<Notify>,
    timers_started: AtomicU64,
    timers_fired: AtomicU64,
    stats: Counters,
    client: reqwest::Client,
    timeout: Duration,
    next: AtomicU32,
    worker: AtomicUsize,
    slots: Arc<Semaphore>,
    max_requests: usize,
    metrics: bool,
    diagnostic_permits: Option<u32>,
    memory_details: Option<Arc<Semaphore>>,
    stopping: Arc<AtomicBool>,
}
impl Hub {
    fn activity(&self) -> (u64, u64) {
        (
            self.stats.requests.load(Ordering::Relaxed),
            self.stats.dispatches.load(Ordering::Relaxed),
        )
    }
    // Maintenance only: no extra clocks, allocation or atomics on request paths.
    fn native_heap_idle(&self) -> bool {
        !self.stopping.load(Ordering::Relaxed)
            && self.slots.available_permits() == self.max_requests
            && self.active.lock().unwrap().is_empty()
            && self.pending.lock().unwrap().is_empty()
            && self.responses.lock().unwrap().is_empty()
            && self.inputs.lock().unwrap().is_empty()
            && self.owners.lock().unwrap().is_empty()
            && self.aborts.lock().unwrap().is_empty()
            && self.timers.iter().all(|t| t.lock().unwrap().ids.is_empty())
    }
    fn snapshot(&self) -> Value {
        let mut result = self.stats.snapshot();
        result["native_idle_trims"] = json!(self.stats.native_idle_trims.load(Ordering::Relaxed));
        // Number of calls that released pages, not a byte count.
        result["native_idle_trim_released"] =
            json!(self.stats.native_idle_trim_released.load(Ordering::Relaxed));
        result["native_idle_trim_nanoseconds"] =
            json!(self.stats.native_idle_trim_ns.load(Ordering::Relaxed));
        result["native_idle_trim_max_nanoseconds"] =
            json!(self.stats.native_idle_trim_max_ns.load(Ordering::Relaxed));
        let memory: Vec<_> = self
            .worker_memory
            .iter()
            .map(|m| {
                (
                    m.gc_heap.load(Ordering::Relaxed),
                    m.linear.load(Ordering::Relaxed),
                )
            })
            .collect();
        result["gc_heap_capacity_bytes"] = json!(memory.iter().map(|m| m.0).sum::<u64>());
        result["idle_gc_reclaims"] = json!(
            self.worker_memory
                .iter()
                .map(|m| m.idle_reclaims.load(Ordering::Relaxed))
                .sum::<u64>()
        );
        result["idle_gc_discard_bytes"] = json!(
            self.worker_memory
                .iter()
                .map(|m| m.idle_discard_bytes.load(Ordering::Relaxed))
                .sum::<u64>()
        );
        result["idle_gc_nanoseconds"] = json!(
            self.worker_memory
                .iter()
                .map(|m| m.idle_gc_ns.load(Ordering::Relaxed))
                .sum::<u64>()
        );
        result["linear_memory_bytes"] = json!(memory.iter().map(|m| m.1).sum::<u64>());
        result["worker_memory"] = json!(
            memory
                .iter()
                .map(|m| { json!({"gc_heap_capacity_bytes":m.0, "linear_memory_bytes":m.1}) })
                .collect::<Vec<_>>()
        );
        result["active_inputs"] = json!(self.inputs.lock().unwrap().len());
        result["active_requests"] = json!(self.active.lock().unwrap().len());
        result["active_fetches"] = json!(self.owners.lock().unwrap().len());
        result["active_io_tasks"] = json!(self.aborts.lock().unwrap().len());
        result["active_timers"] = json!(
            self.timers
                .iter()
                .map(|timers| timers.lock().unwrap().ids.len())
                .sum::<usize>()
        );
        result["timers_started"] = json!(self.timers_started.load(Ordering::Relaxed));
        result["timers_fired"] = json!(self.timers_fired.load(Ordering::Relaxed));
        result["pending_responses"] = json!(self.pending.lock().unwrap().len());
        result["streaming_responses"] = json!(self.responses.lock().unwrap().len());
        #[cfg(feature = "http-memory-diagnostics")]
        if self.diagnostic_permits.is_some() || self.memory_details.is_some() {
            result["rust_allocator"] = super::memory_diagnostics::snapshot();
        }
        result
    }
    async fn trim_memory(&self, level: crate::embedding::TrimLevel,
        permit: Arc<tokio::sync::OwnedSemaphorePermit>) -> Result<Value> {
        let mut replies = Vec::with_capacity(self.workers.len());
        for worker in &self.workers {
            let (send, receive) = oneshot::channel();
            worker.send(WorkerMessage::TrimMemory(level, send, permit.clone()))
                .map_err(|_| anyhow::anyhow!("trim worker stopped"))?;
            replies.push(receive);
        }
        let mut workers = Vec::with_capacity(replies.len());
        for reply in replies { workers.push(reply.await??); }
        let allocator = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            crate::native_allocator::purge_unused_memory()
        }).await?;
        Ok(json!({"workers":workers, "allocator":allocator}))
    }

    async fn memory_report(
        &self,
        read_only: Option<Arc<tokio::sync::OwnedSemaphorePermit>>,
    ) -> Result<Value> {
        let mut replies = Vec::with_capacity(self.workers.len());
        for worker in &self.workers {
            let (send, receive) = oneshot::channel();
            worker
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
                let table = self.$name.lock().unwrap();
                tables.insert(stringify!($name).into(), json!({"length":table.len(),"capacity":table.capacity()}));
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
        let _ = self.workers[key.0].send(WorkerMessage::Event(packet));
    }
    fn error(&self, key: Key, message: String) {
        self.event(
            key,
            Packet::new(5, key.1, 0, json!({"error":message}), vec![]),
        );
    }
    fn cancel_input(&self, key: Key) {
        self.inputs.lock().unwrap().remove(&key);
        if key.1 & 1 == 1 {
            self.responses.lock().unwrap().remove(&key);
        }
        if let Some(task) = self.aborts.lock().unwrap().remove(&key) {
            task.abort();
        }
        self.owners.lock().unwrap().remove(&key);
    }
    fn cancel_request(&self, key: Key) {
        self.active.lock().unwrap().remove(&key);
        let guest_live = self.inputs.lock().unwrap().contains_key(&key)
            || self.responses.lock().unwrap().contains_key(&key)
            || self
                .owners
                .lock()
                .unwrap()
                .values()
                .any(|owner| *owner == key)
            || self.pending.lock().unwrap().contains_key(&key);
        self.pending.lock().unwrap().remove(&key);
        self.responses.lock().unwrap().remove(&key);
        self.cancel_input(key);
        let children: Vec<_> = self
            .owners
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(k, v)| (*v == key).then_some(*k))
            .collect();
        for child in children {
            self.cancel_input(child);
        }
        if guest_live {
            self.event(key, Packet::new(7, key.1, 0, json!({}), vec![]));
        }
    }
    fn commands(self: &Arc<Self>, worker: usize, packets: Vec<Packet>) {
        for packet in packets {
            self.stats.commands.fetch_add(1, Ordering::Relaxed);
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
                    if let Some(tx) = self.pending.lock().unwrap().remove(&key) {
                        let _ =
                            tx.send((packet.aux as u16, headers, complete.then_some(packet.body)));
                    }
                }
                2 => {
                    self.stats.fetches.fetch_add(1, Ordering::Relaxed);
                    let owner = (worker, packet.aux);
                    let owned = self
                        .owners
                        .lock()
                        .unwrap()
                        .values()
                        .filter(|k| **k == owner)
                        .count();
                    if owned >= 64 {
                        self.error(key, "Concurrent fetch limit".into());
                        continue;
                    }
                    self.owners.lock().unwrap().insert(key, owner);
                    let hub = self.clone();
                    let (start, started) = oneshot::channel();
                    let task = tokio::spawn(async move {
                        let _ = started.await;
                        hub.fetch(key, packet).await;
                    });
                    self.aborts.lock().unwrap().insert(key, task.abort_handle());
                    let _ = start.send(());
                }
                3 => {
                    self.stats.body_pulls.fetch_add(1, Ordering::Relaxed);
                    let tx = self.inputs.lock().unwrap().get(&key).cloned();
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
                    if self.owners.lock().unwrap().contains_key(&key) {
                        self.error(key, message);
                        self.cancel_input(key);
                    } else {
                        self.fail_response(key, message);
                    }
                }
                7 => {
                    let tx = self.responses.lock().unwrap().get(&key).cloned();
                    if let Some(tx) = tx
                        && tx.try_send(Ok(packet.body)).is_err()
                    {
                        self.cancel_request(key);
                    }
                }
                8 => {
                    self.responses.lock().unwrap().remove(&key);
                }
                9 => {
                    let delay = packet.meta["delay"].as_u64();
                    let count = self.timers[worker].lock().unwrap().ids.len();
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
                    let mut timers = self.timers[worker].lock().unwrap();
                    if self.stopping.load(Ordering::Relaxed) {
                        continue;
                    }
                    timers.insert(deadline, key.1, packet.aux);
                    drop(timers);
                    self.timers_started.fetch_add(1, Ordering::Relaxed);
                    self.timer_wake[worker].notify_one();
                }
                10 => {
                    self.timers[worker].lock().unwrap().remove(key.1);
                    self.timer_wake[worker].notify_one();
                }
                _ => self.fail_response(key, format!("Unknown guest command {}", packet.kind)),
            }
        }
    }
    fn fail_response(&self, key: Key, message: String) {
        self.stats.errors.fetch_add(1, Ordering::Relaxed);
        if let Some(tx) = self.pending.lock().unwrap().remove(&key) {
            let _ = tx.send((
                500,
                vec![("content-type".into(), "text/plain".into())],
                Some(Bytes::copy_from_slice(message.as_bytes())),
            ));
        }
        if let Some(tx) = self.responses.lock().unwrap().remove(&key) {
            let _ = tx.try_send(Err(message));
        }
        self.cancel_input(key);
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
                self.responses.lock().unwrap().insert(key, tx);
                let body = HostBody {
                    full: None,
                    receiver: Some(rx),
                    hub: Some(self.clone()),
                    key,
                    pulling: false,
                    done: false,
                    outbound_upload: true,
                    _permit: None,
                };
                reqwest::Body::wrap_stream(http_body_util::BodyDataStream::new(body))
            };
            let mut request = self.client.request(method, url).body(upload);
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
                    .map(|(k, v)| {
                        (
                            k.as_str().to_owned(),
                            v.as_bytes()
                                .iter()
                                .map(|b| char::from(*b))
                                .collect::<String>(),
                        )
                    })
                    .collect();
                let (tx, mut pulls) = mpsc::channel(1);
                self.inputs.lock().unwrap().insert(key, tx);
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
        self.inputs.lock().unwrap().remove(&key);
        self.owners.lock().unwrap().remove(&key);
        self.aborts.lock().unwrap().remove(&key);
    }
    fn incoming(self: &Arc<Self>, key: Key, mut body: Incoming) {
        let (tx, mut pulls) = mpsc::channel(1);
        self.inputs.lock().unwrap().insert(key, tx);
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
            hub.inputs.lock().unwrap().remove(&key);
            hub.aborts.lock().unwrap().remove(&key);
        });
        self.aborts.lock().unwrap().insert(key, task.abort_handle());
    }
}
// The transport owns message framing and connection lifetime. Forwarded
// responses must not reuse an upstream connection's hop-by-hop framing.
fn transport_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "connection"
            | "keep-alive"
            | "transfer-encoding"
            | "content-length"
            | "te"
            | "trailer"
            | "upgrade"
    )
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
struct HostBody {
    full: Option<Bytes>,
    receiver: Option<mpsc::Receiver<std::result::Result<Bytes, String>>>,
    hub: Option<Arc<Hub>>,
    key: Key,
    pulling: bool,
    done: bool,
    outbound_upload: bool,
    _permit: Option<tokio::sync::OwnedSemaphorePermit>,
}
impl HostBody {
    fn plain(bytes: Vec<u8>) -> Self {
        Self {
            full: Some(Bytes::from(bytes)),
            receiver: None,
            hub: None,
            key: (0, 0),
            pulling: false,
            done: false,
            outbound_upload: false,
            _permit: None,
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
                hub.responses.lock().unwrap().remove(&self.key);
                if !self.done {
                    hub.event(self.key, Packet::new(7, self.key.1, 0, json!({}), vec![]));
                }
            } else {
                if self.done {
                    hub.stats.completed.fetch_add(1, Ordering::Relaxed);
                }
                hub.cancel_request(self.key);
            }
        }
    }
}
struct PendingGuard {
    hub: Arc<Hub>,
    key: Key,
    armed: bool,
}
impl Drop for PendingGuard {
    fn drop(&mut self) {
        if self.armed {
            self.hub.cancel_request(self.key);
        }
    }
}
async fn handle(
    request: Request<Incoming>,
    hub: Arc<Hub>,
) -> std::result::Result<Response<HostBody>, Infallible> {
    if let Some(slots) = &hub.memory_details
        && request.uri().path() == "/__ferroscript/diagnostics/trim" {
        let reply = |status, body: Vec<u8>| Response::builder().status(status)
            .header("content-type", "application/json").body(HostBody::plain(body)).unwrap();
        if request.method() != hyper::Method::POST {
            return Ok(reply(405, br#"{"error":"POST required"}"#.to_vec()));
        }
        let level = match request.uri().query().unwrap_or("level=light") {
            "level=light" => crate::embedding::TrimLevel::Light,
            "level=full" => crate::embedding::TrimLevel::Full,
            _ => return Ok(reply(400, br#"{"error":"level must be light or full"}"#.to_vec())),
        };
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            return Ok(reply(429, br#"{"error":"Memory maintenance already pending"}"#.to_vec()));
        };
        return Ok(match tokio::time::timeout(hub.timeout, hub.trim_memory(level, Arc::new(permit))).await {
            Ok(Ok(report)) => reply(200, serde_json::to_vec(&report).unwrap()),
            Ok(Err(error)) => reply(500, serde_json::to_vec(&json!({"error":format!("{error:#}")})).unwrap()),
            Err(_) => reply(504, br#"{"error":"Memory trim timeout"}"#.to_vec()),
        });
    }
    if let Some(slots) = &hub.memory_details
        && request.uri().path() == "/__ferroscript/diagnostics/memory"
    {
        let reply = |status, body: Vec<u8>| {
            Response::builder()
                .status(status)
                .header("content-type", "application/json")
                .body(HostBody::plain(body))
                .unwrap()
        };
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
        && request.uri().path() == "/__ferroscript/diagnostics/gc"
    {
        let reply = |status, body: Vec<u8>| {
            Response::builder()
                .status(status)
                .header("content-type", "application/json")
                .body(HostBody::plain(body))
                .unwrap()
        };
        if request.method() != hyper::Method::POST {
            return Ok(reply(405, br#"{"error":"POST required"}"#.to_vec()));
        }
        // Hold all request permits through both workers' FIFO barriers and GC.
        // New application traffic receives Busy while this explicit diagnostic
        // is active. Existing traffic must have drained before admission.
        let Ok(_guard) = hub.slots.clone().try_acquire_many_owned(permits) else {
            return Ok(reply(
                409,
                br#"{"error":"Drain requests before diagnostic GC"}"#.to_vec(),
            ));
        };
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
    if hub.metrics && request.uri().path() == "/__ferroscript/metrics" {
        return Ok(Response::new(HostBody::plain(
            serde_json::to_vec(&hub.snapshot()).unwrap(),
        )));
    }
    let permit = match hub.slots.clone().try_acquire_owned() {
        Ok(p) => p,
        Err(_) => {
            return Ok(Response::builder()
                .status(503)
                .body(HostBody::plain(b"Busy".to_vec()))
                .unwrap());
        }
    };
    let worker = hub.worker.fetch_add(1, Ordering::Relaxed) % hub.workers.len();
    // Incoming requests use even IDs; guest fetches use odd IDs. Reserve through
    // body completion so wrapping the counter cannot alias a slow live stream.
    let key = loop {
        let id = hub.next.fetch_add(2, Ordering::Relaxed);
        if id != 0 && hub.active.lock().unwrap().insert((worker, id)) {
            break (worker, id);
        }
    };
    let id = key.1;
    let mut guard = PendingGuard {
        hub: hub.clone(),
        key,
        armed: true,
    };
    hub.stats.requests.fetch_add(1, Ordering::Relaxed);
    let (parts, body) = request.into_parts();
    let hs: Vec<_> = parts
        .headers
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_owned(),
                v.as_bytes()
                    .iter()
                    .map(|b| char::from(*b))
                    .collect::<String>(),
            )
        })
        .collect();
    let host = parts
        .headers
        .get("host")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost");
    let meta = json!({"method":parts.method.as_str(),"url":format!("http://{host}{}",parts.uri),"headers":hs});
    let (tx, rx) = oneshot::channel();
    hub.pending.lock().unwrap().insert(key, tx);
    let known = body.size_hint().exact();
    let (initial, complete) = if known.is_some_and(|n| n <= CHUNK_SIZE as u64) {
        match tokio::time::timeout(hub.timeout, body.collect()).await {
            Ok(Ok(bytes)) => (bytes.to_bytes(), true),
            _ => {
                return Ok(Response::builder()
                    .status(400)
                    .body(HostBody::plain(b"Body read failed".to_vec()))
                    .unwrap());
            }
        }
    } else {
        hub.incoming(key, body);
        (Bytes::new(), false)
    };
    hub.event(
        key,
        Packet::from_bytes(1, id, u32::from(complete), meta, initial),
    );
    match tokio::time::timeout(hub.timeout, rx).await {
        Ok(Ok((status, headers, full))) => {
            let receiver = if full.is_none() {
                let (tx, rx) = mpsc::channel(1);
                hub.responses.lock().unwrap().insert(key, tx);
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
            let body = HostBody {
                full,
                receiver,
                hub: Some(hub.clone()),
                key,
                pulling: false,
                done: false,
                outbound_upload: false,
                _permit: Some(permit),
            };
            guard.armed = false;
            Ok(response.body(body).unwrap_or_else(|_| {
                Response::builder()
                    .status(500)
                    .body(HostBody::plain(b"Invalid response".to_vec()))
                    .unwrap()
            }))
        }
        _ => {
            hub.stats.errors.fetch_add(1, Ordering::Relaxed);
            Ok(Response::builder()
                .status(504)
                .body(HostBody::plain(b"Handler timeout".to_vec()))
                .unwrap())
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
}
impl Server {
    fn stop_workers(&self) {
        self.hub.stopping.store(true, Ordering::Relaxed);
        for worker in &self.hub.workers {
            let _ = worker.send(WorkerMessage::Stop);
        }
        if let Some((engine, ticks)) = &self.interrupt {
            for _ in 0..=*ticks {
                engine.increment_epoch();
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
        let tasks: Vec<_> = self
            .hub
            .aborts
            .lock()
            .unwrap()
            .drain()
            .map(|(_, v)| v)
            .collect();
        for task in tasks {
            task.abort();
        }
        self.stop_workers();
        for task in self.timer_tasks.drain(..) {
            task.abort();
        }
        for timers in &self.hub.timers {
            *timers.lock().unwrap() = TimerQueue::default();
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
        for task in self
            .hub
            .aborts
            .lock()
            .unwrap()
            .drain()
            .map(|(_, task)| task)
        {
            task.abort();
        }
        for task in self.timer_tasks.drain(..) {
            task.abort();
        }
        for timers in &self.hub.timers {
            *timers.lock().unwrap() = TimerQueue::default();
        }
        for worker in &self.hub.workers {
            let _ = worker.send(WorkerMessage::Stop);
        }
    }
}
pub async fn start(config: ServerConfig) -> Result<Server> {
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
        !config.memory_details || !matches!(config.engine, EngineKind::Native),
        "memory details require the Wasm or QuickJS engine"
    );
    ensure!(
        !config.memory_diagnostics || !matches!(config.engine, EngineKind::Native),
        "diagnostic GC requires the Wasm or QuickJS engine"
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
    #[cfg(feature = "http-quickjs")]
    ensure!(
        !config.quickjs_native_json || matches!(config.engine, EngineKind::QuickJs),
        "native QuickJS JSON requires the QuickJS engine"
    );
    #[cfg(not(feature = "http-quickjs"))]
    ensure!(
        !config.quickjs_native_json,
        "native QuickJS JSON requires the http-quickjs feature"
    );
    let listener = TcpListener::bind(config.listen).await?;
    let address = listener.local_addr()?;
    let start = Instant::now();
    let module = if matches!(config.engine, EngineKind::Wasm) {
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
    let interrupt = module.as_ref().map(|m| {
        (
            m.engine().clone(),
            (config.timeout.as_millis() / 10).max(1) as u64,
        )
    });
    let ticker = module.as_ref().map(|module| {
        let engine = module.engine().clone();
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
    let mut workers = Vec::new();
    let mut receivers = Vec::new();
    for _ in 0..config.workers {
        let (tx, rx) = mpsc::unbounded_channel();
        workers.push(tx);
        receivers.push(rx);
    }
    let hub = Arc::new(Hub {
        worker_memory: (0..config.workers)
            .map(|_| WorkerMemory::default())
            .collect(),
        workers,
        pending: Mutex::new(HashMap::new()),
        active: Mutex::new(HashSet::new()),
        responses: Mutex::new(HashMap::new()),
        inputs: Mutex::new(HashMap::new()),
        owners: Mutex::new(HashMap::new()),
        aborts: Mutex::new(HashMap::new()),
        timers: (0..config.workers)
            .map(|_| Mutex::new(TimerQueue::default()))
            .collect(),
        timer_wake: (0..config.workers).map(|_| Notify::new()).collect(),
        timers_started: AtomicU64::new(0),
        timers_fired: AtomicU64::new(0),
        stats: Counters::default(),
        client: reqwest::Client::builder()
            // Keep response-head room above the guest metadata budget while
            // bounding adaptive read buffers retained by pooled connections.
            .http1_max_buf_size(2 * super::protocol::MAX_METADATA)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(config.timeout.min(Duration::from_secs(5)))
            .timeout(config.timeout)
            .build()?,
        timeout: config.timeout,
        next: AtomicU32::new(2),
        worker: AtomicUsize::new(0),
        slots: Arc::new(Semaphore::new(config.max_requests)),
        max_requests: config.max_requests,
        metrics: config.metrics_endpoint,
        diagnostic_permits,
        memory_details: config.memory_details.then(|| Arc::new(Semaphore::new(1))),
        stopping: Arc::new(AtomicBool::new(false)),
    });
    let mut threads = Vec::new();
    for (index, mut receiver) in receivers.into_iter().enumerate() {
        let hub = hub.clone();
        let module = module.clone();
        let source = config.source.clone();
        let kind = config.engine;
        let timeout = config.timeout;
        let gc_target_percent = config.gc_target_percent;
        let gc_idle_after = config.gc_idle_after;
        let native_json = config.quickjs_native_json;
        let handle = tokio::runtime::Handle::current();
        let (ready_tx, ready_rx) = oneshot::channel();
        let startup_workers = hub.workers.clone();
        // The guest runs on this thread: it needs the stack Wasmtime's limit
        // assumes, not Rust's 2 MiB default (docs/stack-overflow.md).
        let thread = crate::host::guest_thread_builder()
            .name(format!("ferroscript-http-{index}"))
            .spawn(move || {
                let _runtime = handle.enter();
                let trace_gc = std::env::var_os("FERROSCRIPT_HTTP_GC_TRACE").is_some();
                let guest = Worker::new(
                    kind,
                    module.as_ref(),
                    &source,
                    timeout,
                    hub.stopping.clone(),
                    native_json,
                );
                let mut guest = match guest {
                    Ok(mut g) => {
                        if hub.memory_details.is_some()
                            && let Worker::Wasm(session) = &mut g
                        {
                            session.enable_memory_details();
                        }
                        if let Worker::Wasm(session) = &mut g
                            && let Err(error) = session.set_gc_target_percent(gc_target_percent)
                        {
                            let _ = ready_tx.send(Err(error));
                            return;
                        }
                        // Startup timers must be registered even before the first
                        // incoming request. Startup dispatch is excluded from serving counters.
                        if !matches!(kind, EngineKind::Native) {
                            match g.dispatch(&Packet::new(9, 0, 0, json!({}), vec![])) {
                                Ok(commands) => hub.commands(index, commands),
                                Err(error) => {
                                    let _ = ready_tx.send(Err(error));
                                    return;
                                }
                            }
                        }
                        hub.worker_memory[index].update(&g);
                        let _ = ready_tx.send(Ok(()));
                        g
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let mut last_event = Instant::now();
                let mut idle_reclaimed = false;
                while let Some(message) = receiver.blocking_recv() {
                    if hub.stopping.load(Ordering::Relaxed) {
                        break;
                    }
                    match message {
                        WorkerMessage::Stop => break,
                        WorkerMessage::IdleMaintenance(reply) => {
                            if reply.is_none() {
                                hub.worker_memory[index]
                                    .idle_check_pending
                                    .store(false, Ordering::Relaxed);
                            }
                            if !idle_reclaimed
                                && gc_idle_after.is_some_and(|delay| last_event.elapsed() >= delay)
                                && hub.active.lock().unwrap().is_empty()
                                && let Worker::Wasm(session) = &mut guest
                            {
                                match session.reclaim_idle_memory() {
                                    Ok(()) => idle_reclaimed = true,
                                    Err(error) => eprintln!("idle GC: {error:#}"),
                                }
                                hub.worker_memory[index].update(&guest);
                            }
                            if let Some((delay, reply)) = reply {
                                // This FIFO acknowledgement also ensures each worker's
                                // GC has finished before the process-wide trim.
                                let gc_ready = !matches!(guest, Worker::Wasm(_))
                                    || gc_idle_after.is_none()
                                    || idle_reclaimed;
                                let _ = reply.send(gc_ready && last_event.elapsed() >= delay);
                            }
                        }
                        WorkerMessage::TrimMemory(level, reply, _permit) => {
                            if !reply.is_closed() {
                                let result = match &mut guest {
                                    Worker::Wasm(session) => session.trim_memory(level),
                                    _ => Err(anyhow::anyhow!("memory trim requires the Wasm engine")),
                                };
                                hub.worker_memory[index].update(&guest);
                                let _ = reply.send(result);
                            }
                        }
                        WorkerMessage::CollectMemory(reply) => {
                            let result = match &mut guest {
                                Worker::Wasm(session) => session.collect_memory(),
                                #[cfg(feature = "http-quickjs")]
                                Worker::QuickJs(session) => session.collect_memory(),
                                _ => Err(anyhow::anyhow!("diagnostic GC requires a guest engine")),
                            };
                            hub.worker_memory[index].update(&guest);
                            let _ = reply.send(result);
                        }
                        WorkerMessage::MemoryDetails(reply, _permit) => {
                            if !reply.is_closed() {
                                let result = match &guest {
                                    Worker::Wasm(session) => Ok(session.memory_details()),
                                    #[cfg(feature = "http-quickjs")]
                                    Worker::QuickJs(session) => Ok(session.memory_details()),
                                    _ => Err(anyhow::anyhow!(
                                        "memory details require a guest engine"
                                    )),
                                };
                                let _ = reply.send(result);
                            }
                            // Sampling is not application activity: leave the
                            // idle clock and reclamation state untouched.
                        }
                        WorkerMessage::Event(packet) => {
                            idle_reclaimed = false;
                            if trace_gc && let Worker::Wasm(session) = &mut guest {
                                let requests = hub.active.lock().unwrap().len();
                                let fetches = hub.owners.lock().unwrap().len();
                                session.trace_gc_context(requests, fetches);
                            }
                            let before = guest.metrics();
                            let result = guest.dispatch(&packet);
                            hub.worker_memory[index].update(&guest);
                            let after = guest.metrics();
                            hub.stats.add(&before, &after);
                            match result {
                                Ok(commands) => hub.commands(index, commands),
                                Err(error) => {
                                    let key = (index, packet.id);
                                    let owner = if packet.kind == 8 {
                                        (index, packet.aux)
                                    } else {
                                        hub.owners.lock().unwrap().get(&key).copied().unwrap_or(key)
                                    };
                                    hub.fail_response(owner, format!("{error:#}"));
                                    hub.cancel_request(owner);
                                    // Traps bypass the guest's JS error handler. Clear its
                                    // request state even if the host has already sent a 500.
                                    if packet.kind != 7 {
                                        hub.event(
                                            owner,
                                            Packet::new(7, owner.1, 0, json!({}), vec![]),
                                        );
                                    }
                                }
                            }
                            last_event = Instant::now();
                        }
                    }
                }
            })?;
        threads.push(thread);
        if let Err(error) = ready_rx
            .await
            .context("HTTP worker startup")
            .and_then(|r| r)
        {
            for worker in &startup_workers {
                let _ = worker.send(WorkerMessage::Stop);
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
    let mut timer_tasks: Vec<_> = (0..config.workers)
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
                for (index, worker) in idle_hub.workers.iter().enumerate() {
                    // At most one queued check per worker, even if guest code
                    // is busy for much longer than the maintenance interval.
                    if !idle_hub.worker_memory[index]
                        .idle_check_pending
                        .swap(true, Ordering::Relaxed)
                    {
                        let _ = worker.send(WorkerMessage::IdleMaintenance(None));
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
    let task = tokio::spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _=&mut shutdown_rx=>break,
                accepted=listener.accept()=>{
                    let Ok((stream,_))=accepted else {break;};let _=stream.set_nodelay(true);let hub=task_hub.clone();
                    connections.spawn(async move {let _=hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(super::read_window::ReadWindow(stream)),service_fn(move |request|handle(request,hub.clone()))).await;});
                }
                _=connections.join_next(),if !connections.is_empty()=>{}
            }
        }
        connections.abort_all();
        while connections.join_next().await.is_some() {}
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
    })
}
enum Worker {
    Wasm(Box<Session>),
    Native(super::reference::Native),
    #[cfg(feature = "http-quickjs")]
    QuickJs(super::reference::QuickJs),
}
impl Worker {
    fn memory_capacities(&self) -> (u64, u64) {
        match self {
            Self::Wasm(session) => session.memory_capacities(),
            _ => (0, 0),
        }
    }
    fn new(
        kind: EngineKind,
        module: Option<&wasmtime::Module>,
        source: &str,
        timeout: Duration,
        _stopping: Arc<AtomicBool>,
        _native_json: bool,
    ) -> Result<Self> {
        match kind {
            EngineKind::Wasm => Ok(Self::Wasm(Box::new(Session::with_timeout(
                module.unwrap(),
                timeout,
            )?))),
            EngineKind::Native => {
                let _ = source;
                Ok(Self::Native(super::reference::Native::default()))
            }
            #[cfg(feature = "http-quickjs")]
            EngineKind::QuickJs => Ok(Self::QuickJs(super::reference::QuickJs::new(
                source,
                timeout,
                _stopping,
                _native_json,
            )?)),
        }
    }
    fn dispatch(&mut self, p: &Packet) -> Result<Vec<Packet>> {
        match self {
            Self::Wasm(s) => s.dispatch(p),
            Self::Native(s) => s.dispatch(p),
            #[cfg(feature = "http-quickjs")]
            Self::QuickJs(s) => s.dispatch(p),
        }
    }
    fn metrics(&self) -> SessionMetrics {
        match self {
            Self::Wasm(s) => s.metrics.clone(),
            Self::Native(s) => s.metrics.clone(),
            #[cfg(feature = "http-quickjs")]
            Self::QuickJs(s) => s.metrics.clone(),
        }
    }
}
