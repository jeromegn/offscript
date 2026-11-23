//! Host-owned workers; no Store, GC reference or instance crosses threads.
use super::*;
use std::sync::Arc;
pub(super) mod visit;
pub use visit::{TierUpHistory, TierUpWake, enable_tier_up_checkpoints, take_cached_tier_ups};
mod workers;
pub use workers::{enable_background_tier_up_workers, poll_tier_up, finish_tier_up, settle_tier_up_compiles};
pub(crate) use workers::enable_from_env;

/// Opaque, realm-specific cancellation handle. A ticket is consumed at most once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TierUpTicket {
    store: u64,
    serial: u64,
}

/// Opt-in page-thread measurements, enabled by `enable_lazy_profiling`.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct TierUpTotals {
    pub requests: u64,
    pub enqueue_ms: f64,
    pub snapshot_ms: f64,
    pub install_ms: f64,
    pub installations: u64,
    pub mid_turn_installations: u64,
}

struct Pending {
    heat: u64,
    ticket: TierUpTicket,
    program: Arc<crate::lazy::Program>,
    base: u32,
    batches: Vec<u32>,
    dispatched: bool,
    /// The queue's crossing count when this batch opened, and its functions'
    /// source bytes: the coalescing window (`Window`).
    opened: u64,
    bytes: usize,
    opened_at: Option<std::time::Instant>,
    /// A batch a previous run compiled (`tier_up_cache`): load, do not wait.
    cached: bool,
}

/// One namespace's tier-up cache: its identity and the batches it lists.
struct CacheIndex {
    identity: Arc<crate::units::tier_up_cache::Identity>,
    entries: Vec<crate::units::tier_up_cache::Entry>,
    /// Program batch number to the entries that contain it.
    by_batch: std::collections::HashMap<u32, Vec<usize>>,
}

impl CacheIndex {
    fn new(identity: crate::units::tier_up_cache::Identity, engine: &wasmtime::Engine, program: &crate::lazy::Program) -> Self {
        let mut entries = identity.index(engine);
        entries.retain(|e| e.valid(program));
        let mut by_batch = std::collections::HashMap::<u32, Vec<usize>>::new();
        for (at, entry) in entries.iter().enumerate() {
            for &batch in &entry.batches { by_batch.entry(batch).or_default().push(at); }
        }
        Self { identity: Arc::new(identity), entries, by_batch }
    }
}

/// When an open batch is dispatched (docs/tier-up-batching.md). Requests that
/// become hot close together share one module, so the fixed per-module costs
/// (about 4.5 ms of frontend, 2 KB of helper Wasm and 0.4 ms of linking) are
/// paid once. A batch is dispatched once enough hot-entry crossings have
/// happened since it opened, once it holds `functions` functions or `bytes`
/// source bytes, or at the end of the turn; while every worker is busy it
/// keeps growing. With managed workers that run beside the guest the window
/// is `idle_crossings`, short: it gathers a burst of requests without
/// delaying an idle worker. Deterministic tier-up compiles at the next safe
/// point while the guest waits, so nothing coalesces behind a running
/// compile; there the window is `crossings`. A pending function crosses
/// once every 256 of its entries, so the first function of a batch runs at
/// most the window times 256 more interpreted entries. Counting crossings
/// rather than time keeps a deterministic run's batches reproducible.
/// `FERROSCRIPT_TIER_BATCH_WINDOW`, `_IDLE_WINDOW`, `_FUNCTIONS` and `_BYTES`
/// override the defaults (16, 2, 32, 32 KiB).
#[derive(Clone, Copy)]
struct Window {
    crossings: u64,
    idle_crossings: u64,
    functions: usize,
    bytes: usize,
}

impl Window {
    fn get() -> Self {
        static WINDOW: std::sync::OnceLock<Window> = std::sync::OnceLock::new();
        *WINDOW.get_or_init(|| {
            let read = |name: &str, default: usize| std::env::var(name).ok()
                .and_then(|value| value.parse::<usize>().ok()).unwrap_or(default);
            Window {
                crossings: read("FERROSCRIPT_TIER_BATCH_WINDOW", 16) as u64,
                idle_crossings: read("FERROSCRIPT_TIER_BATCH_IDLE_WINDOW", 2) as u64,
                functions: read("FERROSCRIPT_TIER_BATCH_FUNCTIONS", 32).max(1),
                bytes: read("FERROSCRIPT_TIER_BATCH_BYTES", 32 << 10).max(1),
            }
        })
    }
    fn full(&self, pending: &Pending) -> bool {
        pending.batches.len() >= self.functions || pending.bytes >= self.bytes
    }
    fn crossings(&self, queue: &Queue) -> u64 {
        if queue.deterministic { self.crossings } else { self.idle_crossings }
    }
    fn ready(&self, pending: &Pending, queue: &Queue) -> bool {
        pending.cached || self.full(pending) || queue.crossings.saturating_sub(pending.opened) >= self.crossings(queue)
    }
}

pub(super) struct Queue {
    manual: Option<Box<visit::Manual>>,
    limit: usize,
    serial: u64,
    /// Hot-entry crossings so far (new and pending functions alike).
    crossings: u64,
    /// Managed workers compile at the next safe point while the guest waits.
    deterministic: bool,
    acknowledge: wasmtime::Func,
    pending: Vec<Pending>,
    totals: TierUpTotals,
    workers: Option<Box<workers::Workers>>,
    /// Per namespace base, built at its first request; `None` without a cache.
    caches: std::collections::HashMap<u32, Option<CacheIndex>>,
    /// The canonical names linked before the first tier-up installation, and
    /// the names generation then. Later requests compile against these alone:
    /// names that earlier tier-up units registered get offsets that depend on
    /// installation order, so code embedding them could not be reused by a
    /// later run (`tier_up_cache`). A unit naming them carries its own copy,
    /// which linking resolves to the canonical one.
    stable_names: Option<(Arc<Vec<(u32, Vec<u8>)>>, u64)>,
}

impl Queue {
    pub(super) fn history(&self) -> Option<&TierUpHistory> {
        self.manual.as_ref().map(|manual| &manual.history)
    }
}

impl Queue {
    pub(super) fn checkpoints(&self) -> bool { self.manual.is_some() }
    pub(super) fn acknowledge(&self) -> wasmtime::Func { self.acknowledge } }

/// Immutable compiler inputs. Drop after compilation to release source/name pins.
pub struct TierUpRequest {
    opened_at: Option<std::time::Instant>,
    heat: u64,
    portable: bool,
    ticket: TierUpTicket,
    variant: Variant,
    options: crate::JavascriptOptions,
    request: crate::lazy::LazyRequest,
    ids: Vec<u32>,
    batches: Vec<u32>,
    cache: Option<Arc<crate::units::tier_up_cache::Identity>>,
    cached: bool,
}

/// Native code prepared on a worker, ready to install on the Store thread.
pub struct CompiledTierUp {
    ticket: TierUpTicket,
    unit: Arc<ScriptUnit>,
    module: wasmtime::Module,
    /// Loaded from the tier-up cache: its name dependencies are checked
    /// against the store before linking.
    cached: bool,
}

impl CompiledTierUp {
    pub fn ticket(&self) -> TierUpTicket { self.ticket }
}

impl TierUpRequest {
    /// Monotonic opening time when FERROSCRIPT_TIER_STATS is enabled.
    pub fn opened_at(&self) -> Option<std::time::Instant> { self.opened_at }

    pub fn ticket(&self) -> TierUpTicket {
        self.ticket
    }
    pub fn functions(&self) -> usize {
        self.ids.len()
    }

    /// Run on a worker. Both frontend and native compilation happen here.
    /// `native` can use the embedder's cache or isolated compiler; it must return
    /// a module of the supplied Engine, compiled with the requested full tier.
    pub fn compile(
        &self,
        engine: &wasmtime::Engine,
        native: impl FnOnce(&wasmtime::Engine, &[u8], bool) -> Result<wasmtime::Module>,
    ) -> Result<CompiledTierUp> {
        if let Some(hit) = self.load_cached(engine) { return Ok(hit); }
        let (unit, dependencies) = crate::units::on_compiler_thread(|| {
            self.frontend(&*crate::units::runtime_metadata(self.variant, self.options)?)
        })?;
        self.compile_native(unit, dependencies, engine, native)
    }

    fn full_tier(&self) -> bool { self.request.program.batch_full_tier(self.request.batch) }

    /// A previous run's batch: its relocatable unit and mapped native code.
    fn load_cached(&self, engine: &wasmtime::Engine) -> Option<CompiledTierUp> {
        let cache = self.cache.as_ref().filter(|_| self.cached)?;
        let param_digest = crate::param_feedback::hint_digest_snapshot(&self.request.param_feedback);
        let entry = crate::units::tier_up_cache::Entry { ids: self.ids.clone(), batches: self.batches.clone(), heat: self.heat, param_digest };
        let (unit, module) = cache.load(engine, &entry, self.full_tier(), param_digest)?;
        if tier_stats() {
            eprintln!("ferroscript-tier-up-cached: {}", serde_json::json!({
                "ticket": self.ticket.serial, "functions": self.ids.len(), "ids": self.ids,
                "wasm": unit.wasm.len(), "data": unit.data.len(), "text": module.text().len()}));
        }
        Some(CompiledTierUp { ticket: self.ticket, unit, module, cached: true })
    }

    fn frontend(&self, runtime: &crate::units::Runtime) -> Result<(crate::units::DynamicUnit, Vec<(u32, Vec<u8>)>)> {
        if self.portable {
            runtime.compile_visit_tier_up(&self.request, &self.ids)
        } else if self.cache.is_some() {
            runtime.compile_background_tier_up_tracked(&self.request, &self.ids)
        } else {
            Ok((runtime.compile_background_tier_up(&self.request, &self.ids)?, Vec::new()))
        }
    }

    fn compile_on_worker(
        &self,
        engine: &wasmtime::Engine,
        reclaim: Option<fn() -> bool>,
        native: impl FnOnce(&wasmtime::Engine, &[u8], bool) -> Result<wasmtime::Module>,
    ) -> Result<CompiledTierUp> {
        crate::load_timings::mark("tier worker start");
        if let Some(hit) = self.load_cached(engine) { return Ok(hit); }
        let stats = tier_stats();
        let started = stats.then(thread_cpu_ms);
        let (unit, dependencies) = {
            let runtime = crate::units::runtime_metadata(self.variant, self.options)?;
            if let Some(reclaim) = reclaim {
                runtime.release_preparation_memory(reclaim);
            }
            self.frontend(&runtime)
        }?;
        crate::load_timings::mark("tier frontend done");
        let frontend = started.map(|started| thread_cpu_ms() - started);
        let (wasm, data, names) = (unit.wasm.len(), unit.data.len(), unit.names.len());
        let compiled = self.compile_native(unit, dependencies, engine, native);
        crate::load_timings::mark("tier native done");
        if let (Some(started), Some(frontend), Ok(compiled)) = (started, frontend, &compiled) {
            eprintln!("ferroscript-tier-up-compile: {}", serde_json::json!({
                "ticket": self.ticket.serial, "functions": self.ids.len(), "ids": self.ids,
                "wasm": wasm, "data": data, "names": names, "text": compiled.module.text().len(),
                "frontend_ms": frontend, "native_ms": thread_cpu_ms() - started - frontend,
            }));
        }
        compiled
    }

    fn compile_native(
        &self, unit: crate::units::DynamicUnit, dependencies: Vec<(u32, Vec<u8>)>, engine: &wasmtime::Engine,
        native: impl FnOnce(&wasmtime::Engine, &[u8], bool) -> Result<wasmtime::Module>,
    ) -> Result<CompiledTierUp> {
        let module = native(engine, &unit.wasm, true)?;
        ensure!(wasmtime::Engine::same(module.engine(), engine), "tier-up compiler returned a module for a different Engine");
        let unit = Arc::new(ScriptUnit {
            cache_ownership: None,
            position_independent: true,
            wasm: unit.wasm,
            data: unit.data,
            names: unit.names,
            data_start: self.request.data_start,
            table_length: self.request.table_length as u32,
            names_digest: [0; 32],
            dependencies,
        });
        if let Some(cache) = &self.cache {
            let param_digest = crate::param_feedback::hint_digest_snapshot(&self.request.param_feedback);
            let entry = crate::units::tier_up_cache::Entry { heat: self.heat, ids: self.ids.clone(), batches: self.batches.clone(), param_digest };
            cache.store(&entry, self.full_tier(), param_digest, &unit, &module);
        }
        Ok(CompiledTierUp { ticket: self.ticket, module, unit, cached: false })
    }
}

/// `FERROSCRIPT_TIER_STATS=1`: one line per tier-up compile and install.
pub(super) fn tier_stats() -> bool {
    static STATS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STATS.get_or_init(|| std::env::var_os("FERROSCRIPT_TIER_STATS").is_some())
}

/// This thread's CPU time, for the per-batch statistics.
fn thread_cpu_ms() -> f64 {
    #[cfg(target_os = "linux")]
    {
        let time = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
        time.tv_sec as f64 * 1000. + time.tv_nsec as f64 / 1_000_000.
    }
    #[cfg(not(target_os = "linux"))]
    { 0. }
}

/// Opt in after `enable_dynamic`, before running page scripts. At most `limit`
/// batches (queued plus dispatched) are retained; 1..=256. Overflow keeps
/// interpreting and retries after another threshold's worth of entries.
pub fn enable_background_tier_up<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>,
    limit: usize,
) -> Result<()> {
    ensure!(
        (1..=256).contains(&limit),
        "background tier-up limit must be 1..=256"
    );
    let state = store
        .data()
        .ferroscript()
        .dynamic
        .as_ref()
        .context("enable_dynamic first")?;
    ensure!(
        state.background.is_none(),
        "background tier-up already enabled"
    );
    let runtime = state.runtime;
    // The asynchronous caller discards the protocol's funcref result. Reuse
    // a runtime handle instead of allocating and calling a second host thunk.
    let acknowledge = runtime
        .get_cached_func(&mut *store, export_key!("func/fs_lazy_compile"))
        .context("lazy compiler entry")?;
    set_global_i32(store, runtime, RuntimeGlobal::Tier0Background, 1)?;
    store
        .data_mut()
        .ferroscript_mut()
        .dynamic
        .as_mut()
        .unwrap()
        .background = Some(Queue {
        limit,
        serial: 0,
        crossings: 0,
        deterministic: false,
        caches: Default::default(),
        stable_names: None,
        acknowledge,
        pending: Vec::new(),
        totals: TierUpTotals::default(),
        workers: None,
        manual: None,
    });
    Ok(())
}

pub(super) fn enqueue<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>,
    runtime: wasmtime::Instance,
    memory: wasmtime::Memory,
    id: u32,
    base: u32,
    program: &Arc<crate::lazy::Program>,
    batch: u32,
    entered: std::time::Instant,
) -> Result<Option<wasmtime::Func>> {
    let state = caller.data().ferroscript().dynamic.as_ref().unwrap();
    if state.background.as_ref().is_some_and(|q| q.workers.is_some()) && !state.options.optimize_function_tables {
        return Ok(None);
    }
    if caller
        .data()
        .ferroscript()
        .dynamic
        .as_ref()
        .unwrap()
        .background
        .is_none()
    {
        return Ok(None);
    }
    let started = caller
        .data()
        .ferroscript()
        .lazy_profiles
        .is_some()
        .then_some(entered);
    let count = global_i32(caller, runtime, RuntimeGlobal::Tier0Count)? as u32;
    let directory = global_i32(caller, runtime, RuntimeGlobal::Tier0Directory)? as u32;
    if directory == 0 || id >= count {
        return Ok(None);
    }
    let record = read_u32(memory.data(&*caller), directory as usize + id as usize * 4)?;
    if record == 0 {
        return Ok(None);
    } // native lazy fallback must compile now
    // A completion installed at this host crossing may include this function.
    let threshold = read_u32(memory.data(&*caller), record as usize + 12)?;
    if threshold == 0 || threshold == u32::MAX {
        return Ok(Some(caller.data().ferroscript().dynamic.as_ref().unwrap()
            .background.as_ref().unwrap().acknowledge));
    }
    let heat = tier_stats().then(|| read_u32(memory.data(&*caller), record as usize + 8)).transpose()?;
    let replay = cached_batch(caller, memory, directory, base, program, batch)?;
    let state = caller
        .data_mut()
        .ferroscript_mut()
        .dynamic
        .as_mut()
        .unwrap();
    let store_id = state.id;
    let queue = state.background.as_mut().unwrap();
    let acknowledge = queue.acknowledge;
    queue.crossings += 1;
    let window = Window::get();
    let bytes: usize = program.batch(batch as usize).map_or(0, |ids| ids.iter()
        .filter_map(|id| program.function_span(id as usize)).map(|(start, end)| (end - start) as usize).sum());
    // Coalesce queued requests from one namespace, bounded by the batch limit.
    let total: usize = queue
        .pending
        .iter()
        .map(|pending| pending.batches.len())
        .sum();
    let duplicate = queue
        .pending
        .iter()
        .position(|pending| pending.base == base && pending.batches.contains(&batch));
    if duplicate.is_none() && tier_stats() {
        eprintln!("ferroscript-tier-hot: {}", serde_json::json!({
            "crossing":queue.crossings, "id":id-base, "batch":batch, "threshold":threshold,
            "heat":heat,
        }));
    }
    if let Some(index) = duplicate {
        queue.pending[index].heat = queue.pending[index].heat.saturating_add(256);
    } else if let Some(batches) = replay.filter(|batches| total + batches.len() <= queue.limit) {
        queue.serial += 1;
        queue.pending.push(Pending {
            heat: u64::from(threshold),
            ticket: TierUpTicket { store: store_id, serial: queue.serial },
            program: program.clone(),
            base,
            batches,
            dispatched: false,
            opened: queue.crossings,
            bytes: 0,
            opened_at: tier_stats().then_some(entered),
            cached: true,
        });
    } else if total < queue.limit {
        if let Some(pending) = queue
            .pending
            .iter_mut()
            .find(|pending| pending.base == base && !pending.cached && !pending.dispatched && !window.full(pending))
        {
            pending.heat = pending.heat.saturating_add(u64::from(threshold));
            pending.batches.push(batch);
            pending.bytes += bytes;
        } else {
            queue.serial += 1;
            queue.pending.push(Pending {
                heat: u64::from(threshold),
                ticket: TierUpTicket {
                    store: store_id,
                    serial: queue.serial,
                },
                program: program.clone(),
                base,
                batches: vec![batch],
                dispatched: false,
                opened: queue.crossings,
                bytes,
                opened_at: tier_stats().then_some(entered),
                cached: false,
            });
        }
    } else {
        // Do not keep an overflow list or cross the host on every hot entry.
        memory.write(&mut *caller, record as usize + 8, &0u32.to_le_bytes())?;
        return Ok(Some(acknowledge));
    }
    // Managed workers need another entry crossing to install mid-turn. Reuse
    // the heat counter: no new per-entry import or back-edge host crossing.
    // Manual between-turn dispatch retains the infinity fast path.
    let threshold = if queue.workers.is_some() || queue.manual.is_some() { 256 } else { u32::MAX };
    memory.write(&mut *caller, record as usize + 8, &0u32.to_le_bytes())?;
    memory.write(&mut *caller, record as usize + 12, &threshold.to_le_bytes())?;
    if let Some(started) = started {
        let totals = &mut caller
            .data_mut()
            .ferroscript_mut()
            .dynamic
            .as_mut()
            .unwrap()
            .background
            .as_mut()
            .unwrap()
            .totals;
        totals.requests += u64::from(duplicate.is_none());
        totals.enqueue_ms += started.elapsed().as_secs_f64() * 1e3;
    }
    if caller.data().ferroscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().manual.is_some() { visit::checkpoint(caller)?; }
    workers::dispatch(caller)?;
    Ok(Some(acknowledge))
}

/// The batches of a stored tier-up batch containing `batch`, if one exists
/// whose functions are all still cold: none installed, cancelled or pending.
/// The namespace's cache index is read once, at its first request.
fn cached_batch<T: crate::embedding::Host>(
    caller: &mut wasmtime::Caller<'_, T>,
    memory: wasmtime::Memory,
    directory: u32,
    base: u32,
    program: &Arc<crate::lazy::Program>,
    batch: u32,
) -> Result<Option<Vec<u32>>> {
    let known = caller.data().ferroscript().dynamic.as_ref().unwrap()
        .background.as_ref().unwrap().caches.contains_key(&base);
    if !known {
        let state = caller.data().ferroscript().dynamic.as_ref().unwrap();
        let dynamic = state.eval_key(base);
        let identity = if let Some(manual) = &state.background.as_ref().unwrap().manual {
                crate::units::tier_up_cache::Identity::for_visit(manual.history.clone(), caller.data().dynamic_disk_cache(), caller.engine(), state.variant, state.options, program, dynamic)
            } else if dynamic.is_none() && caller.data().dynamic_disk_cache() {
                crate::units::tier_up_cache::Identity::new(caller.engine(), state.variant, state.options, program, base)
            } else { None };
        let index = identity.map(|identity| CacheIndex::new(identity, caller.engine(), program));
        caller.data_mut().ferroscript_mut().dynamic.as_mut().unwrap()
            .background.as_mut().unwrap().caches.insert(base, index);
    }
    let queue = caller.data().ferroscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
    let Some(Some(index)) = queue.caches.get(&base) else { return Ok(None) };
    let Some(candidates) = index.by_batch.get(&batch) else { return Ok(None) };
    let data = memory.data(&*caller);
    let cold = |id: u32| -> Result<bool> {
        let record = read_u32(data, directory as usize + (base + id) as usize * 4)?;
        if record == 0 { return Ok(false); }
        let threshold = read_u32(data, record as usize + 12)?;
        Ok(threshold != 0 && threshold != u32::MAX)
    };
    // The newest stored batch first.
    'entries: for &at in candidates.iter().rev() {
        let entry = &index.entries[at];
        if entry.batches.iter().any(|b| queue.pending.iter().any(|p| p.base == base && p.batches.contains(b))) { continue; }
        for &id in &entry.ids {
            if !cold(id)? { continue 'entries; }
        }
        return Ok(Some(entry.batches.clone()));
    }
    Ok(None)
}

/// Drain queued batches, grouped by namespace into one frontend/native module.
/// Call between turns or from a manual checkpoint. Move requests to a bounded worker queue. Inputs
/// share immutable program/name storage and reserve no guest memory or tables.
pub fn take_tier_up_requests<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
) -> Result<Vec<TierUpRequest>> {
    take_tier_up_requests_limited(store, usize::MAX)
}

/// Snapshot at most as many batches as the host has compiler slots.
pub fn take_tier_up_requests_limited<T: crate::embedding::Host>(store: &mut impl wasmtime::AsContextMut<Data = T>, capacity: usize) -> Result<Vec<TierUpRequest>> {
    if capacity == 0 { return Ok(Vec::new()); }
    take_requests(store, capacity, true)
}

/// Whether a batch waiting in the coalescing window should be dispatched:
/// all of them when `finish`, otherwise those whose window has closed.
fn dispatchable(queue: &Queue, finish: bool) -> impl Fn(&Pending) -> bool + '_ {
    let window = Window::get();
    move |pending: &Pending| !pending.dispatched && (finish || window.ready(pending, queue))
}

fn take_requests<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, limit: usize, finish: bool,
) -> Result<Vec<TierUpRequest>> {
    let mut store = store.as_context_mut();
    let started = store
        .data()
        .ferroscript()
        .lazy_profiles
        .is_some()
        .then(std::time::Instant::now);
    let state = store
        .data()
        .ferroscript()
        .dynamic
        .as_ref()
        .context("dynamic state")?;
    let runtime = state.runtime;
    if !state
        .background
        .as_ref()
        .is_some_and(|q| q.pending.iter().any(dispatchable(q, finish)))
    {
        return Ok(Vec::new());
    }
    let memory = runtime
        .get_cached_memory(&mut store, export_key!("memory"))
        .context("runtime memory")?;
    let queue = store.data().ferroscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
    let stable = queue.manual.is_none().then(|| queue.stable_names.clone()).flatten();
    let (names, names_generation) = match stable {
        Some(stable) => stable,
        None => {
            let names = link_names(&mut store, runtime, memory)?;
            (names, store.data().ferroscript().dynamic.as_ref().unwrap().names_generation)
        }
    };
    let data_start = u32::try_from(memory.data_size(&store))?;
    let table_length = runtime
        .get_cached_table(&mut store, export_key!("table/fs_js_code_table"))
        .map_or(0, |t| t.size(&store) as usize);
    let directory = global_i32(&mut store, runtime, RuntimeGlobal::Tier0Directory)? as usize;
    let (data, host) = memory.data_and_store_mut(&mut store);
    let state = host.ferroscript_mut().dynamic.as_mut().unwrap();
    let mut requests = Vec::new();
    let queue = state.background.as_mut().unwrap();
    let mut ready: Vec<_> = queue.pending.iter().enumerate().filter(|(_, p)| dispatchable(queue, finish)(p)).map(|(at, _)| at).collect();
    if queue.manual.is_some() { ready.sort_by_key(|at| std::cmp::Reverse(queue.pending[*at].heat)); }
    let queue_caches = &queue.caches;
    for at in ready.into_iter().take(limit) {
        let pending = &mut queue.pending[at];
        let mut ids: Vec<u32> = pending
            .batches
            .iter()
            .flat_map(|batch| pending.program.batch(*batch as usize).unwrap().iter())
            .collect();
        // Distinct Scope-layout stubs can share one bytecode header/counter.
        // Install all those variants before releasing that shared header from
        // infinity; otherwise the next alias would fall back to a synchronous
        // lazy compile. Scan once per drain, never on a hot function entry.
        ids.sort_unstable();
        let headers: std::collections::HashSet<u32> = ids
            .iter()
            .map(|id| read_u32(data, directory + (pending.base + id) as usize * 4))
            .collect::<Result<_>>()?;
        let original = ids.len();
        for id in 0..pending.program.functions() as u32 {
            let header = read_u32(data, directory + (pending.base + id) as usize * 4)?;
            if header != 0
                && headers.contains(&header)
                && ids[..original].binary_search(&id).is_err()
            {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        if tier_stats() {
            let spans: Vec<_> = ids.iter().map(|id| pending.program.function_span(*id as usize)).collect();
            eprintln!("ferroscript-tier-dispatch: {}", serde_json::json!({
                "ticket":pending.ticket.serial, "opened":pending.opened, "crossing":queue.crossings,
                "base":pending.base, "ids":ids, "spans":spans, "cached":pending.cached, "finish":finish,
            }));
        }
        let call_feedback = crate::call_feedback::snapshot(data, directory, pending.base, &pending.program, &ids);
        let param_feedback = crate::param_feedback::snapshot(data, directory, pending.base, &ids);
        if let Some(manual) = &queue.manual {
            if !param_feedback.is_empty() {
                let mut by_script: std::collections::BTreeMap<u32, Vec<((u32, u32), Vec<crate::param_feedback::ParamKind>)>> =
                    std::collections::BTreeMap::new();
                for (&id, params) in &param_feedback {
                    if let Some(function) = pending.program.function(id as usize) {
                        by_script
                            .entry(function.candidate.script)
                            .or_default()
                            .push(((function.candidate.start, function.candidate.end), params.clone()));
                    }
                }
                for (script_index, entries) in by_script {
                    if let Some(script) = pending.program.scripts.get(script_index as usize) {
                        manual.history.record_param_feedback(
                            crate::param_feedback::source_hash(&script.text),
                            entries,
                        );
                    }
                }
            }
        }
        if crate::param_feedback::stats() && !param_feedback.is_empty() {
            let num_fns = param_feedback.values().filter(|p| p.iter().any(|k| k.is_number())).count();
            eprintln!(
                "ferroscript-param-feedback: base={} batch_ids={} recorded={} numeric_fns={}",
                pending.base,
                ids.len(),
                param_feedback.len(),
                num_fns,
            );
        }
        let installed = |target: &u32| {
            if *target >= 0x8000_0000 {return false;}
            let header = read_u32(data, directory + (pending.base + target) as usize * 4).unwrap_or(0);
            header != 0 && read_u32(data, header as usize + 12).ok() == Some(0)
        };
        let compiled_call_targets: std::collections::BTreeSet<u32> = call_feedback.values().flatten()
            .map(|site| site.target).filter(installed).collect();
        requests.push(TierUpRequest {
            ticket: pending.ticket,
            opened_at: pending.opened_at,
            heat: pending.heat,
            portable: queue.manual.is_some() && queue_caches.get(&pending.base).is_some_and(Option::is_some),
            variant: state.variant,
            options: state.options,
            ids,
            batches: pending.batches.clone(),
            cache: queue_caches.get(&pending.base).and_then(|index| index.as_ref()).map(|index| index.identity.clone()),
            cached: pending.cached,
            request: crate::lazy::LazyRequest {
                compiled_construct_targets: call_feedback.values().flatten().filter(|s| s.construct && crate::call_feedback::constructs()).map(|s| s.target).filter(installed).collect(),
                call_feedback,
                param_feedback,
                compiled_call_targets,
                id_base: pending.base,
                program: pending.program.clone(),
                batch: pending.batches[0],
                names: names.clone(),
                names_key: (state.id, names_generation),
                data_start,
                table_length,
            },
        });
        pending.dispatched = true;
    }
    // The memory/Host borrows above end before these Store-thread queries.
    // Resolve the already-published scalar proof once per distinct installed
    // target, never per JS call. Nothing rooted is attached to a request.
    let peek = runtime.get_cached_typed_func::<i32, i32>(&mut store, export_key!("func/fs_lazy_scalar_code")).ok();
    let construct_peek = requests.iter().any(|r| !r.request.compiled_construct_targets.is_empty())
        .then(|| runtime.get_cached_typed_func::<i32, i32>(&mut store, export_key!("func/fs_lazy_construct_scalar_code")).ok()).flatten();
    for request in &mut requests {
        let diagnostic = tier_stats();
        let installed = diagnostic.then(|| request.request.compiled_call_targets.clone());
        let base = request.request.id_base;
        let query_started = diagnostic.then(thread_cpu_ms);
        let mut queries = 0;
        let mut failures = 0;
        request.request.compiled_call_targets.retain(|target| {
            let Some(peek) = &peek else { return false };
            queries += 1;
            match peek.call(&mut store, (base + target) as i32) {
                Ok(code) => code >= 0,
                Err(_) => { failures += 1; false }
            }
        });
        request.request.compiled_construct_targets.retain(|target| {
            if request.request.compiled_call_targets.contains(target) { return false; }
            let Some(peek) = &construct_peek else { return false; };
            queries += 1;
            match peek.call(&mut store, (base + target) as i32) {
                Ok(code) => code >= 0,
                Err(_) => { failures += 1; false }
            }
        });
        let query_cpu = query_started.map(|start| thread_cpu_ms() - start);
        if let Some(installed) = installed {
            let mut counts = serde_json::Map::new();
            for key in ["sites", "arrows", "outside_batch", "already_compiled", "outside_arrow", "outside_uncompiled", "outside_no_scalar", "outside_scalar_ready", "outside_construct_ready"] {
                counts.insert(key.into(), serde_json::json!(0));
            }
            for site in request.request.call_feedback.values().flatten() {
                let target = &site.target;
                let arrow = request.request.program.function(*target as usize).is_some_and(|f| f.candidate.kind == jawsm::lazy::LazyKind::Arrow);
                let outside = request.ids.binary_search(target).is_err();
                let mut add = |key: &str| {
                    let value = counts.entry(key).or_insert(serde_json::json!(0));
                    *value = serde_json::json!(value.as_u64().unwrap() + 1);
                };
                add("sites");
                if arrow { add("arrows"); }
                if outside {
                    add("outside_batch");
                    if installed.contains(target) { add("already_compiled"); }
                    add(if arrow { "outside_arrow" } else if !installed.contains(target) { "outside_uncompiled" }
                        else if site.construct && request.request.compiled_construct_targets.contains(target) { "outside_construct_ready" }
                        else if !request.request.compiled_call_targets.contains(target) { "outside_no_scalar" } else { "outside_scalar_ready" });
                }
            }
            eprintln!("ferroscript-call-feedback: {}", serde_json::Value::Object(counts));
            eprintln!("ferroscript-call-entry-snapshot: {}", serde_json::json!({"queries": queries, "failures": failures, "cpu_ms": query_cpu}));
        }
    }
    if let Some(started) = started {
        store.data_mut().ferroscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap().totals.snapshot_ms +=
            started.elapsed().as_secs_f64() * 1e3;
    }
    Ok(requests)
}

pub fn take_tier_up_totals<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>,
) -> TierUpTotals {
    store
        .data_mut()
        .ferroscript_mut()
        .dynamic
        .as_mut()
        .and_then(|s| s.background.as_mut())
        .map(|q| std::mem::take(&mut q.totals))
        .unwrap_or_default()
}

/// Cancel an outstanding request (also after a worker error). It remains in
/// tier 0 for this realm, preventing error/retry storms. A late result is stale.
/// Dropping the Store cancels everything without waiting for worker threads.
pub fn cancel_tier_up<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    ticket: TierUpTicket,
) -> bool {
    let mut store = store.as_context_mut();
    let Some(state) = store.data_mut().ferroscript_mut().dynamic.as_mut() else {
        return false;
    };
    if state.id != ticket.store {
        return false;
    }
    let Some(queue) = &mut state.background else {
        return false;
    };
    let Some(index) = queue.pending.iter().position(|p| p.ticket == ticket) else {
        return false;
    };
    if let Some(manual) = &mut queue.manual { manual.cancel(ticket); }
    let pending = queue.pending.remove(index);
    let runtime = state.runtime;
    // Managed requests use a finite polling threshold. Cancellation must
    // suppress retries just as it does for manually dispatched requests.
    if let Ok(directory) = global_i32(&mut store, runtime, RuntimeGlobal::Tier0Directory) {
        if let Some(memory) = runtime.get_cached_memory(&mut store, export_key!("memory")) {
            for batch in &pending.batches {
                for id in pending.program.batch(*batch as usize).unwrap().iter() {
                    if let Ok(record) = read_u32(memory.data(&store), directory as usize + (pending.base + id) as usize * 4) {
                        if record != 0 { let _ = memory.write(&mut store, record as usize + 12, &u32::MAX.to_le_bytes()); }
                    }
                }
            }
        }
    }
    true
}

/// An immutable artifact cache is not an instantiated namespace owner. Cancel
/// ordinary namespaces with no live Function/frame; stale worker results already
/// return false from install. No guest callback is executed.
pub(super) fn retire_namespaces<T:crate::embedding::Host>(store:&mut impl wasmtime::AsContextMut<Data=T>,dead:&std::collections::HashSet<u32>) {
    if dead.is_empty(){return;}
    let tickets:Vec<_>=store.as_context().data().ferroscript().dynamic.as_ref().and_then(|s|s.background.as_ref())
        .map(|q|q.pending.iter().filter(|p|dead.contains(&p.base)).map(|p|p.ticket).collect()).unwrap_or_default();
    for ticket in tickets {cancel_tier_up(store,ticket);}
    if let Some(queue)=store.as_context_mut().data_mut().ferroscript_mut().dynamic.as_mut().and_then(|s|s.background.as_mut()) {
        queue.caches.retain(|base,_|!dead.contains(base));
    }
}

/// Install at a host safe point on the Store's owning thread. Returns false for
/// cancelled, already installed or foreign-realm tickets without touching Wasm.
/// A linking/trap error requires discarding the realm, as for dynamic linking.
pub fn install_tier_up<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    compiled: CompiledTierUp,
) -> Result<bool> {
    let mut store = store.as_context_mut();
    let started = store
        .data()
        .ferroscript()
        .lazy_profiles
        .is_some()
        .then(std::time::Instant::now);
    let state = store
        .data()
        .ferroscript()
        .dynamic
        .as_ref()
        .context("dynamic state")?;
    if state.id != compiled.ticket.store {
        return Ok(false);
    }
    let Some(pending) = state
        .background
        .as_ref()
        .and_then(|q| q.pending.iter().find(|p| p.ticket == compiled.ticket))
    else {
        return Ok(false);
    };
    ensure!(pending.dispatched, "tier-up was not dispatched");
    let runtime = state.runtime;
    let base = pending.base;
    let opened_at = pending.opened_at;
    if !state.options.optimize_function_tables {
        ensure!(global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top)? == 0,
            "unindexed tier-up installs between guest turns");
    }
    // Like synchronous lazy compilation, this only publishes future entries.
    // Active tier-0 register windows and suspended continuations are untouched.
    if compiled.cached {
        // A stored batch may embed canonical-name offsets this store assigned
        // differently: compile it afresh instead (the functions keep polling).
        let memory = runtime.get_cached_memory(&mut store, export_key!("memory")).context("runtime memory")?;
        let dependencies = compiled.unit.dependencies.iter().map(|(offset, text)| (*offset, text.as_slice()));
        if !validate_native_names(&mut store, runtime, memory, std::iter::empty(), dependencies)? {
            let queue = store.data_mut().ferroscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap();
            let crossings = queue.crossings;
            let window = Window::get().crossings(queue);
            if let Some(pending) = queue.pending.iter_mut().find(|p| p.ticket == compiled.ticket) {
                pending.cached = false;
                pending.dispatched = false;
                pending.opened = crossings.saturating_sub(window);
            }
            if tier_stats() { eprintln!("ferroscript-tier-up-cached: {{\"ticket\":{},\"stale\":true}}", compiled.ticket.serial); }
            return Ok(false);
        }
    }
    if store.data().ferroscript().dynamic.as_ref().unwrap().background.as_ref().is_some_and(|q| q.manual.is_none() && q.stable_names.is_none()) {
        let memory = runtime.get_cached_memory(&mut store, export_key!("memory")).context("runtime memory")?;
        let names = link_names(&mut store, runtime, memory)?;
        let state = store.data_mut().ferroscript_mut().dynamic.as_mut().unwrap();
        let generation = state.names_generation;
        state.background.as_mut().unwrap().stable_names = Some((names, generation));
    }
    let stats = tier_stats().then(thread_cpu_ms);
    let entry = link_tier_up_unit(&mut store, &compiled.unit, &compiled.module, base)?;
    let linked = stats.map(|started| thread_cpu_ms() - started);
    let strict = global_i32(&mut store, runtime, RuntimeGlobal::StrictMode)?;
    let result = entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]);
    set_global_i32(&mut store, runtime, RuntimeGlobal::StrictMode, strict as u32)?;
    result.map_err(|e| anyhow::anyhow!("{e:#}"))?;
    if let (Some(started), Some(linked)) = (stats, linked) {
        let generated = store.data().ferroscript().dynamic.as_ref().unwrap().eval_key(base).is_some();
        eprintln!("ferroscript-tier-up-install: {}", serde_json::json!({
            "ticket": compiled.ticket.serial, "base": base, "generated": generated, "link_ms": linked, "run_ms": thread_cpu_ms() - started - linked,
            "data": compiled.unit.data.len(), "names": compiled.unit.names.len(),
            "since_open_ms": opened_at.map_or(0., |at| at.elapsed().as_secs_f64() * 1e3), "cached": compiled.cached,
        }));
    }
    let state = store.data_mut().ferroscript_mut().dynamic.as_mut().unwrap();
    let queue = state.background.as_mut().unwrap();
    let at = queue
        .pending
        .iter()
        .position(|p| p.ticket == compiled.ticket)
        .unwrap();
    let pending = queue.pending.remove(at);
    let memory = runtime
        .get_cached_memory(&mut store, export_key!("memory"))
        .context("runtime memory")?;
    // Every body in a coalesced batch is now installed, including siblings that
    // have not crossed their threshold. Old active/suspended frames stay tier 0.
    let directory = global_i32(&mut store, runtime, RuntimeGlobal::Tier0Directory)? as usize;
    for batch in &pending.batches {
        for id in pending.program.batch(*batch as usize).unwrap().iter() {
            let record = read_u32(
                memory.data(&store),
                directory + (pending.base + id) as usize * 4,
            )?;
            if record != 0 {
                if read_u32(memory.data(&store), record as usize + 20)? & crate::tier0::deferred::FLAG != 0 {
                    // A prewarmed closure can enter its native body on its very
                    // first call. Leave any sibling's deferred header intact.
                    memory.write(&mut store, directory + (pending.base + id) as usize * 4, &0u32.to_le_bytes())?;
                } else {
                    memory.write(&mut store, record as usize + 12, &0u32.to_le_bytes())?;
                }
            }
        }
        store.data_mut().ferroscript_mut().record_linked_lazy_batch(
            pending.base,
            *batch,
            pending.program.batches(),
        );
    }
    if let Some(started) = started {
        let mid_turn = global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top)? != 0;
        let totals = &mut store
            .data_mut()
            .ferroscript_mut()
            .dynamic
            .as_mut()
            .unwrap()
            .background
            .as_mut()
            .unwrap()
            .totals;
        totals.install_ms += started.elapsed().as_secs_f64() * 1e3;
        totals.installations += 1;
        totals.mid_turn_installations += u64::from(mid_turn);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::testing;

    fn turn(store: &mut wasmtime::Store<crate::host::Host>, source: &str) {
        let unit = compile_script_unit(store, source).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.wasm).unwrap();
        let entry = link_script_unit(store, &unit, &module).unwrap();
        entry
            .call(&mut *store, &[], &mut [wasmtime::Val::AnyRef(None)])
            .unwrap();
    }

    fn setup(
        options: crate::JavascriptOptions,
        limit: usize,
    ) -> (wasmtime::Store<crate::host::Host>, wasmtime::Instance) {
        let (mut store, runtime) = setup_base(options);
        enable_background_tier_up(&mut store, limit).unwrap();
        (store, runtime)
    }

    fn setup_base(options: crate::JavascriptOptions) -> (wasmtime::Store<crate::host::Host>, wasmtime::Instance) {
        let source = concat!(
            "var __bgHarness = true;\n",
            include_str!("../../tests/js/tier0-background.js")
        );
        let artifact = crate::units::on_compiler_thread(|| {
            crate::units::runtime(Variant::Script, options)?.compile_lazy_program(
                &[source, "__fsDrain();"],
                &crate::lazy::LazyOptions {
                    tier_threshold: Some(2),
                    batch_bytes: 1,
                    ..Default::default()
                },
            )
        })
        .unwrap();
        let (mut store, runtime, result) = testing::start(options, &artifact.wasm, true);
        assert_eq!(result.unwrap(), 0);
        (store, runtime)
    }

    #[test]
    fn managed_workers_install_midturn_and_start_lazily() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static RECLAIMS: AtomicUsize = AtomicUsize::new(0);
        for (mode, deterministic) in [true, false].into_iter().enumerate() {
            let (mut store, runtime) = setup_base(Default::default());
            store.data_mut().embedded.enable_lazy_profiling(true);
            let compiles = Arc::new(AtomicUsize::new(0));
            let count = compiles.clone();
            enable_background_tier_up_workers(&mut store, 64, if deterministic { 1 } else { 2 }, deterministic,
                move |engine, wasm, full| {
                    assert!(full);
                    assert_eq!(rayon::current_num_threads(), if deterministic { 1 } else { 2 },
                        "native compilation must use the managed worker budget");
                    count.fetch_add(1, Ordering::Relaxed);
                    crate::units::script_module(engine, wasm, full)
                }).unwrap();
            store.data_mut().ferroscript_mut().dynamic.as_mut().unwrap()
                .background.as_mut().unwrap().workers.as_mut().unwrap().reclaim = Some(|| {
                    assert!(std::thread::current().name().unwrap().starts_with("ferroscript-tier-"));
                    RECLAIMS.fetch_add(1, Ordering::Relaxed);
                    true
                });
            turn(&mut store, "print('cold');");
            assert_eq!(compiles.load(Ordering::Relaxed), 0, "tiny scripts start no worker/compiler");
            assert_eq!(RECLAIMS.load(Ordering::Relaxed), mode, "cold entries do not reclaim");
            assert!(!store.data().ferroscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().workers.as_ref().unwrap().started());
            let policy = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
            let unit = crate::embedding::compile_lazy_script_unit(&mut store,
                include_str!("../../tests/js/tier0-midturn.js"), 1, &policy).unwrap();
            let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
            let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
            entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            // The script must install before returning, without a turn drain.
            let totals = take_tier_up_totals(&mut store);
            if deterministic { assert!(totals.mid_turn_installations > 0, "{totals:?}"); }
            finish_tier_up(&mut store).unwrap();
            assert_eq!(RECLAIMS.load(Ordering::Relaxed), mode + 1, "reclaim once on the worker's first native view");
            turn(&mut store, "__fsDrain();");
            assert!(take_tier_up_requests(&mut store).unwrap().is_empty());
            assert!(store.data().ferroscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().pending.is_empty());
            assert_eq!(global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top).unwrap(), 0);
            assert_eq!(store.data().stdout, b"cold\nmid-turn tier-up ok\n");
        }
    }

    #[test]
    fn manual_completion_is_seen_from_unrelated_interpreted_entries() {
        let (mut store, runtime) = setup(Default::default(), 16);
        let queue = Arc::new(std::sync::Mutex::new(Vec::new()));
        let results = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = Arc::new(std::sync::Mutex::new(None));
        let requests = queue.clone();
        let completions = results.clone();
        let observed = seen.clone();
        let entries = runtime.get_global(&mut store, "global/fs_tier0_entries").unwrap();
        let wake = enable_tier_up_checkpoints(&mut store, TierUpHistory::default(), move |mut store| {
            let ready = std::mem::take(&mut *completions.lock().unwrap());
            for compiled in ready {
                assert!(global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top)? > 0);
                assert!(install_tier_up(&mut store, compiled)?);
                *observed.lock().unwrap() = entries.get(&mut store).i32();
            }
            let batch = take_tier_up_requests(&mut store)?;
            requests.lock().unwrap().extend(batch);
            Ok(())
        }).unwrap();
        let mut link = |source, threshold| {
            let options = crate::lazy::LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
            let unit = compile_lazy_script_unit(&mut store, source, 0, &options).unwrap();
            let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
            link_lazy_script_unit(&mut store, &unit, &module).unwrap()
        };
        let first = link(
            "function pendingVisit(n){return n+1} for(let i=0;i<32;i++)pendingVisit(i);", 2
        );
        // Only infinite-threshold entries occur between waking the Store and
        // the last call. A recross of the hot function cannot deliver this result.
        let second = link(
            "function unrelatedVisit(n){return n} function visitTurn(){let n=0; for(let i=0;i<700;i++)n+=unrelatedVisit(1); return pendingVisit(n)} console.log(visitTurn());",
            u32::MAX
        );
        let mut out = [wasmtime::Val::AnyRef(None)];
        first.call(&mut store, &[], &mut out).unwrap();
        let jobs = std::mem::take(&mut *queue.lock().unwrap());
        assert!(!jobs.is_empty());
        for job in jobs {
            let compiled = job.compile(testing::engine(), crate::units::script_module).unwrap();
            results.lock().unwrap().push(compiled);
        }
        let before = entries.get(&mut store).i32().unwrap();
        wake.notify();
        second.call(&mut store, &[], &mut out).unwrap();
        let observed = seen.lock().unwrap().expect("owner hook installed during the turn");
        assert!((1..=256).contains(&(observed - before)));
        assert!(store.data().stdout.ends_with(b"701\n"));
    }

    #[test]
    fn completed_after_cancel_replays_before_entry_in_another_namespace() {
        let directory = cache_directory("visit");
        crate::units::tier_up_cache::TEST_STORE.with(|cache| *cache.borrow_mut() = Some((directory.clone(), "visit".into())));
        let history = TierUpHistory::default();
        let (mut store, rt) = setup(Default::default(), 64);
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let queued = requests.clone();
        let wake = enable_tier_up_checkpoints(&mut store, history.clone(), move |mut store| {
            for result in take_cached_tier_ups(&mut store, usize::MAX) { assert!(install_tier_up(&mut store, result)?); }
            queued.lock().unwrap().extend(take_tier_up_requests_limited(&mut store, 8)?);
            Ok(())
        }).unwrap();
        let source = include_str!("../../tests/js/tier0-visit.js");
        let options = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
        let snapshot = LazyScriptSnapshot::independent(Variant::Script, Default::default(), source.into(), 0, options);
        let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
        let entry = link_lazy_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        let first = std::mem::take(&mut *requests.lock().unwrap());
        assert!(!first.is_empty(), "request hook during script");
        let mut hot = Vec::new();
        for request in first {
            hot.extend_from_slice(&request.ids);
            assert!(cancel_tier_up(&mut store, request.ticket()));
            let result = request.compile(testing::engine(), crate::units::script_module).unwrap();
            wake.notify();
            assert!(!install_tier_up(&mut store, result).unwrap());
        }
        assert!(history.usage().1 > 0);
        for _ in 0..2 {
            let entry = link_lazy_script_unit(&mut store, &unit, &module).unwrap();
            let base = store.data().ferroscript().dynamic.as_ref().unwrap().lazy_scripts.last().unwrap().base;
            let dir = global_i32(&mut store, rt, RuntimeGlobal::Tier0Directory).unwrap() as usize;
            let memory = rt.get_memory(&mut store, "memory").unwrap();
            for &id in &hot {
                let header = read_u32(memory.data(&store), dir + (base + id) as usize * 4).unwrap() as usize;
                assert!(header == 0 || read_u32(memory.data(&store), header + 12).unwrap() == 0, "id {id} still cold before entry");
            }
            entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            assert!(requests.lock().unwrap().is_empty(), "replay needed another compile");
        }
        assert_eq!(store.data().stdout, b"visit ok\nvisit ok\nvisit ok\n");

        // Discard the process history. The same link records must be offered
        // from disk even though their first worker tickets were cancelled.
        let (mut next, _) = setup(Default::default(), 64);
        let restored = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = restored.clone();
        enable_tier_up_checkpoints(&mut next, TierUpHistory::default(), move |mut store| {
            for result in take_cached_tier_ups(&mut store, usize::MAX) {
                assert!(install_tier_up(&mut store, result)?);
                count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            Ok(())
        }).unwrap();
        let entry = link_lazy_script_unit(&mut next, &unit, &module).unwrap();
        assert_eq!(restored.load(std::sync::atomic::Ordering::Relaxed), history.usage().1);
        entry.call(&mut next, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        assert!(take_tier_up_requests(&mut next).unwrap().is_empty());
        crate::units::tier_up_cache::TEST_STORE.with(|cache| *cache.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn replay_generated_with_in_a_new_namespace() {
        // Keep both old closures callable, so a mistaken absolute function id
        // or a write into a previous namespace is visible on either side.
        let (mut store, _) = setup(Default::default(), 64);
        let state = store.data_mut().ferroscript_mut().dynamic.as_mut().unwrap();
        state.eval_threshold = std::num::NonZeroU32::new(3);
        let history = TierUpHistory::default();
        let offers = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = offers.clone();
        enable_tier_up_checkpoints(&mut store, history, move |mut store| {
            for result in take_cached_tier_ups(&mut store, 64) {
                let state = store.data().ferroscript().dynamic.as_ref().unwrap();
                let base = state
                    .background
                    .as_ref()
                    .unwrap()
                    .pending
                    .iter()
                    .find(|p| p.ticket == result.ticket())
                    .unwrap()
                    .base;
                assert!(state.eval_key(base).is_some());
                assert!(install_tier_up(&mut store, result)?);
                seen.lock().unwrap().push(base);
            }
            for job in take_tier_up_requests(&mut store)? {
                let result = job.compile(testing::engine(), crate::units::script_module)?;
                assert!(install_tier_up(&mut store, result)?);
            }
            Ok(())
        })
        .unwrap();
        turn(
            &mut store,
            r#"try {
                var reading = "with (obj || {}) { return completed + ':' + outerName + ':' + typeof absentName; }";
                var other = "with (obj || {}) { return prefix + ':' + completed; }";
                var outerName = 42;
                var first = Function('obj', reading), second = Function('prefix', 'obj', other);
                for (var i=0; i<400; i++) {
                    if(first({completed:false}) !== 'false:42:undefined' || second('old',{completed:true}) !== 'old:true') throw Error('training');
                }
            } catch (e) { print("visit failed", i, String(e)); }"#,
        );
        assert!(
            store.data().stdout.is_empty(),
            "{}",
            String::from_utf8_lossy(&store.data().stdout)
        );
        // Simulate a reuse-map miss without retiring the live original code.
        // The production linker must allocate fresh bases for both programs.
        let state = store.data_mut().ferroscript_mut().dynamic.as_mut().unwrap();
        let old: Vec<_> = state
            .lazy_scripts
            .iter()
            .filter(|s| s.dynamic_key.is_some())
            .map(|s| s.base)
            .collect();
        assert_eq!(old.len(), 2);
        state.linked.clear();
        turn(
            &mut store,
            r#"try {
                var alsoSecond = Function('prefix', 'obj', other), alsoFirst = Function('obj', reading);
                var attrs = Object.create({completed:true});
                attrs.outerName = 23;
                for (var i=0; i<100; i++) {
                    if(alsoFirst(attrs) !== 'true:23:undefined' || first(attrs) !== alsoFirst(attrs) ||
                       second('old',attrs) !== 'old:true' || alsoSecond('new',attrs) !== 'new:true') throw Error('replayed body');
                }
                attrs[Symbol.unscopables] = {outerName:true};
                if(alsoFirst(attrs) !== 'true:42:undefined') throw Error('unscopables');
                delete Object.getPrototypeOf(attrs).completed;
                try { alsoFirst(attrs); throw Error('missing name returned'); }
                catch(e) { if (!(e instanceof ReferenceError)) throw e; }
            } catch (e) { print("visit failed", i, String(e)); }"#,
        );
        assert!(
            store.data().stdout.is_empty(),
            "{}",
            String::from_utf8_lossy(&store.data().stdout)
        );
        let offers = offers.lock().unwrap();
        assert_eq!(
            offers.len(),
            2,
            "both generated programs must replay before first call"
        );
        assert!(offers[0] < offers[1] && old[1] < offers[0]);
    }

    /// Run `source` as a linked script with deterministic managed tier-up at
    /// threshold 2, its tier-up cache in `directory` under build tag `build`
    /// (none when `None`). Returns its output and the native compilations.
    fn run_cached(source: &str, cache: Option<(&std::path::Path, &str)>) -> (String, usize) {
        run_cached_profile(source, cache, None)
    }

    fn run_cached_profile(source: &str, cache: Option<(&std::path::Path, &str)>, prelude: Option<&str>) -> (String, usize) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        crate::units::tier_up_cache::TEST_STORE.with(|test| *test.borrow_mut() = cache.map(|(directory, build)| (directory.to_path_buf(), build.to_string())));
        let (mut store, _) = setup_base(Default::default());
        if let Some(prelude) = prelude { turn(&mut store, prelude); }
        let compiles = Arc::new(AtomicUsize::new(0));
        let count = compiles.clone();
        enable_background_tier_up_workers(&mut store, 64, 1, true, move |engine, wasm, full| {
            count.fetch_add(1, Ordering::Relaxed);
            crate::units::script_module(engine, wasm, full)
        }).unwrap();
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
        let unit = crate::embedding::compile_lazy_script_unit(&mut store, source, 1, &policy).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
        let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        finish_tier_up(&mut store).unwrap();
        crate::units::tier_up_cache::TEST_STORE.with(|test| *test.borrow_mut() = None);
        (String::from_utf8(store.data().stdout.clone()).unwrap(), compiles.load(Ordering::Relaxed))
    }

    fn cache_directory(name: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!("ferroscript-tier-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        directory
    }

    const CACHED: &str = "function twice(x) { return x * 2; }
        function sum(list) { var total = 0; for (var i = 0; i < list.length; i++) total += twice(list[i]); return total; }
        var result = 0;
        for (var round = 0; round < 50; round++) result += sum([1, 2, 3]);
        print('sum ' + result);";

    #[test]
    fn tier_up_cache_replays_batches_and_misses_when_anything_changes() {
        let directory = cache_directory("replay");
        let cache = Some((directory.as_path(), "build-a"));
        let (expected, uncached) = run_cached(CACHED, None);
        assert_eq!(expected, "sum 600\n");
        let (first, compiled) = run_cached(CACHED, cache);
        assert_eq!((first.as_str(), compiled), (expected.as_str(), uncached), "a cold cache compiles as before");
        let (second, recompiled) = run_cached(CACHED, cache);
        assert_eq!(second, expected);
        assert!(recompiled < compiled, "the second run loads its batches: {recompiled} of {compiled} compiled");
        // Text changed elsewhere, in a function of the batch, and another
        // build: each is another program or build, never a stale hit.
        let elsewhere = format!("var unrelated = 1;\n{CACHED}");
        let changed = CACHED.replace("x * 2", "x * 3");
        for (source, output, build) in [(elsewhere.as_str(), "sum 600\n", "build-a"), (changed.as_str(), "sum 900\n", "build-a"), (CACHED, "sum 600\n", "build-b")] {
            let (fresh, _) = run_cached(source, None);
            assert_eq!(fresh, output);
            let (warm, compiles) = run_cached(source, Some((directory.as_path(), build)));
            assert_eq!(warm, output, "{source}");
            assert_eq!(compiles, uncached, "a different program or build reuses nothing");
        }
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn call_feedback_uses_source_sites_and_emits_a_guard_without_roots() {
        let (mut store, _) = setup(Default::default(), 64);
        let source = "function feedbackTarget(x) { return x + 1; }
function feedbackCaller(f, x) { var unicode = 'é😀'; return f(x); }
class FeedbackCtor { constructor(x) { this.value = feedbackTarget(x); } }
for (var i = 0; i < 30; i++) { feedbackCaller(feedbackTarget, i); new FeedbackCtor(i); }";
        // Round 2 leaves external, not-yet-installed targets generic. Keep the
        // recorded callee in this batch so feedback can select a direct guard.
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 4096, ..Default::default() };
        let unit = crate::embedding::compile_lazy_script_unit(&mut store, source, 1, &policy).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
        let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        let requests = take_tier_up_requests(&mut store).unwrap();
        let request = requests.iter().find(|r| !r.request.call_feedback.is_empty()).expect("monomorphic call snapshot");
        let caller_start = source.find("function feedbackCaller").unwrap() as u32;
        let caller = (0..request.request.program.functions()).find(|&id| request.request.program.function(id).unwrap().candidate.start == caller_start).unwrap() as u32;
        let target = (0..request.request.program.functions()).find(|&id| request.request.program.function(id).unwrap().candidate.start == 0).unwrap() as u32;
        assert!(request.ids.contains(&caller) && request.ids.contains(&target), "guard target must be in the caller's batch");
        let offset = source.find("f(x);").unwrap() as u32 - caller_start;
        assert_eq!(request.request.call_feedback[&caller], [crate::call_feedback::Site { offset, target, construct: false }]);
        let ctor = (0..request.request.program.functions()).find(|&id| request.request.program.function(id).unwrap().candidate.kind == jawsm::lazy::LazyKind::BaseConstructor).unwrap() as u32;
        let native_start = request.request.program.function(ctor as usize).unwrap().candidate.start;
        let ctor_offset = source.find("feedbackTarget(x);").unwrap() as u32 - native_start;
        assert_eq!(request.request.call_feedback[&ctor], [crate::call_feedback::Site { offset: ctor_offset, target, construct: false }], "constructor feedback uses its native source anchor");
        // Neither queued request nor snapshot can pin the called Function.
        // Force a moving collection before the worker consumes the snapshot.
        turn(&mut store, "feedbackTarget = function replacement(x) { return x - 1; };");
        store.gc(None).unwrap();
        let mut saw_guard = false;
        for request in requests {
            let compiled = request.compile(testing::engine(), |engine, wasm, full| {
                // Feedback already proves a non-arrow target; round 2 uses the
                // direct guard without the static method guard's receiver check.
                let wat = wasmprinter::print_bytes(wasm)?;
                saw_guard |= wat.split("\n  (func ").any(|body|
                    body.lines().next().is_some_and(|name| name.contains("feedbackCaller"))
                        && (body.contains("call $fs_local_direct_target")
                            || body.contains("call $fs_local_direct_agnostic_target")));
                crate::units::script_module(engine, wasm, full)
            }).unwrap();
            assert!(install_tier_up(&mut store, compiled).unwrap());
        }
        assert!(saw_guard, "feedback must reach an emitted guard, independently of a binding name");
        turn(&mut store, "if (feedbackCaller(feedbackTarget, 9) !== 8) throw new Error('guard after GC'); print('feedback ok');");
        assert_eq!(store.data().stdout, b"feedback ok\n");
    }

    #[test]
    fn tier_up_cache_guards_a_different_call_profile_in_the_same_program() {
        let directory = cache_directory("call-profile");
        let cache = Some((directory.as_path(), "build-a"));
        let source = "function profilePlus(x) { return x + 1; }
            function profileMinus(x) { return x - 1; }
            function profileCall(o, x) { var unicode = 'é😀'; return o.pick(x); }
            var holder = { pick: profileChoice ? profilePlus : profileMinus }, total = 0;
            for (var i = 0; i < 10000; i++) {
                if (profilePlus(i) !== i + 1 || profileMinus(i) !== i - 1) throw new Error('warm targets');
                total += profileCall(holder, i);
            }
            print(total);";
        let (first, cold) = run_cached_profile(source, cache, Some("var profileChoice = true;"));
        assert_eq!(first, "50005000\n");
        let (second, warm) = run_cached_profile(source, cache, Some("var profileChoice = false;"));
        assert_eq!(second, "49985000\n", "a cached guard tests the live callee");
        assert!(warm < cold, "the changed profile must actually load cached batches: {warm}/{cold}");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn tier_up_cache_keeps_parent_layouts_and_shared_function_text_apart() {
        let directory = cache_directory("layouts");
        let cache = Some((directory.as_path(), "build-a"));
        // The same inner function text over parents laid out differently, and
        // the same function text in two scripts with different surroundings.
        let layout = |first: &str, second: &str| format!("function outer(p) {{ var {first} = p, {second} = p * 10; return function inner() {{ return a - b; }}; }}
            var total = 0; for (var i = 0; i < 40; i++) total += outer(i)(); print('layout ' + total);");
        let shared = |prefix: &str| format!("{prefix} function scale(v) {{ return v * factor; }}
            var t = 0; for (var i = 0; i < 40; i++) t += scale(i); print('shared ' + t);");
        let sources = [layout("a", "b"), layout("b", "a"), shared("var factor = 2;"), shared("var factor = 3, other = [factor];")];
        for source in &sources {
            let (expected, _) = run_cached(source, None);
            for _ in 0..2 {
                assert_eq!(run_cached(source, cache).0, expected, "{source}");
            }
        }
        for source in sources.iter().rev() {
            assert_eq!(run_cached(source, cache).0, run_cached(source, None).0, "{source}");
        }
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn managed_worker_failure_cancels_without_retry() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (mut store, _) = setup_base(Default::default());
        let attempts = Arc::new(AtomicUsize::new(0));
        let count = attempts.clone();
        enable_background_tier_up_workers(&mut store, 1, 1, true,
            move |_, _, _| { count.fetch_add(1, Ordering::Relaxed); anyhow::bail!("test worker error") }).unwrap();
        turn(&mut store, "for (var j=0;j<2000;j++) bgPendingOnly(j);");
        finish_tier_up(&mut store).unwrap();
        assert!(take_tier_up_requests(&mut store).unwrap().is_empty());
        assert_eq!(attempts.load(Ordering::Relaxed), 1, "the in-progress crossing must not requeue a cancelled ticket");
        assert!(store.data().ferroscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().pending.is_empty());
        turn(&mut store, "for (var j=0;j<2000;j++) bgPendingOnly(j); print('cancelled');");
        assert!(take_tier_up_requests(&mut store).unwrap().is_empty());
        assert_eq!(store.data().stdout, b"cancelled\n");
    }

    #[test]
    fn managed_unindexed_uses_synchronous_fallback() {
        let (mut store, runtime) = setup_base(crate::JavascriptOptions::UNOPTIMIZED);
        enable_background_tier_up_workers(&mut store, 64, 2, true,
            |_, _, _| anyhow::bail!("unindexed native compile must stay synchronous")).unwrap();
        turn(&mut store, "for (var j=0;j<2000;j++) bgPendingOnly(j); print(bgPendingOnly(21));");
        finish_tier_up(&mut store).unwrap();
        assert_eq!(global_i32(&mut store, runtime, RuntimeGlobal::Tier0Background).unwrap(), 0);
        let queue = store.data().ferroscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
        assert!(!queue.workers.as_ref().unwrap().started());
        assert!(queue.pending.is_empty());
        assert_eq!(store.data().stdout, b"42\n");
    }

    #[test]
    fn eval_namespace_promotes_through_existing_background_queue() {
        let (mut store, runtime) = setup(crate::JavascriptOptions::default(), 64);
        turn(&mut store, include_str!("../../tests/js/tier0-eval-background.js"));
        let requests = take_tier_up_requests(&mut store).unwrap();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].functions() >= 2);
        let identity = requests[0].request.program.scripts[0].identity;
        let program = std::sync::Arc::downgrade(&requests[0].request.program);
        let engine = testing::engine().clone();
        let compiled = std::thread::spawn(move || requests[0].compile(&engine,
            |engine, wasm, _| wasmtime::Module::new(engine, wasm).map_err(|e| anyhow::anyhow!("{e:#}"))))
            .join().unwrap().unwrap();
        assert!(install_tier_up(&mut store, compiled).unwrap());
        turn(&mut store, "if (evalBgSaved(2) !== 18 || evalBgFactory(20)(1) !== 29) throw Error('promoted eval'); if (evalBgSaved.toString() !== 'function evalBgChild(y) { captured += y; return x + captured; }') throw Error('eval source'); print('eval background after');");
        assert!(take_tier_up_requests(&mut store).unwrap().is_empty());
        assert_eq!(global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top).unwrap(), 0);
        assert_eq!(store.data().stdout, b"eval background before\neval background after\n");
        assert!(program.upgrade().is_some());
        drop(store);
        assert!(program.upgrade().is_none(), "dynamic namespace has no process-global Program pin");
        assert!(crate::script_sources::retain(identity).is_none(), "Store teardown releases transient reflected source");
    }

    #[test]
    fn background_thread_installs_between_turns_with_old_closures_and_frames() {
        eprintln!(
            "background layout bytes: queue_option={} queue={} pending={} request={} ticket={} result={} dynamic_state={} embedding_state={}",
            std::mem::size_of::<Option<Queue>>(),
            std::mem::size_of::<Queue>(),
            std::mem::size_of::<Pending>(),
            std::mem::size_of::<TierUpRequest>(),
            std::mem::size_of::<TierUpTicket>(),
            std::mem::size_of::<CompiledTierUp>(),
            std::mem::size_of::<State>(),
            std::mem::size_of::<crate::embedding::State>()
        );
        for options in [
            crate::JavascriptOptions::default(),
            crate::JavascriptOptions::UNOPTIMIZED,
        ] {
            let (mut store, runtime) = setup(options, 64);
            let before = store
                .data()
                .ferroscript()
                .dynamic
                .as_ref()
                .unwrap()
                .lazy_translation_attempts;
            turn(&mut store, "bgBefore(); __fsDrain();");
            assert_eq!(
                store
                    .data()
                    .ferroscript()
                    .dynamic
                    .as_ref()
                    .unwrap()
                    .lazy_translation_attempts,
                before
            );
            let requests = take_tier_up_requests(&mut store).unwrap();
            assert_eq!(requests.len(), 1, "coalesce one namespace");
            assert!(requests[0].functions() >= 6, "actual hot functions");
            let request = &requests[0];
            let spans: std::collections::HashSet<_> = request
                .ids
                .iter()
                .map(|id| {
                    let c = &request
                        .request
                        .program
                        .function(*id as usize)
                        .unwrap()
                        .candidate;
                    (c.script, c.start, c.end)
                })
                .collect();
            for id in 0..request.request.program.functions() {
                let function = request.request.program.function(id).unwrap();
                let c = &function.candidate;
                if spans.contains(&(c.script, c.start, c.end)) {
                    assert!(
                        request.ids.contains(&(id as u32)),
                        "include aliased Scope variants"
                    );
                }
            }
            assert!(take_tier_up_requests(&mut store).unwrap().is_empty());
            let engine = testing::engine().clone();
            let (send, receive) = std::sync::mpsc::sync_channel(1);
            let (release, wait) = std::sync::mpsc::sync_channel(0);
            let worker = std::thread::spawn(move || {
                wait.recv().unwrap();
                for request in requests {
                    send.send(request.compile(&engine, |engine, wasm, full| {
                        assert!(full);
                        wasmtime::Module::new(engine, wasm).map_err(|e| anyhow::anyhow!("{e:#}"))
                    }))
                    .unwrap();
                }
            });
            // A pending request does not reserve the data arena or code tables.
            // New names, eval code and another turn can all run before install.
            turn(
                &mut store,
                "var bgWhilePending = { newNameWhilePending: 42 }; bgRecursive(100); Function('return 42')(); bgPendingOnly(1); bgPendingOnly(2);",
            );
            let second = take_tier_up_requests(&mut store).unwrap();
            assert_eq!(
                second.len(),
                1,
                "a second burst while the first is outstanding"
            );
            let engine = testing::engine().clone();
            let second_worker = std::thread::spawn(move || {
                second[0].compile(&engine, |engine, wasm, _| {
                    wasmtime::Module::new(engine, wasm).map_err(|e| anyhow::anyhow!("{e:#}"))
                })
            });
            // Install in reverse request order, after intervening linked code.
            assert!(install_tier_up(&mut store, second_worker.join().unwrap().unwrap()).unwrap());
            release.send(()).unwrap();
            assert!(install_tier_up(&mut store, receive.recv().unwrap().unwrap()).unwrap());
            worker.join().unwrap();
            let pending = &store
                .data()
                .ferroscript()
                .dynamic
                .as_ref()
                .unwrap()
                .background
                .as_ref()
                .unwrap()
                .pending;
            // The intervening turn may queue unrelated functions, but installed
            // work must be gone and its source/name pins released.
            assert!(pending.len() <= 1);
            let entries = runtime
                .get_global(&mut store, "global/fs_tier0_entries")
                .unwrap();
            let old = entries.get(&mut store).i32().unwrap();
            turn(
                &mut store,
                "bgRecursive(100); bgOld(0); bgThrows(0); bgPendingOnly(3);",
            );
            assert_eq!(
                entries.get(&mut store).i32().unwrap(),
                old,
                "old closures now native"
            );
            turn(&mut store, "bgAfter(); __fsDrain();");
            assert_eq!(
                store
                    .data()
                    .ferroscript()
                    .dynamic
                    .as_ref()
                    .unwrap()
                    .lazy_translation_attempts,
                before,
                "new closures and suspension aliases must not compile synchronously"
            );
            assert_eq!(
                String::from_utf8_lossy(&store.data().stdout),
                include_str!("../../tests/js/tier0-background.stdout")
            );
            assert_eq!(global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top).unwrap(), 0);
        }
    }

    #[test]
    fn background_cancellation_errors_limits_and_teardown() {
        let options = crate::JavascriptOptions::default();
        let (mut store, _) = setup(options, 2);
        turn(&mut store, "bgBefore(); __fsDrain();");
        let request = take_tier_up_requests(&mut store).unwrap().remove(0);
        let queued: usize = store
            .data()
            .ferroscript()
            .dynamic
            .as_ref()
            .unwrap()
            .background
            .as_ref()
            .unwrap()
            .pending
            .iter()
            .map(|p| p.batches.len())
            .sum();
        assert!(
            queued <= 2,
            "bounded outstanding batches including dispatched work"
        );
        let ticket = request.ticket();
        assert!(
            request
                .compile(testing::engine(), |_, _, _| bail!("worker cancelled"))
                .is_err()
        );
        assert!(cancel_tier_up(&mut store, ticket));
        assert!(!cancel_tier_up(&mut store, ticket));
        let compiled = request
            .compile(testing::engine(), |engine, wasm, _| {
                wasmtime::Module::new(engine, wasm).map_err(|e| anyhow::anyhow!("{e:#}"))
            })
            .unwrap();
        assert!(
            !install_tier_up(&mut store, compiled).unwrap(),
            "late result is ignored"
        );
        drop(request);
        turn(&mut store, "bgAfter(); __fsDrain();");
        assert_eq!(
            String::from_utf8_lossy(&store.data().stdout),
            include_str!("../../tests/js/tier0-background.stdout")
        );
        let requests = take_tier_up_requests(&mut store).unwrap();
        assert!(!requests.is_empty());
        let engine = testing::engine().clone();
        let (release, wait) = std::sync::mpsc::sync_channel(0);
        let worker = std::thread::spawn(move || {
            wait.recv().unwrap();
            requests[0]
                .compile(&engine, |e, wasm, _| {
                    wasmtime::Module::new(e, wasm).map_err(|e| anyhow::anyhow!("{e:#}"))
                })
                .unwrap()
        });
        drop(store); // teardown does not join or touch the worker
        release.send(()).unwrap();
        let compiled = worker.join().unwrap();
        let (mut new_store, _) = setup(options, 2);
        assert!(
            !install_tier_up(&mut new_store, compiled).unwrap(),
            "foreign realm is ignored"
        );
    }

    #[test]
    fn param_feedback_records_all_kinds_and_flows_through_history_and_snapshot() {
        use crate::param_feedback::{
            KIND_ARRAY, KIND_BOOLEAN, KIND_FUNCTION, KIND_NULL, KIND_NUMBER, KIND_OBJECT,
            KIND_SMALL_INT, KIND_STRING, KIND_TYPED_ARRAY, KIND_UNDEFINED, SHAPE_MULTI, SHAPE_NONE,
        };
        let options = crate::JavascriptOptions::default();
        let (mut store, _) = setup(options, 64);
        let history = crate::units::tier_up_cache::TierUpHistory::default();
        enable_tier_up_checkpoints(&mut store, history.clone(), |_| Ok(())).unwrap();

        let source = r#"
function allKinds1(a, b, c, d, e, f, g, h) {
  let s = 0;
  for (let i = 0; i < 60; i++) s += i;
  return s;
}
function allKinds2(a, b, c, d) {
  let s = 0;
  for (let i = 0; i < 60; i++) s += i;
  return s;
}
function hotNumeric(arr, n) {
  let s = 0;
  for (let i = 0; i < n; i++) s += arr[i & 3];
  return s;
}
function unhinted(o) {
  let s = 0;
  for (let i = 0; i < 60; i++) s += o.x;
  return s;
}
const s1 = { a: 1, b: 2 };
const s2 = { a: 3, b: 4 };
const diff = { z: 9 };
const ta = new Float32Array([1, 2, 3, 4]);
const arr = [1, 2, 3, 4];
const fnVal = () => 1;
for (let i = 0; i < 30; i++) {
  allKinds1(42, 3.5, "hi", i % 2 === 0 ? s1 : s2, arr, ta, true, null);
  allKinds2(undefined, fnVal, i % 2 === 0 ? s1 : diff, i % 2 === 0 ? 1 : "x");
  hotNumeric(ta, 60);
  unhinted(s1);
}
"#;
        let policy = crate::lazy::LazyOptions {
            tier_threshold: Some(2),
            batch_bytes: 8192,
            ..Default::default()
        };
        let unit = crate::embedding::compile_lazy_script_unit(&mut store, source, 1, &policy).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
        let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();

        let requests = take_tier_up_requests(&mut store).unwrap();
        assert!(!requests.is_empty(), "expected tier-up requests");
        let mut by_span = std::collections::BTreeMap::new();
        for req in &requests {
            for (&id, params) in &req.request.param_feedback {
                if let Some(f) = req.request.program.function(id as usize) {
                    by_span.insert((f.candidate.start, f.candidate.end), params.clone());
                }
            }
        }
        let span_of = |needle: &str| {
            let start = source.find(needle).unwrap() as u32;
            let rest = &source[start as usize..];
            let end = start + rest.find("\n}").unwrap() as u32 + 2;
            (start, end)
        };
        let k1 = by_span
            .get(&span_of("function allKinds1"))
            .expect("allKinds1 feedback");
        assert_eq!(k1.len(), 8);
        assert_eq!(k1[0].kinds, KIND_SMALL_INT);
        assert_eq!(k1[1].kinds, KIND_NUMBER);
        assert_eq!(k1[2].kinds, KIND_STRING);
        assert_eq!(k1[3].kinds, KIND_OBJECT);
        assert!(
            k1[3].shape != SHAPE_NONE && k1[3].shape != SHAPE_MULTI,
            "single shape preserved: {:?}",
            k1[3]
        );
        assert_eq!(k1[4].kinds, KIND_ARRAY);
        assert_eq!(k1[5].kinds, KIND_TYPED_ARRAY);
        assert_eq!(k1[6].kinds, KIND_BOOLEAN);
        assert_eq!(k1[7].kinds, KIND_NULL);

        let k2 = by_span
            .get(&span_of("function allKinds2"))
            .expect("allKinds2 feedback");
        assert_eq!(k2.len(), 4);
        assert_eq!(k2[0].kinds, KIND_UNDEFINED);
        assert_eq!(k2[1].kinds, KIND_FUNCTION);
        assert_eq!(k2[2].kinds, KIND_OBJECT);
        assert_eq!(k2[2].shape, SHAPE_MULTI, "two distinct shapes => SHAPE_MULTI");
        assert_eq!(k2[3].kinds, KIND_SMALL_INT | KIND_STRING, "mixed kinds recorded");

        // History recorded the feedback during take_tier_up_requests.
        let hash = crate::param_feedback::source_hash(source);
        let stored = history.param_feedback(hash);
        assert!(stored.contains_key(&span_of("function hotNumeric")));
        assert!(stored.contains_key(&span_of("function unhinted")));

        // ScriptSnapshot::independent never pulls ambient history; feedback
        // enters only via explicit `with_history`, partitions
        // cache_bucket_material when numeric hints are present, and round-trips
        // through encode/decode.
        let snap_plain = crate::dynamic::ScriptSnapshot::independent(
            crate::units::Variant::Script,
            options,
            source.to_owned(),
        );
        let snap_explicit = crate::dynamic::ScriptSnapshot::independent(
            crate::units::Variant::Script,
            options,
            source.to_owned(),
        )
        .with_history(&history);
        let snap_empty = crate::dynamic::ScriptSnapshot::independent(
            crate::units::Variant::Script,
            options,
            source.to_owned(),
        )
        .with_history(&crate::units::tier_up_cache::TierUpHistory::default());
        assert_eq!(
            snap_plain.cache_bucket_material().unwrap(),
            snap_empty.cache_bucket_material().unwrap(),
            "independent snapshot without history must match empty history"
        );
        assert_ne!(
            snap_explicit.cache_bucket_material().unwrap(),
            snap_empty.cache_bucket_material().unwrap(),
            "numeric feedback must partition cache bucket to prevent pinning"
        );
        let decoded =
            crate::dynamic::ScriptSnapshot::decode(&snap_explicit.encode().unwrap()).unwrap();
        let compiled_with = crate::dynamic::compile_script_snapshot(&decoded).unwrap();
        let compiled_without = crate::dynamic::compile_script_snapshot(&snap_empty).unwrap();
        let wat_with = wasmprinter::print_bytes(&compiled_with.wasm).unwrap();
        let wat_without = wasmprinter::print_bytes(&compiled_without.wasm).unwrap();
        let body_of = |wat: &str, name: &str| {
            wat.split("\n  (func ")
                .find(|body| body.lines().next().is_some_and(|l| l.contains(name)))
                .map(|body| body.lines().skip(1).collect::<Vec<_>>().join("\n"))
                .unwrap_or_default()
        };
        assert_ne!(
            body_of(&wat_with, "hotNumeric"),
            body_of(&wat_without, "hotNumeric"),
            "hotNumeric must be specialized by ScriptSnapshot feedback"
        );
        assert_eq!(
            body_of(&wat_with, "unhinted"),
            body_of(&wat_without, "unhinted"),
            "unhinted neighbor must compile identically under speculative feedback"
        );
    }

    #[test]
    fn polymorphic_history_overrides_numeric_disk_replay() {
        use crate::param_feedback::{KIND_SMALL_INT, KIND_STRING, ParamKind, SHAPE_NONE, source_hash};
        let dir = std::env::temp_dir().join(format!(
            "ferro-poly-replay-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        crate::units::tier_up_cache::TEST_STORE.with(|c| *c.borrow_mut() = Some((dir.clone(), "test".into())));

        let source = "function f(x) { let s = 0; for (let i = 0; i < 40; i++) s = s + x; return s; }\nfor (let k = 0; k < 5; k++) f(1);\n";
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
        let snapshot = LazyScriptSnapshot::independent(Variant::Script, Default::default(), source.into(), 0, policy);
        let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();

        // Visit 1: warm disk cache with numeric-specialized batch for `f`.
        let (mut s1, _) = setup(Default::default(), 64);
        let h1 = TierUpHistory::default();
        let reqs = Arc::new(std::sync::Mutex::new(Vec::new()));
        let reqs_cb = reqs.clone();
        enable_tier_up_checkpoints(&mut s1, h1.clone(), move |mut store| {
            reqs_cb.lock().unwrap().extend(take_tier_up_requests(&mut store)?);
            Ok(())
        }).unwrap();
        let entry = link_lazy_script_unit(&mut s1, &unit, &module).unwrap();
        entry.call(&mut s1, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        let first = std::mem::take(&mut *reqs.lock().unwrap());
        assert!(!first.is_empty());
        for req in first {
            let _ = req.compile(testing::engine(), crate::units::script_module).unwrap();
        }

        // Visit 2a: cold restart (empty history) MUST replay the warm numeric disk batch.
        let (mut s2, _) = setup(Default::default(), 64);
        let replayed_empty = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c2 = replayed_empty.clone();
        enable_tier_up_checkpoints(&mut s2, TierUpHistory::default(), move |mut store| {
            for r in take_cached_tier_ups(&mut store, usize::MAX) {
                if install_tier_up(&mut store, r)? {
                    c2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
            Ok(())
        }).unwrap();
        let _ = link_lazy_script_unit(&mut s2, &unit, &module).unwrap();
        assert_eq!(replayed_empty.load(std::sync::atomic::Ordering::Relaxed), 1, "empty history must replay warm disk batch");

        // Visit 2b: history explicitly observed polymorphic (int | string) for `f`
        // (`hint_digest == [0; 32]`, non-empty snap): must NOT replay stale numeric batch.
        let (mut s3, _) = setup(Default::default(), 64);
        let h_poly = TierUpHistory::default();
        let f_span = unit.program.function_span(0).unwrap();
        h_poly.record_param_feedback(
            source_hash(source),
            [(f_span, vec![ParamKind { kinds: KIND_SMALL_INT | KIND_STRING, shape: SHAPE_NONE }])],
        );
        let replayed_poly = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c3 = replayed_poly.clone();
        enable_tier_up_checkpoints(&mut s3, h_poly, move |mut store| {
            for r in take_cached_tier_ups(&mut store, usize::MAX) {
                if install_tier_up(&mut store, r)? {
                    c3.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
            Ok(())
        }).unwrap();
        let _ = link_lazy_script_unit(&mut s3, &unit, &module).unwrap();
        assert_eq!(replayed_poly.load(std::sync::atomic::Ordering::Relaxed), 0, "polymorphic history must not replay stale numeric disk batch");

        crate::units::tier_up_cache::TEST_STORE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn speculative_growth_bound_holds_for_generated_functions() {
        fn wasm_func_sizes(wasm: &[u8]) -> Vec<usize> {
            let mut sizes = Vec::new();
            for payload in wasmparser::Parser::new(0).parse_all(wasm) {
                if let Ok(wasmparser::Payload::CodeSectionEntry(body)) = payload {
                    sizes.push(body.get_binary_reader().bytes_remaining());
                }
            }
            sizes
        }

        #[allow(clippy::too_many_arguments)]
        fn gen_case(
            name: &'static str,
            props_out: usize,
            props_in: usize,
            stores_in: usize,
            elem_out: usize,
            elem_in: usize,
            depth: usize,
            iters: usize,
            num_param: bool,
            ta: bool,
            use_offset: bool,
            already_unboxed: bool,
            nonarith_elem: bool,
        ) -> (&'static str, String) {
            let mut setup = Vec::new();
            let mut params = Vec::new();
            let mut args = Vec::new();
            let max_props = props_out.max(props_in).max(stores_in);
            if max_props > 0 {
                let fields: Vec<String> = (0..max_props).map(|i| format!("p{i}: {}", i + 1)).collect();
                setup.push(format!("var obj = {{{}}};", fields.join(", ")));
                params.push("obj");
                args.push("obj".to_string());
            }
            if elem_out > 0 || elem_in > 0 || ta {
                if ta {
                    setup.push("var arr = new Float64Array(128); for (var _i = 0; _i < 128; _i++) arr[_i] = _i + 0.5;".into());
                } else {
                    setup.push("var arr = new Array(128); for (var _i = 0; _i < 128; _i++) arr[_i] = _i + 0.5;".into());
                }
                params.push("arr");
                args.push("arr".to_string());
            }
            if num_param && use_offset {
                params.push("off");
                args.push("1".to_string());
            }
            if num_param {
                params.push("n");
                args.push(iters.to_string());
            }
            let mut lines = vec!["var acc = 0;".to_string()];
            for i in 0..props_out {
                lines.push(format!("acc += obj.p{i};"));
            }
            for i in 0..elem_out {
                if num_param && use_offset {
                    lines.push(format!("acc += arr[off + {i}];"));
                } else {
                    lines.push(format!("acc += arr[{i}];"));
                }
            }
            let bound = if num_param && !already_unboxed { "n".to_string() } else { iters.to_string() };
            if depth == 0 {
                if num_param {
                    lines.push("acc += n * 2 + 1;".into());
                }
            } else {
                for d in 0..depth {
                    let b = if d == 0 { bound.clone() } else if iters > 0 { "2".into() } else { "0".into() };
                    lines.push(format!("for (var i{d} = 0; i{d} < {b}; i{d}++) {{"));
                }
                let idx = if num_param && use_offset && !already_unboxed {
                    if depth == 1 { "off + i0".into() } else { format!("off + i0 + i{}", depth - 1) }
                } else if already_unboxed {
                    "(i0 & 31)".into()
                } else if depth == 1 {
                    "i0".into()
                } else {
                    format!("i0 + i{}", depth - 1)
                };
                for i in 0..props_in {
                    lines.push(format!("  acc += obj.p{i};"));
                }
                for i in 0..stores_in {
                    lines.push(format!("  obj.p{i} = acc + {i};"));
                }
                for i in 0..elem_in {
                    if nonarith_elem {
                        lines.push(format!("  var v{i} = arr[{idx} + {i}]; if (v{i} !== undefined) acc += 1;"));
                    } else {
                        lines.push(format!("  acc += arr[{idx} + {i}];"));
                    }
                }
                if elem_in == 0 && props_in == 0 && stores_in == 0 {
                    if num_param && use_offset {
                        lines.push("  acc += off + i0;".into());
                    } else {
                        lines.push("  acc += i0 * 3 + 1;".into());
                    }
                }
                for _ in 0..depth {
                    lines.push("}".into());
                }
            }
            lines.push("return acc;".into());
            let src = format!(
                "{}\nfunction target({}) {{\n  {}\n}}\nvar total = 0;\nfor (var r = 0; r < 6; r++) total += target({});\n",
                setup.join("\n"),
                params.join(", "),
                lines.join("\n  "),
                args.join(", "),
            );
            (name, src)
        }

        let mut cases: Vec<(&'static str, String)> = vec![
            // Straight-line (depth 0)
            gen_case("d0_props40_num", 40, 0, 0, 0, 0, 0, 1, true, false, false, false, false),
            gen_case("d0_elem24_arr_num", 0, 0, 0, 24, 0, 0, 1, true, false, true, false, false),
            gen_case("d0_elem24_ta_num", 0, 0, 0, 24, 0, 0, 1, true, true, true, false, false),
            gen_case("d0_tiny_num", 0, 0, 0, 0, 0, 0, 1, true, false, false, false, false),
            // 0-iteration loops
            gen_case("d1_it0_props40_num", 40, 0, 0, 0, 0, 1, 0, true, false, true, false, false),
            gen_case("d1_it0_elem16_arr", 0, 0, 0, 0, 16, 1, 0, true, false, true, false, false),
            gen_case("d1_it0_props20in_elem16in_ta", 0, 20, 0, 0, 16, 1, 0, true, true, true, false, false),
            // 1-iteration loops
            gen_case("d1_it1_props40out_num", 40, 0, 0, 0, 0, 1, 1, true, false, true, false, false),
            gen_case("d1_it1_props40out_elem8out", 40, 0, 0, 8, 0, 1, 1, true, false, true, false, false),
            gen_case("d1_it1_props5in_elem4in", 0, 5, 0, 0, 4, 1, 1, true, false, true, false, false),
            gen_case("d1_it1_props7in_elem4in", 0, 7, 0, 0, 4, 1, 1, true, false, true, false, false),
            gen_case("d1_it1_props8in_elem4in", 0, 8, 0, 0, 4, 1, 1, true, false, true, false, false),
            gen_case("d1_it1_props6_stores6_elem4", 0, 6, 6, 0, 4, 1, 1, true, false, true, false, false),
            gen_case("d1_it1_props20in_elem8in", 0, 20, 0, 0, 8, 1, 1, true, false, true, false, false),
            gen_case("d1_it1_elem20in_arr", 0, 0, 0, 0, 20, 1, 1, true, false, true, false, false),
            gen_case("d1_it1_elem20in_ta", 0, 0, 0, 0, 20, 1, 1, true, true, true, false, false),
            gen_case("d1_it1_already_unboxed_16", 30, 0, 0, 0, 16, 1, 1, true, false, false, true, false),
            // Many-iteration loops (depth 1, 2, 3)
            gen_case("d1_it10_props40out_elem8in_arr", 40, 0, 0, 0, 8, 1, 10, true, false, true, false, false),
            gen_case("d1_it10_props40out_elem8in_ta", 40, 0, 0, 0, 8, 1, 10, true, true, true, false, false),
            gen_case("d1_it10_elem24in_arr", 0, 0, 0, 0, 24, 1, 10, true, false, true, false, false),
            gen_case("d1_it10_elem24in_ta", 0, 0, 0, 0, 24, 1, 10, true, true, true, false, false),
            gen_case("d1_it10_elem24out_elem4in", 0, 0, 0, 24, 4, 1, 10, true, false, true, false, false),
            gen_case("d2_it4_elem16in_arr", 0, 0, 0, 0, 16, 2, 4, true, false, true, false, false),
            gen_case("d3_it3_elem16in_arr", 0, 0, 0, 0, 16, 3, 3, true, false, true, false, false),
            gen_case("d2_it4_elem8in_nonarith", 0, 0, 0, 0, 8, 2, 4, true, false, true, false, true),
            // Without numeric parameter
            gen_case("d1_it10_nonum_props20_elem8_arr", 20, 0, 0, 0, 8, 1, 10, false, false, false, false, false),
            gen_case("d1_it10_nonum_props20_elem8_ta", 20, 0, 0, 0, 8, 1, 10, false, true, false, false, false),
            gen_case("d2_it4_nonum_elem16_ta", 0, 0, 0, 0, 16, 2, 4, false, true, false, false, false),
            // Tiny costBetween-like function
            ("tiny_costBetween", r#"
                function cb(m, from, to) {
                    if (from >= m.length || from == to) return 0;
                    return m[from][to - from - 1];
                }
                var m = [];
                for (var i = 0; i < 10; i++) { var r = new Float32Array(10); for (var j=0;j<10;j++) r[j]=i+j; m.push(r); }
                var s = 0;
                for (var k = 0; k < 6; k++) s += cb(m, k % 5, (k % 5) + 2);
            "#.into()),
            // Real Perf-Dashboard findOptimalSegmentationInternal
            ("perf_dashboard_segmentation", r#"
                function findOptimalSegmentationInternal(cost, previousNode, values, costMatrix, segmentCount) {
                    cost[0] = new Float32Array([0]);
                    previousNode[0] = [-1];
                    for (var segmentStart = 0; segmentStart < values.length; segmentStart++) {
                        var costOfOptimalSegmentationThatEndAtCurrentStart = cost[segmentStart];
                        for (var k = 0; k < segmentCount; k++) {
                            var noSegmentationOfLenghtKEndsAtCurrentStart = previousNode[segmentStart][k] === undefined;
                            if (noSegmentationOfLenghtKEndsAtCurrentStart) continue;
                            for (var segmentEnd = segmentStart + 1; segmentEnd < values.length; segmentEnd++) {
                                var costOfOptimalSegmentationOfLengthK = costOfOptimalSegmentationThatEndAtCurrentStart[k];
                                var costOfCurrentSegment = costMatrix.costBetween(segmentStart, segmentEnd);
                                var totalCost = costOfOptimalSegmentationOfLengthK + costOfCurrentSegment;
                                if (previousNode[segmentEnd][k + 1] === undefined || totalCost < cost[segmentEnd][k + 1]) {
                                    cost[segmentEnd][k + 1] = totalCost;
                                    previousNode[segmentEnd][k + 1] = segmentStart;
                                }
                            }
                        }
                    }
                }
                var values = [10, 12, 11, 15, 14, 13];
                var cost = [], prev = [];
                for (var i = 0; i < values.length; i++) { cost.push(new Float32Array(4)); prev.push(new Array(4)); }
                var mat = { costBetween: function(a, b) { return b - a; } };
                for (var r = 0; r < 6; r++) findOptimalSegmentationInternal(cost, prev, values, mat, 3);
            "#.into()),
        ];
        // Include both reviewer reproducers verbatim.
        cases.push((
            "revtypes1_loop_spec_bloat",
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/js/revtypes-loop-spec-code-bloat.js")).unwrap(),
        ));
        cases.push((
            "revtypes2_elem_bonus_bloat",
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/js/revtypes2-elem-bonus-bloat.js")).unwrap(),
        ));

        let mut max_fn_ratio = (0.0_f64, "", 0usize, 0usize);
        let mut max_unit_ratio = (0.0_f64, "", 0usize, 0usize);
        let mut saw_pd_specialized = false;

        for (name, source) in &cases {
            let policy = crate::lazy::LazyOptions {
                tier_threshold: Some(2),
                batch_bytes: 1,
                ..Default::default()
            };
            let snapshot = LazyScriptSnapshot::independent(
                Variant::Script,
                Default::default(),
                source.clone(),
                0,
                policy,
            );
            let unit = compile_lazy_script_snapshot(&snapshot).unwrap();
            let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
            let (mut store, _) = setup(Default::default(), 64);
            let reqs = Arc::new(std::sync::Mutex::new(Vec::new()));
            let reqs_cb = reqs.clone();
            enable_tier_up_checkpoints(&mut store, TierUpHistory::default(), move |mut store| {
                reqs_cb.lock().unwrap().extend(take_tier_up_requests(&mut store)?);
                Ok(())
            })
            .unwrap();
            let entry = link_lazy_script_unit(&mut store, &unit, &module).unwrap();
            entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            let batch_reqs = std::mem::take(&mut *reqs.lock().unwrap());
            assert!(!batch_reqs.is_empty(), "{name}: expected at least one tier-up request");

            for mut req in batch_reqs {
                let (spec_unit, _) = crate::units::on_compiler_thread(|| {
                    req.frontend(&*crate::units::runtime_metadata(req.variant, req.options)?)
                })
                .unwrap();
                req.request.param_feedback = Default::default();
                let (gen_unit, _) = crate::units::on_compiler_thread(|| {
                    req.frontend(&*crate::units::runtime_metadata(req.variant, req.options)?)
                })
                .unwrap();

                let gen_fns = wasm_func_sizes(&gen_unit.wasm);
                let spec_fns = wasm_func_sizes(&spec_unit.wasm);
                let gen_fn = *gen_fns.iter().max().unwrap_or(&0);
                let spec_fn = *spec_fns.iter().max().unwrap_or(&0);
                let fn_ratio = spec_fn as f64 / gen_fn.max(1) as f64;
                let unit_ratio = spec_unit.wasm.len() as f64 / gen_unit.wasm.len().max(1) as f64;

                eprintln!(
                    "{name:32} | fn {gen_fn:5} -> {spec_fn:5} ({fn_ratio:4.2}x) | unit {:6} -> {:6} ({unit_ratio:4.2}x)",
                    gen_unit.wasm.len(),
                    spec_unit.wasm.len(),
                );

                if fn_ratio > max_fn_ratio.0 {
                    max_fn_ratio = (fn_ratio, name, gen_fn, spec_fn);
                }
                if unit_ratio > max_unit_ratio.0 {
                    max_unit_ratio = (unit_ratio, name, gen_unit.wasm.len(), spec_unit.wasm.len());
                }

                // Independent hard bound: no speculative function may exceed 4.75x
                // its generic Wasm code bytes (enforced by the 4.0x estimated-byte
                // cap in `numeric_locals`) or 2.5x per-unit Wasm bytes.
                assert!(
                    fn_ratio <= 4.75,
                    "{name}: per-function Wasm growth {fn_ratio:.2}x ({gen_fn} -> {spec_fn} B) exceeded 4.75x cap",
                );
                assert!(
                    unit_ratio <= 2.50,
                    "{name}: per-unit Wasm growth {unit_ratio:.2}x ({} -> {} B) exceeded 2.50x cap",
                    gen_unit.wasm.len(),
                    spec_unit.wasm.len(),
                );
                if *name == "revtypes1_loop_spec_bloat" || *name == "revtypes2_elem_bonus_bloat" {
                    assert_eq!(spec_fn, gen_fn, "{name}: bloat reproducer must not specialize");
                    assert_eq!(spec_unit.wasm.len(), gen_unit.wasm.len(), "{name}: bloat reproducer must stay byte-identical");
                }
                if *name == "perf_dashboard_segmentation" && gen_fn >= 600 {
                    assert!(
                        spec_fn > gen_fn * 2,
                        "findOptimalSegmentationInternal must keep speculative specialization + in-loop fast paths (got {gen_fn} -> {spec_fn})",
                    );
                    saw_pd_specialized = true;
                }
            }
        }
        assert!(saw_pd_specialized, "perf_dashboard_segmentation must tier up and specialize");
        eprintln!(
            "MAX PER-FUNCTION WASM GROWTH: {:.2}x ({}: {} -> {} B)",
            max_fn_ratio.0, max_fn_ratio.1, max_fn_ratio.2, max_fn_ratio.3
        );
        eprintln!(
            "MAX PER-UNIT WASM GROWTH:     {:.2}x ({}: {} -> {} B)",
            max_unit_ratio.0, max_unit_ratio.1, max_unit_ratio.2, max_unit_ratio.3
        );
    }
}
