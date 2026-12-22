//! Capability-free runtime services for hosts with their own Wasmtime store.
//! No files, networking, shell, or credentials are exposed by this adapter.
pub struct State {
    #[cfg(feature = "web-compression")]
    pub(crate) compression: Option<std::sync::Arc<crate::web_compression::Quota>>,
    pub(crate) dynamic: Option<Box<crate::dynamic::State>>,
    weak: std::sync::OnceLock<std::sync::Arc<crate::host::WeakDeaths>>,
    native: Option<Box<NativeServices>>,
    pub(crate) weak_limit: usize,
    pub(crate) intl_payload: Option<offscript_intl_host::Payload>,
    pub(crate) lazy_profiles: Option<Vec<LazyCompilation>>,
    pub(crate) lazy_totals: LazyTotals,
    lazy_promotion: Option<Vec<u64>>,
    /// The JavaScript frames stack traces have seen (src/stack_traces.rs).
    pub(crate) stacks: crate::stack_traces::Frames,
    /// Each realm's loaded module URLs, keyed by internal realm tag and host
    /// key. Host-selected policy IDs may repeat, so cannot partition these.
    pub(crate) module_urls: std::collections::HashMap<i32, std::collections::HashMap<String, String>>,
}

/// Cold native groups share an existing optional slot, so adding a service does
/// not grow every Store's Host state or change its frequently accessed layout.
#[derive(Default)]
struct NativeServices {
    fetch: Option<Box<crate::host_fetch::Pending>>,
    temporal: Option<Box<crate::temporal::Zones>>,
    web_assembly: Option<Box<crate::web_assembly::State>>,
    shared_memory: Option<Box<crate::shared_memory::State>>,
    /// Opt-in Node.js compatibility state, created on first use.
    pub(crate) node: Option<Box<crate::node_compat::NodeState>>,
}

/// Cost of an explicit between-turn memory-pressure action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum TrimLevel {
    /// Discard pages already known unused; never collect or execute guest code.
    Light,
    /// Full synchronous collection, followed by the light steps. Blocks the caller.
    Full,
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct TrimReport {
    /// Successful discard ranges, including pages that may already be nonresident.
    pub gc_heap_bytes: usize,
    pub linear_memory_bytes: usize,
    /// Approximate evicted cache weight; shared references may keep these bytes alive.
    pub cache_bytes: usize,
    /// Resident GC + runtime/auxiliary-engine linear mappings, not code, native allocator,
    /// other instances' memories or external buffers. None if unavailable.
    pub resident_before_bytes: Option<u64>,
    pub resident_after_bytes: Option<u64>,
    pub duration_micros: u64,
}

/// Release engine-owned memory between guest turns, e.g. on tab backgrounding.
/// `runtime` must be this Store's Offscript runtime instance (the whole
/// artifact for a standalone/HTTP program). Re-entrant calls from guest imports
/// return an error before changing anything. No guest callbacks are executed.
///
/// Full trim blocks for a full collection; finalization death notices are
/// processed at the host's next ordinary job checkpoint. Suspended activations,
/// installed native code, external buffers and file-mapped data survive.
/// Pending tier-up work is neither cancelled nor awaited. Busy shared caches
/// may be skipped. This never purges the host allocator: call the host's purge
/// afterwards, or `native_allocator::purge_unused_memory` when using ours.
pub fn trim_memory<T: Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    runtime: wasmtime::Instance,
    level: TrimLevel,
) -> anyhow::Result<TrimReport> {
    let start = std::time::Instant::now();
    anyhow::ensure!(wasmtime::WasmBacktrace::force_capture(&*store).frames().is_empty(),
        "memory trim is only allowed between guest turns");
    if let Some(state) = store.as_context().data().offscript().dynamic.as_ref() {
        anyhow::ensure!(state.runtime() == runtime, "memory trim requires this Store's runtime instance");
    }
    anyhow::ensure!(runtime.get_cached_func(&mut *store, export_key!("offscript.microtask_budget")).is_some(),
        "memory trim requires an Offscript runtime instance");
    let memory = runtime.get_cached_memory(&mut *store, export_key!("memory"))
        .ok_or_else(|| anyhow::anyhow!("runtime memory is missing"))?;
    let resident_before_bytes = store_resident(store, runtime);
    let gc_heap_bytes = reclaim_gc_memory(store, level, 0)?;
    // Keep each death notice for the runtime's free-list bookkeeping, marked
    // zero-filled so a later pop neither discards twice nor zeroes it again.
    let deaths = store.as_context().data().offscript().weak.get().cloned();
    let mut linear_memory_bytes = deaths.map_or(0, |deaths| deaths.discard_linear_runs(|id|
        crate::javascript::discard_linear_run(store, memory, id)));
    let ranges = store.as_context_mut().data_mut().offscript_mut().dynamic.as_mut()
        .map(|s| s.take_free_linear_ranges());
    if let Some(ranges) = ranges {
        for &(from, to) in &ranges {
            linear_memory_bytes += crate::javascript::discard_linear_range(store, memory,
                from as usize, (to - from) as usize);
        }
        store.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().unwrap()
            .restore_free_linear_ranges(ranges);
    }
    if store.as_context().data().offscript().dynamic.is_some() {
        let (top, end) = crate::dynamic::arena_bounds(store, runtime)?;
        linear_memory_bytes += crate::javascript::discard_linear_range(store, memory,
            top as usize, end.saturating_sub(top) as usize);
    }
    let mut cache_bytes = store.as_context_mut().data_mut().offscript_mut().dynamic.as_mut()
        .map_or(0, |s| s.trim_caches());
    let engine = store.as_context().engine().clone();
    cache_bytes += crate::units::trim_engine_caches(&engine)
        + crate::external_buffers::trim_cache(&engine)
        + crate::shared_memory::trim_cache(&engine)
        + crate::engines::trim_cache(&engine)
        + crate::tier0::deferred::trim_cache();
    let resident_after_bytes = store_resident(store, runtime);
    Ok(TrimReport { gc_heap_bytes, linear_memory_bytes, cache_bytes,
        resident_before_bytes, resident_after_bytes,
        duration_micros: start.elapsed().as_micros().min(u64::MAX as u128) as u64 })
}

/// Shared by explicit pressure trims and serve's existing idle GC. Idle GC
/// keeps its headroom and warm caches; only an explicit trim evicts caches.
pub(crate) fn reclaim_gc_memory(
    store: &mut impl wasmtime::AsContextMut, level: TrimLevel, keep_bytes: usize,
) -> anyhow::Result<usize> {
    if level == TrimLevel::Full {
        store.as_context_mut().gc(None).map_err(|e| anyhow::anyhow!("full memory trim: {e:#}"))?;
    }
    store.as_context_mut().reclaim_gc_heap_pages(keep_bytes)
        .map_err(|e| anyhow::anyhow!("GC page discard: {e:#}"))
}

fn store_resident(store: &mut impl wasmtime::AsContextMut, runtime: wasmtime::Instance) -> Option<u64> {
    let (base, capacity) = store.as_context().gc_heap_memory_range();
    let mut total = resident_pages(base, capacity)?;
    // Only engine-owned memories, never enumerate arbitrary foreign instances.
    // Deduplicate aliases with bounded stack storage, no per-page allocation.
    let mut ranges = [(0usize, 0usize); 5];
    let names = std::iter::once("memory").chain(crate::regex_engine::ENGINES.iter().map(|s| s.memory_export));
    let mut count = 0;
    for name in names {
        if let Some(memory) = runtime.get_memory(&mut *store, name) {
            let range = (memory.data_ptr(&*store) as usize, memory.data_size(&*store));
            if ranges[..count].contains(&range) { continue; }
            ranges[count] = range;
            count += 1;
            total += resident_pages(range.0, range.1)?;
        }
    }
    Some(total)
}

/// Bounded scratch even for very large mappings. mincore observes residency
/// without faulting pages in, unlike reading them; unsupported OSes return None.
pub(crate) fn resident_pages(address: usize, size: usize) -> Option<u64> {
    if size == 0 { return Some(0); }
    #[cfg(target_os = "linux")]
    {
        let page = rustix::param::page_size();
        let start = address / page * page;
        let end = address.checked_add(size)?.checked_add(page - 1)? / page * page;
        let mut offset = start;
        let mut total = 0;
        let mut residency = [0u8; 4096];
        while offset < end {
            let pages = ((end - offset) / page).min(residency.len());
            // SAFETY: mincore only observes the supplied mapping and writes at
            // most one byte per page into our bounded writable scratch array.
            if unsafe { libc::mincore(offset as *mut _, pages * page, residency.as_mut_ptr()) } != 0 { return None; }
            total += residency[..pages].iter().filter(|&&b| b & 1 != 0).count() as u64 * page as u64;
            offset += pages * page;
        }
        Some(total)
    }
    #[cfg(not(target_os = "linux"))]
    { let _ = (address, size); None }
}

/// Aggregate first-use work since the last drain. Clocks and updates are opt-in
/// with lazy profiling; unlike detailed history these counters are not capped.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct LazyTotals {
    /// First-call interpreter bytecode requests, including cached bodies.
    pub bytecode_requests: u64,
    /// Time spent looking up or emitting interpreter bytecode.
    pub bytecode_translation_ms: f64,
    /// Remaining first-call bytecode placement and registration time.
    pub bytecode_link_ms: f64,
    pub compilations: u64,
    /// Batches requested by a bytecode function reaching its call threshold.
    pub heat_promotions: u64,
    /// Batches requested without an interpreted body (setup or source bodies).
    pub first_use_compilations: u64,
    /// First-use batches requested by source bodies, rather than setup contexts.
    pub first_use_body_compilations: u64,
    pub translations: u64,
    pub translation_cpu_ms: f64,
    pub native_cpu_ms: f64,
    pub link_cpu_ms: f64,
}

/// Opt-in first-use compiler telemetry. No source or guest values are retained.
#[derive(Clone, Debug)]
pub struct LazyCompilation {
    pub namespace: u32,
    pub script: usize,
    pub start: u32,
    pub end: u32,
    pub function: u32,
    pub batch: u32,
    pub functions: usize,
    pub source_bytes: usize,
    pub translation_ms: f64,
    pub native_ms: f64,
    pub link_ms: f64,
    pub total_ms: f64,
    pub phases: Vec<crate::timings::Measurement>,
}
impl Default for State {
    fn default() -> Self { Self::with_weak_limit(usize::MAX) }
}
impl State {
    pub(crate) fn pending_fetches(&mut self) -> Option<&mut crate::host_fetch::Pending> {
        self.native.as_mut()?.fetch.as_deref_mut()
    }
    pub(crate) fn init_fetches(&mut self) -> &mut crate::host_fetch::Pending {
        self.native.get_or_insert_with(Default::default).fetch.get_or_insert_with(Default::default)
    }
    fn shared_memory_mut(&mut self) -> &mut SharedMemoryState {
        self.native.get_or_insert_with(Default::default).shared_memory.get_or_insert_with(|| {
            let mut state = Box::<SharedMemoryState>::default();
            // A custom host is non-blocking until it explicitly identifies a
            // worker/server agent. In particular, window agents are safe by default.
            state.can_block = false;
            state
        })
    }
    pub(crate) fn temporal(&mut self)->&mut crate::temporal::Zones {
        self.native.get_or_insert_with(Default::default).temporal.get_or_insert_with(Default::default)
    }
    pub(crate) fn web_assembly(&self)->Option<&crate::web_assembly::State> {
        self.native.as_ref()?.web_assembly.as_deref()
    }
    #[allow(dead_code)]
    pub(crate) fn node_state(&self) -> Option<&crate::node_compat::NodeState> {
        self.native.as_ref()?.node.as_deref()
    }
    pub(crate) fn node_state_opt_mut(&mut self) -> Option<&mut crate::node_compat::NodeState> {
        self.native.as_mut()?.node.as_deref_mut()
    }
    pub(crate) fn node_state_mut(&mut self) -> &mut crate::node_compat::NodeState {
        self.native.get_or_insert_with(Default::default).node.get_or_insert_with(Default::default)
    }
    pub(crate) fn web_assembly_mut(&mut self)->&mut crate::web_assembly::State {
        self.native.get_or_insert_with(Default::default).web_assembly.get_or_insert_with(Default::default)
    }
    pub fn with_weak_limit(limit: usize) -> Self {
        Self { #[cfg(feature = "web-compression")] compression: None, dynamic: None, weak: Default::default(), native: None, intl_payload: None, weak_limit: limit, lazy_profiles: None, lazy_totals: LazyTotals::default(), lazy_promotion: None, stacks: Default::default(), module_urls: Default::default() }
    }

    /// Disabled by default. At most 128 compilations and 256 phases per
    /// compilation are retained; disabling releases the recorded history.
    pub fn enable_lazy_profiling(&mut self, enabled: bool) {
        self.lazy_profiles = enabled.then(Vec::new);
        self.lazy_totals = LazyTotals::default();
    }

    pub fn take_lazy_totals(&mut self) -> LazyTotals { std::mem::take(&mut self.lazy_totals) }

    pub fn take_lazy_profiles(&mut self) -> Vec<LazyCompilation> {
        self.lazy_profiles.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Record successfully loaded lazy batches for promotion. Disabled by
    /// default; one bit per batch, independent of telemetry's 128-entry limit.
    /// Disabling drops the bitset. No guest values or extra Program are rooted.
    pub fn enable_lazy_promotion(&mut self, enabled: bool) {
        self.lazy_promotion = enabled.then(Vec::new);
        if let Some(state) = &mut self.dynamic {
            for script in &mut state.lazy_scripts { script.promotion = enabled.then(Vec::new); }
        }
    }

    /// Drain hints since the last call. Merge with the previous visit's hints
    /// before compiling the next visit, since eager functions no longer enter
    /// the lazy hook. The retained bitset is bounded by this realm's Program.
    pub fn take_lazy_eager_profile(&mut self) -> crate::lazy::EagerProfile {
        let Some(bits) = self.lazy_promotion.as_mut() else { return Default::default() };
        let mut profile = crate::lazy::EagerProfile::default();
        if let Some(program) = self.dynamic.as_ref().and_then(|state| state.lazy.as_ref()) {
        profile = program.eager_profile(bits.iter().enumerate().flat_map(|(word, &bits)| {
            let mut pending = bits;
            std::iter::from_fn(move || {
                if pending == 0 { return None; }
                let bit = pending.trailing_zeros();
                pending &= pending - 1;
                Some(word as u32 * 64 + bit)
            })
        }));
        bits.fill(0);
        }
        if let Some(state) = &mut self.dynamic {
            for script in &mut state.lazy_scripts {
                if let Some(bits) = &mut script.promotion {
                    let learned = script.program.eager_profile(bits.iter().enumerate().flat_map(|(word, &value)|
                        (0..64).filter(move |bit| value & (1 << bit) != 0).map(move |bit| word as u32 * 64 + bit)));
                    profile.merge(&learned.at_script(0, script.script_index));
                    bits.fill(0);
                }
            }
        }
        profile
    }

    pub(crate) fn lazy_promotion_enabled(&self) -> bool { self.lazy_promotion.is_some() }

    pub(crate) fn record_linked_lazy_batch(&mut self, base: u32, batch: u32, batches: usize) {
        if let Some(script) = self.dynamic.as_mut().and_then(|state| {
            let at = state.lazy_scripts.partition_point(|script| script.base <= base);
            at.checked_sub(1).and_then(|at| state.lazy_scripts.get_mut(at)).filter(|script| script.base == base)
        }) {
            if let Some(bits) = &mut script.promotion {
                bits.resize(batches.div_ceil(64), 0);
                bits[batch as usize / 64] |= 1 << (batch % 64);
            }
        } else { self.record_lazy_batch(batch, batches); }
    }

    pub(crate) fn record_lazy_batch(&mut self, batch: u32, batches: usize) {
        if let Some(bits) = &mut self.lazy_promotion {
            bits.resize(batches.div_ceil(64), 0);
            bits[batch as usize / 64] |= 1 << (batch % 64);
        }
    }

    pub(crate) fn weak(&self) -> &std::sync::Arc<crate::host::WeakDeaths> {
        self.weak.get_or_init(Default::default)
    }
}
/// An embedder-selected policy key. Zero is the default for the first realm;
/// script-created realms inherit their creator's key. It need not be unique.
pub type RealmId = u64;

/// Assign the current realm's host policy key before running author code.
/// The key lives in a private GC record, never in a JavaScript binding.
pub fn set_realm_id<T: Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, runtime: wasmtime::Instance, id: RealmId,
) -> anyhow::Result<()> {
    runtime.get_cached_typed_func::<i64, ()>(&mut *store, export_key!("func/fs_realm_set_host_id")).map_err(|e| anyhow::anyhow!("{e:#}"))?
        .call(store, id as i64).map_err(|e| anyhow::anyhow!("{e:#}"))
}

/// Create a realm with its policy key installed before its trusted preludes
/// run. Returns the new global object and restores the creator's realm.
/// The browser eval gate inherits the creator's current value. Enter the new
/// realm through a function of that realm before setting its document policy.
pub fn create_realm<T: Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, runtime: wasmtime::Instance, id: RealmId,
) -> anyhow::Result<Option<wasmtime::Rooted<wasmtime::AnyRef>>> {
    crate::dynamic::prepare_realm_gc_caches(store,runtime)?;
    runtime.get_cached_typed_func::<i64, Option<wasmtime::Rooted<wasmtime::AnyRef>>>(
        &mut *store, export_key!("func/fs_realm_create_with_host_id")).map_err(|e| anyhow::anyhow!("{e:#}"))?
        .call(store, id as i64).map_err(|e| anyhow::anyhow!("{e:#}"))
}

/// The executing realm, including during nested guest calls and host re-entry.
/// Reading the private record adds no work to realm switches.
pub fn current_realm_id<T: Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, runtime: wasmtime::Instance,
) -> anyhow::Result<RealmId> {
    let realm = runtime.get_cached_global(&mut *store, export_key!("global/fs_realm"))
        .ok_or_else(|| anyhow::anyhow!("missing runtime realm"))?;
    let first = runtime.get_cached_global(&mut *store, export_key!("global/fs_first_realm_host_id"))
        .ok_or_else(|| anyhow::anyhow!("missing first realm identity"))?;
    realm_id_from_globals(store, realm, first)
}

pub(crate) fn realm_id_from_globals(
    store: &mut impl wasmtime::AsContextMut, realm: wasmtime::Global, first: wasmtime::Global,
) -> anyhow::Result<RealmId> {
    // Public between-turn queries must not leave a root to each realm they
    // inspect in the Store's outer root scope.
    let mut scope = wasmtime::RootScope::new(&mut *store);
    match realm.get(&mut scope).unwrap_anyref() {
        Some(record) => {
            let record = record.as_struct(&scope).map_err(|e| anyhow::anyhow!("{e:#}"))?.ok_or_else(|| anyhow::anyhow!("invalid realm record"))?;
            // Realm { tag, values, host_id }; host_id is not linear memory.
            Ok(record.field(&mut scope, 2).map_err(|e| anyhow::anyhow!("{e:#}"))?.unwrap_i64() as u64)
        }
        None => Ok(first.get(&mut scope).unwrap_i64() as u64),
    }
}

pub use crate::host_fetch::{FetchId, FetchRequest, FetchPriority, FetchHead, FetchKind, FetchEvent, FetchReply,
    deliver_fetch, retire_fetches, pull_fetch_upload, FetchUpload};
pub use crate::node_compat::{
    DnsRecord, FsDirEntry, FsError, FsMetadata, SqliteStorage, TcpConnectRequest, TcpId,
    deliver_tcp_connected, deliver_tcp_data, deliver_tcp_eof, deliver_tcp_error,
    deliver_tcp_tls_upgraded, retire_tcp_sockets,
};

/// Body compilation policy for a linked ES module. The wrapper stays native.
pub enum ModulePolicy {
    Eager,
    Lazy(crate::lazy::LazyOptions),
    /// Prefer the ordinary eager module cache. On a miss, use these options
    /// and offer a source-only job to `Host::precompile_module`.
    FirstVisit(crate::lazy::LazyOptions),
}

pub trait Host: 'static {
    fn offscript(&self) -> &State;
    fn offscript_mut(&mut self) -> &mut State;
    /// Shared-buffer state, initialized on demand. The default cannot block;
    /// use `set_shared_memory_can_block` for a worker/server agent.
    fn shared_memory_state(&mut self) -> &mut SharedMemoryState {
        self.offscript_mut().shared_memory_mut()
    }
    /// The embedding host accounts resources and checks interruption here.
    fn runtime_charge(&mut self, bytes: usize) -> wasmtime::Result<()>;
    /// Deny author Wasm compilation even when the runtime includes the interface.
    fn allow_web_assembly(&self, _realm: RealmId) -> bool { true }
    /// Start work on this Store's transport. Returning false rejects the fetch.
    fn start_fetch(&mut self, _realm: RealmId, _id: FetchId, _request: FetchRequest) -> bool { false }
    /// Choose incremental delivery for a stream body. The default buffers up to fetch_upload_limit.
    fn stream_fetch_upload(&self, _realm: RealmId, _request: &FetchRequest) -> bool { false }
    /// A credited upload produced bytes or reached a terminal state.
    fn fetch_upload_event(&mut self, _realm: RealmId, _id: FetchId, _event: FetchUpload) {}
    /// Demand or termination of a previously accepted fetch.
    fn fetch_event(&mut self, _realm: RealmId, _id: FetchId, _event: FetchEvent) {}
    /// Current API base URL for a relative Fetch input in this realm.
    fn fetch_base_url(&self, _realm: RealmId) -> Option<String> { None }
    /// Allow a Browser host transport to serve this additional lowercase URL scheme (without a colon).
    fn allow_fetch_scheme(&self, _realm: RealmId, _scheme: &str) -> bool { false }
    /// Maximum buffered upload size, checked before copying bytes to the host.
    fn fetch_upload_limit(&self, _realm: RealmId) -> usize { 0 }
    /// Maximum encoded size of a body snapshot made by Request or Response in this realm.
    fn fetch_snapshot_limit(&self, _realm: RealmId) -> Option<usize> { None }

    /// Environment variables exposed via `process.env` when `node_compat` is
    /// enabled. Default: empty.
    fn env_vars(&self) -> Vec<(String, String)> { Vec::new() }
    /// Current working directory exposed via `process.cwd()` when
    /// `node_compat` is enabled. Default: `None` (the guest uses `"/"`).
    fn cwd(&self) -> Option<String> { None }
    /// The command line exposed as `process.argv` when `node_compat` is
    /// enabled: `[execPath, scriptPath, ...args]`. Default: empty (the guest
    /// keeps `['node']` and `/usr/bin/node`).
    fn argv(&self) -> Vec<String> { Vec::new() }
    /// Optional sink for `process.stdout.write` (`fd == 1`) and
    /// `process.stderr.write` (`fd == 2`). Default: `false` (unhandled; the
    /// guest falls back).
    fn write_stdio(&mut self, _realm: RealmId, _fd: u32, _bytes: &[u8]) -> bool { false }

    /// Start an outbound virtual TCP (or direct TLS when
    /// `request.tls_server_name.is_some()`) connection for `node:net` /
    /// `node:tls`. Return `true` to accept and deliver events between turns
    /// with `deliver_tcp_*`, or `false` to refuse with `ECONNREFUSED`
    /// (default).
    fn start_tcp_connect(&mut self, _realm: RealmId, _id: TcpId, _request: TcpConnectRequest) -> bool { false }
    /// Start an in-place STARTTLS upgrade on an already-connected virtual TCP
    /// socket (e.g. PostgreSQL `SSLRequest` followed by `tls.connect({ socket })`).
    /// Return `true` to accept and deliver `deliver_tcp_tls_upgraded` or
    /// `deliver_tcp_error`, or `false` to refuse with `ENOTSUP` (default).
    fn start_tcp_upgrade_tls(&mut self, _realm: RealmId, _id: TcpId, _server_name: &str) -> bool { false }
    /// Write bytes to an accepted virtual TCP/TLS socket. Return `false` on
    /// write error (`EPIPE`). Default: `false`.
    fn tcp_write(&mut self, _realm: RealmId, _id: TcpId, _bytes: &[u8]) -> bool { false }
    /// Half-close the write side (`FIN`) of an accepted virtual TCP/TLS socket.
    fn tcp_end(&mut self, _realm: RealmId, _id: TcpId) {}
    /// Close and release host resources for a virtual TCP/TLS socket.
    fn tcp_destroy(&mut self, _realm: RealmId, _id: TcpId) {}

    /// Virtual DNS lookup for `node:dns` / `node:dns/promises`. `family` is
    /// `0` (any), `4` (IPv4), or `6` (IPv6). Literal IP addresses are handled
    /// in guest JS without calling this hook. Default: `ENOTFOUND`.
    fn dns_lookup(&mut self, _realm: RealmId, _hostname: &str, _family: u8) -> Result<Vec<DnsRecord>, (String, String)> {
        Err(("ENOTFOUND".into(), format!("getaddrinfo ENOTFOUND {_hostname}")))
    }

    /// Virtual filesystem hooks for `node:fs` / `node:fs/promises`. Every path
    /// is canonicalized as an absolute POSIX path without NUL bytes before the
    /// host is called. All hooks deny by default with `EACCES`.
    fn fs_read_file(&mut self, _realm: RealmId, _path: &str) -> Result<Vec<u8>, FsError> { Err(FsError::eacces(_path)) }
    fn fs_write_file(&mut self, _realm: RealmId, _path: &str, _data: &[u8], _append: bool) -> Result<(), FsError> { Err(FsError::eacces(_path)) }
    fn fs_mkdir(&mut self, _realm: RealmId, _path: &str, _recursive: bool) -> Result<(), FsError> { Err(FsError::eacces(_path)) }
    fn fs_readdir(&mut self, _realm: RealmId, _path: &str) -> Result<Vec<FsDirEntry>, FsError> { Err(FsError::eacces(_path)) }
    fn fs_stat(&mut self, _realm: RealmId, _path: &str, _follow_symlinks: bool) -> Result<FsMetadata, FsError> { Err(FsError::eacces(_path)) }
    fn fs_unlink(&mut self, _realm: RealmId, _path: &str) -> Result<(), FsError> { Err(FsError::eacces(_path)) }
    fn fs_rm(&mut self, _realm: RealmId, _path: &str, _recursive: bool, _force: bool) -> Result<(), FsError> { Err(FsError::eacces(_path)) }
    fn fs_rename(&mut self, _realm: RealmId, _from: &str, _to: &str) -> Result<(), FsError> { Err(FsError::eacces(_from)) }
    fn fs_realpath(&mut self, _realm: RealmId, _path: &str) -> Result<String, FsError> { Err(FsError::eacces(_path)) }

    /// Optional random-access / page-level storage backend for `node:sqlite`.
    ///
    /// Returning `None` (the default) makes `node:sqlite` transparently
    /// piggyback on [`Host::fs_read_file`] / [`Host::fs_write_file`] (inheriting
    /// the host's deny-by-default virtual FS policy) without ever touching host
    /// OS disks. Returning `Some(...)` binds SQLite's custom in-process VFS
    /// directly to the returned [`SqliteStorage`] (e.g. an object-storage
    /// backend with a local page cache).
    fn sqlite_open(
        &mut self,
        _realm: RealmId,
        _path: &str,
        _read_only: bool,
    ) -> Option<Result<Box<dyn SqliteStorage>, FsError>> {
        None
    }

    /// Extra permission for fetching another document's blob URL. Defaults to same-registry access only.
    fn allow_cross_realm_blob_fetch(&self, _realm: RealmId, _url: &str, _owner: RealmId) -> bool { false }
    /// Check a local URL before its data or owning registry is accessed.
    fn allow_local_fetch(&self, _realm: RealmId, _url: &str) -> bool { true }
    /// Reject source compilation before any source or module path is read.
    fn allow_dynamic(&self, _realm: RealmId, _kind: crate::units::DynamicKind) -> bool { true }
    /// Embedders can keep origin-specific native code off the CLI disk cache.
    /// This includes dynamic compilation and persistent background tier-up
    /// records. Checkpoint-enabled hosts can share an in-memory TierUpHistory
    /// independently of this policy. Module units use `module_cache`.
    fn dynamic_disk_cache(&self) -> bool { true }
    /// May the active document use this Store's checkpoint history?
    /// A multi-document host should return false for an origin outside the
    /// history's partition. The decision is pinned to each linked namespace.
    /// A drain also checks the current policy before recording observations.
    fn share_tier_up_history(&self) -> bool { true }
    /// Whether module units are cached (units::module_cache): compiled
    /// native code and link records derived from fetched module source,
    /// written to the private `runtimes` directory below the platform cache
    /// root (overridable with `OFFSCRIPT_CACHE_DIR`) and kept in a
    /// process-wide reuse list, keyed by the module's text and the compiler
    /// configuration. Answer false for private browsing or wherever the host
    /// must control what reaches disk: module units are then compiled for
    /// each load as before, and nothing about them is written or kept.
    /// `OFFSCRIPT_MODULE_CACHE=0` turns the cache off for every host.
    fn module_cache(&self) -> bool { true }
    /// Select the body policy for this module in the given realm. The
    /// compiler skips this hook when OFFSCRIPT_TIERED_MODULES=0.
    fn module_policy(&self, _realm: RealmId, _key: &str, _source: &str) -> ModulePolicy {
        ModulePolicy::Eager
    }
    /// Offer an eager cache fill after a miss. Hosts using `FirstVisit`
    /// should enqueue this without waiting for compilation. Return false
    /// to use the ordinary eager path if this source cannot be filled.
    fn precompile_module(&mut self, _job: ModulePrecompile<'_>) -> bool { false }
    /// HostLoadImportedModule: the module `specifier` names from the module
    /// keyed `referrer` (or the script referrer, `""` unless the host set one),
    /// answered synchronously: a host fetches a page's module graphs before
    /// it runs them. Resolution is the host's: relative URLs, import maps,
    /// redirects. `key` is the record's identity in the realm's module map
    /// (the same key always gets the same record, which is compiled once),
    /// `url` its `import.meta.url` and the base the host resolves its own
    /// imports against, and `source` its text, which the runtime compiles
    /// (for `ModuleKind::Json` it checks the text is JSON and makes a module
    /// whose default export is the parsed value; for `Text`, the string).
    /// `Wasm` declares `application/wasm` and carries immutable binary bytes;
    /// it is accepted only for ordinary (JavaScript-or-Wasm) imports. The host
    /// checks its loading policy, including CSP `script-src`, for `realm`
    /// before answering. Imports do not use the byte-compilation unsafe-eval
    /// hook (`allow_web_assembly`); see docs/wasm-esm.md.
    /// `Failed` rejects the import with a TypeError carrying the message.
    /// The runtime asks only when `allow_dynamic(realm, DynamicKind::ModuleLoad)`.
    /// By default no module can be loaded; the CLI's host reads files
    /// (docs/module-embedding.md).
    fn load_module(&mut self, _realm: RealmId, _referrer: &str, _specifier: &str, _kind: ModuleKind) -> ModuleAnswer {
        ModuleAnswer::Failed("this host loads no modules".into())
    }
    /// Expose the instance's WebAssembly.Global objects for this module,
    /// as a bundled library does. By default the Wasm ESM live bindings
    /// expose their values instead.
    fn wasm_global_objects(&self, _key: &str) -> bool { false }
    /// A host may isolate native code generation in a killable, bounded
    /// process. The returned module must belong to the supplied engine.
    fn compile_native(&mut self, engine: &wasmtime::Engine, wasm: &[u8], full: bool) -> anyhow::Result<wasmtime::Module> {
        if !full && !self.dynamic_disk_cache() {
            crate::units::quick_module(engine, wasm)
        } else {
            crate::units::script_module(engine, wasm, full)
        }
    }

    /// Native code already owned by a module cache or the current Store.
    /// A host with a separate artifact cache may skip retaining a duplicate.
    fn compile_transient_native(&mut self, engine: &wasmtime::Engine, wasm: &[u8], full: bool) -> anyhow::Result<wasmtime::Module> {
        self.compile_native(engine, wasm, full)
    }

}
/// Opaque backing/wait state for one agent. Ordinary custom hosts use the
/// default state in `Host`; existing hosts may override its storage.
pub use crate::shared_memory::{State as SharedMemoryState,SharedBufferTransfer,SharedMemoryCluster};

/// Opt a worker/server agent into blocking waits, or enforce window semantics.
pub fn set_shared_memory_can_block<T: Host>(mut store: impl wasmtime::AsContextMut<Data=T>, value: bool) {
    let mut store = store.as_context_mut();
    store.data_mut().shared_memory_state().can_block = value;
    store.offscript_set_can_block(value);
}

/// Install the existing SharedArrayBuffer/Atomics host contract in a custom
/// Rust host. No shared allocation is made by this call.
pub fn enable_shared_memory<T: Host>(store: &mut wasmtime::Store<T>, runtime: wasmtime::Instance) -> anyhow::Result<()> {
    crate::shared_memory::enable(store, &runtime)
}
/// The kind of module an import asks for, from its import attributes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleKind {
    /// An ordinary import: JavaScript or WebAssembly, as declared by the host.
    JavaScript,
    /// `with { type: "json" }`
    Json,
    /// `with { type: "text" }`
    Text,
}

/// A host's answer to [`Host::load_module`].
#[derive(Clone, Debug)]
pub enum ModuleAnswer {
    /// The host declares the response's media type to be `application/wasm`.
    /// Neither the specifier nor the final URL selects the module's format.
    Wasm { key: String, url: String, bytes: std::sync::Arc<[u8]> },
    Ready { key: String, url: String, source: String },
    Failed(String),
}

/// The state of a module entry ([`import_module`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModuleEntry {
    /// The graph loaded, linked and evaluated, and its evaluation fulfilled.
    Evaluated,
    /// Its evaluation is still pending (top-level await): the outcome comes
    /// from [`settled_module_entries`] after a later turn.
    Pending,
    /// Loading, linking or evaluation threw: the error, as `String(error)`.
    Threw(String),
}

/// Runs a module script: loads the graph the host's loader names `specifier`
/// (asked with the script referrer, `""` by default), links it and evaluates
/// it, then runs a microtask checkpoint, as HTML runs a module script. Every
/// entry shares the realm's module map, so a module two entries import is
/// loaded and evaluated once. Call it for each `<script type="module">` in
/// document order, after the classic scripts (module scripts are deferred).
pub fn import_module<T: Host>(
    mut store: impl wasmtime::AsContextMut<Data = T>, runtime: wasmtime::Instance, specifier: &str,
) -> anyhow::Result<ModuleEntry> {
    let mut store = store.as_context_mut();
    let specifier = guest_string(&mut store, runtime, specifier)?;
    let result = module_host(&mut store, runtime, 0, Some(specifier));
    // This entry runs its own microtask checkpoint. Nested host calls still
    // belong to the surrounding synchronous execution.
    wasmtime::offscript::clear_kept_objects_at_host_boundary(&mut store);
    let result = result?;
    entry_outcome(&mut store, runtime, result).map(|outcome| match outcome {
        None => ModuleEntry::Pending,
        Some(Ok(())) => ModuleEntry::Evaluated,
        Some(Err(error)) => ModuleEntry::Threw(error),
    })
}

/// The entries [`import_module`] left pending whose evaluation has since
/// settled, with their specifiers, in settling order. Call it after each
/// turn of the event loop (it is cheap when nothing is pending).
pub fn settled_module_entries<T: Host>(
    mut store: impl wasmtime::AsContextMut<Data = T>, runtime: wasmtime::Instance,
) -> anyhow::Result<Vec<(String, Result<(), String>)>> {
    let mut store = store.as_context_mut();
    let mut settled = Vec::new();
    // Operation 1 gives the next settled entry's specifier, or undefined.
    while let Some(specifier) = module_host(&mut store, runtime, 1, None)? {
        let specifier = host_string(&mut store, runtime, specifier)?;
        let result = module_host(&mut store, runtime, 2, None)?;
        let outcome = entry_outcome(&mut store, runtime, result)?.unwrap_or(Ok(()));
        settled.push((specifier, outcome));
    }
    Ok(settled)
}

/// `__es.module_host(operation, argument)` (src/modules.js), through the
/// runtime's `fs_module_host` export.
fn module_host<T: Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>, runtime: wasmtime::Instance, operation: i32,
    argument: Option<wasmtime::Rooted<wasmtime::AnyRef>>,
) -> anyhow::Result<Option<wasmtime::Rooted<wasmtime::AnyRef>>> {
    let call = runtime.get_cached_typed_func::<(i32, Option<wasmtime::Rooted<wasmtime::AnyRef>>), Option<wasmtime::Rooted<wasmtime::AnyRef>>>(
        &mut *store, export_key!("func/fs_module_host")).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    // A trap in a module body (or in a function of another realm that it
    // calls) must not leave that realm running for the next entry.
    let guard = crate::dynamic::RealmTrapGuard::new(&mut *store, runtime);
    let saved = guard.map(|guard| guard.save(&mut *store));
    call.call(&mut *store, (operation, argument)).map_err(|error| {
        if let (Some(guard), Some(saved)) = (guard, &saved) { guard.recover(&mut *store, saved, &error); }
        anyhow::anyhow!("{error:#}")
    })
}

/// The prelude's entry result: true fulfilled, false pending, or the
/// error's text.
fn entry_outcome<T: Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>, runtime: wasmtime::Instance,
    result: Option<wasmtime::Rooted<wasmtime::AnyRef>>,
) -> anyhow::Result<Option<Result<(), String>>> {
    let Some(result) = result else { anyhow::bail!("module entry returned nothing") };
    if result.is_i31(&*store).map_err(|error| anyhow::anyhow!("{error:#}"))? {
        // Booleans are i31 references: 1 true, 0 false.
        return Ok(match result.unwrap_i31(&*store).map_err(|error| anyhow::anyhow!("{error:#}"))?.get_i32() {
            1 => Some(Ok(())),
            _ => None,
        });
    }
    Ok(Some(Err(host_string(store, runtime, result)?)))
}

/// A Rust string as a runtime string.
pub(crate) fn guest_string<T: Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>, runtime: wasmtime::Instance, text: &str,
) -> anyhow::Result<wasmtime::Rooted<wasmtime::AnyRef>> {
    use anyhow::Context as _;
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    let make = runtime.get_cached_func(&mut *store, export_key!("func/fs_string_from_units")).context("runtime string constructor")?;
    let units_type = make.ty(&*store).param(0).and_then(|ty| ty.as_ref()?.heap_type().as_concrete_array().cloned())
        .context("runtime string units type")?;
    let pre = wasmtime::ArrayRefPre::new(&mut *store, units_type);
    let units: Vec<wasmtime::Val> = text.encode_utf16().map(|unit| wasmtime::Val::I32(unit as i32)).collect();
    let units = wasmtime::ArrayRef::new_fixed(&mut *store, &pre, &units).map_err(convert)?;
    let mut result = [wasmtime::Val::AnyRef(None)];
    make.call(&mut *store, &[wasmtime::Val::AnyRef(Some(units.to_anyref()))], &mut result).map_err(convert)?;
    match result[0] { wasmtime::Val::AnyRef(Some(text)) => Ok(text), _ => anyhow::bail!("runtime made no string") }
}

/// A runtime string's text.
fn host_string<T: Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>, runtime: wasmtime::Instance, value: wasmtime::Rooted<wasmtime::AnyRef>,
) -> anyhow::Result<String> {
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    let length = runtime.get_cached_typed_func::<Option<wasmtime::Rooted<wasmtime::AnyRef>>, i32>(&mut *store, export_key!("func/fs_regex_string_length"))
        .map_err(convert)?.call(&mut *store, Some(value)).map_err(convert)?;
    let unit = runtime.get_cached_typed_func::<(Option<wasmtime::Rooted<wasmtime::AnyRef>>, i32), i32>(&mut *store, export_key!("func/fs_regex_string_code"))
        .map_err(convert)?;
    let mut units = Vec::with_capacity(length.max(0) as usize);
    for index in 0..length {
        units.push(unit.call(&mut *store, (Some(value), index)).map_err(convert)? as u16);
    }
    Ok(String::from_utf16_lossy(&units))
}

/// The runtime's entry to the prelude's module host operations
/// (`__es.module_host`, src/modules.js) for [`import_module`] and
/// [`settled_module_entries`]: `fs_module_host(operation, argument)`.
pub(crate) fn install_module_host(module: &mut tarnik_ast::WatModule) {
    use tarnik_ast::WasmType as T;
    let utf16 = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let (es, _) = module.add_data(utf16("__es"));
    let (name, _) = module.add_data(utf16("module_host"));
    crate::ecmascript::raw(
        module,
        "fs_module_host",
        &[("$operation", T::I32), ("$argument", T::Anyref)],
        Some(T::Anyref),
        &[],
        &format!(
            "global.get $global_scope ref.as_non_null i32.const {es} call $get_variable
             i32.const {name} call $get_property_value
             ref.null any
             local.get $operation f64.convert_i32_s call $new_number local.get $argument call $create_arguments_2
             ref.null any
             call $call_function"
        ),
    );
}

/// Every runtime import of a standalone artifact (a custom target's, such as
/// Bowser's app target, docs/custom-targets.md): `offscript:js` Math, clock
/// and randomness through the CLI's own functions, `offscript:weak`,
/// Temporal, Intl, and a `script_source` that finds no text. The artifact's
/// own imports, its console among them, are the host's
/// (docs/host-contract.md, "Standalone artifacts").
pub fn link<T: Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    crate::javascript::link_host(linker)?;
    crate::web_compression::link(linker)?;
    crate::engines::link_host(linker)?;
    // Standalone artifacts embed their own sources or none. Unknown sources
    // must fall back to native-function text, never a process-global lookup.
    linker.func_wrap(
        "offscript:js",
        "script_source",
        |_: i32, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { -1 },
    )?;
    crate::stack_traces::link_without_frames(linker)?;
    crate::temporal::link_host(linker)?;
    crate::intl::link_host(linker)
}

#[cfg(test)]
mod independent_tests;
#[cfg(test)]
mod memory_trim_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn weak_record_quota_includes_live_and_undrained_records() {
        let state = super::State::with_weak_limit(1);
        assert!(state.weak().reserve(state.weak_limit));
        assert!(!state.weak().reserve(state.weak_limit));
        drop(crate::host::Sentinel { kind: 0, id: 42, order: 0, deaths: state.weak().clone() });
        assert!(!state.weak().reserve(state.weak_limit));
        assert_eq!(state.weak().pop_slot(), Some(42));
        assert!(state.weak().reserve(state.weak_limit));
    }

    /// `link` supplies every runtime import of a standalone artifact built
    /// with the public `target` API alone, with the CLI's results: the program
    /// prints each value's bits, and the artifact's output equals the CLI
    /// host's. The target is the smallest one: the runtime preludes and the
    /// program, the host boundary with its own console, and an export that
    /// runs the scripts. Only that console is the host's.
    #[test]
    fn link_runs_target_artifacts_with_the_cli_math() {
        use crate::target::{self, Scripts};
        let source = r#"
const view = new DataView(new ArrayBuffer(8));
const bits = x => (view.setFloat64(0, x), view.getBigUint64(0).toString(16));
console.log([
    Math.exp(1.5), Math.exp(-745.1), Math.exp(709.7), Math.exp(1e-300),
    Math.pow(1.1, 7.3), Math.pow(-8, 1 / 3), Math.pow(1, Infinity), Math.pow(-0, -3),
    Math.pow(2, -1074), Math.pow(10, 308.25), Math.pow(0.5, 0.5),
    Math.hypot(3e-160, 4e-160), Math.hypot(1e300, 1e300), Math.hypot(0.1, 0.2),
    Math.hypot(-Infinity, NaN), Math.hypot(1, 1e-17),
    Math.sin(1e10), Math.cbrt(27.5), Math.log1p(1e-9), Math.atan2(-0, -1), Math.sinh(0.7),
].map(bits).join(' '), Date.now() > 0, (r => r >= 0 && r < 1)(Math.random()));
"#;
        let cli = crate::units::testing::run(source);
        const CONSOLE: &str = "embedding_test_console";
        let artifact = target::on_compiler_thread("embedding-test", |compiler| {
            let [javascript, ecmascript, iterables, collections] = target::RUNTIME_PRELUDES;
            let sources = [javascript, ecmascript, iterables, collections, source, target::DRAIN_JOBS];
            let mut translation = compiler.translate(Scripts::new(&sources))?;
            translation.install_runtime()?;
            translation.install_host_boundary(CONSOLE)?;
            let module = translation.module();
            target::add_wat_function(module, "test_run", &[], None, &[], "call $install_globals call $init");
            module.add_export("run", "func", "$test_run");
            translation.finish()
        })
        .unwrap();

        let output = run_target(&artifact, &["exp", "pow", "hypot", "now", "random"]);
        assert_eq!(output, cli);
        assert!(output.ends_with(" true true\n"), "{output}");
    }

    #[test]
    fn custom_target_site_helpers_run() {
        use crate::target::{self, Scripts, wat::WasmType};
        let artifact = target::on_compiler_thread("custom-target-property-sites", |compiler| {
            let [js, es, iterators, collections] = target::RUNTIME_PRELUDES;
            let program = r#"
                class Counter {
                    step(config) {
                        if (arguments[0] !== config) throw 'argument';
                        let copy = {}, text = '';
                        for (let k in config) {
                            if (Object.prototype.hasOwnProperty.call(config, k)) {
                                copy[k] = config[k];
                                text += k + copy[k];
                            }
                        }
                        return text + arguments.length;
                    }
                }
                console.log(frame(new Counter(), {x: 3, y: 4}));
                Promise.resolve().then(() => console.log("checkpoint"));
            "#;
            let sources = [js, es, iterators, collections, "var lastFrame;",
                "function frame(c, opts) { return lastFrame = c.step(opts); }",
                program, target::DRAIN_JOBS];
            let hints = target::TypeHints::default();
            let mut translation = compiler.translate(Scripts::new(&sources).hints(6, &hints).direct_set_timeout(false))?;
            translation.install_runtime()?;
            translation.install_host_boundary("embedding_test_console")?;
            let m = translation.module();
            target::add_wat_function(m, "test_run", &[], None, &[], "call $install_globals call $init");
            m.add_export("run", "func", "$test_run");
            let mut count = target::wat::WatFunction::new("step_count");
            count.add_param("$n", &WasmType::I32);
            count.add_result(WasmType::I32);
            count.add_instruction(target::wat_body("local.get $n i32.const 1 i32.add"));
            m.add_function(count);
            m.add_export("step_count", "func", "$step_count");
            translation.embed_script_sources(&sources);
            translation.finish()
        }).unwrap();
        assert_eq!(run_target(&artifact, &[]), "x3y41\ncheckpoint\n");
    }

    #[test]
    fn custom_target_equality_honors_host_falsy_callable() {
        use crate::target::{self, Scripts};
        let artifact = target::on_compiler_thread("custom-target-equality", |compiler| {
            let [js, es, iterators, collections] = target::RUNTIME_PRELUDES;
            let sources = [js, es, iterators, collections, r#"
                var exotic = function () {};
                function checkExotic() {
                    const x = exotic;
                    console.log(typeof x === 'undefined', typeof x === 'function',
                        !x, x == null, null == x, x === undefined, x === x);
                }
            "#];
            let mut translation = compiler.translate(Scripts::new(&sources))?;
            translation.install_runtime()?;
            translation.install_host_boundary("embedding_test_console")?;
            let exotic = translation.insert_string("exotic").0;
            let check = translation.insert_string("checkExotic").0;
            let m = translation.module();
            // The host changes three JS operations for one callable. The
            // optimized literal tests and branches must also see these hooks.
            const MARK: i32 = (1 << 23) | 11;
            crate::units::testing::install_falsy_callable(m, MARK);
            target::add_wat_function(m, "run", &[], None, &[], &format!("call $install_globals call $init
                global.get $global_scope ref.as_non_null i32.const {exotic} call $get_variable
                call $mark_document_all
                global.get $global_scope ref.as_non_null i32.const {check} call $get_variable ref.null any
                i32.const 0 array.new_default $JSArgs ref.null any call $call_function drop"));
            m.add_export("run", "func", "$run");
            translation.finish()
        }).unwrap();
        assert_eq!(run_target(&artifact, &[]), "true false true true true false true\n");
    }

    fn run_target(artifact:&crate::Artifact, expected_imports:&[&str]) -> String {
        super::standalone_host::run(crate::units::testing::engine(),artifact,expected_imports).unwrap()
    }
}

/// Linked page runtime services. Only use for compiler-produced runtime modules;
/// standalone untrusted Wasm apps must use `link` (no source-registry access).
pub fn link_page<T: Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    crate::javascript::link_host(linker)?;
    crate::web_compression::link(linker)?;
    crate::script_sources::link(linker)?;
    crate::stack_traces::link(linker)?;
    crate::tier0::profiling::link(linker)?;
    crate::engines::link_host(linker)?;
    crate::temporal::link_host(linker)?;
    crate::intl::link_host(linker)
}
pub use crate::dynamic::{compile_lazy_script_snapshot_layout, compile_lazy_script_unit, compile_lazy_script_snapshot, snapshot_lazy_script_unit,
    snapshot_independent_lazy_script_unit, link_lazy_script_unit, LazyScriptUnit, LazyScriptSnapshot};
/// ArrayBuffers over another module's memory, for a host's `WebAssembly.Memory`.
pub use crate::external_buffers::{ExternalMemory, detach_external_buffer};
/// End a browser job when the host drives its own microtask checkpoint
/// instead of calling the runtime's `page_jobs` export. Call after all
/// synchronous callbacks and microtasks in the checkpoint have returned.
/// Other runtimes also clear temporary WeakRef roots on outer Wasm return.
pub fn clear_kept_objects(store: &mut impl wasmtime::AsContextMut) -> wasmtime::Result<()> {
    wasmtime::ensure!(
        wasmtime::offscript::clear_kept_objects_at_host_boundary(store),
        "WeakRef kept objects can only be cleared between guest calls"
    );
    Ok(())
}

pub use crate::units::module_cache::ModuleCacheWriteError;
pub use crate::dynamic::{ModulePrecompile, enable as enable_dynamic, compile_script_unit, snapshot_script_unit, snapshot_independent_script_unit, compile_script_snapshot, link_script_unit, ScriptUnit, ScriptUnitOwnership, ScriptSnapshot, ScriptCacheIdentity, ScriptFeedbackSummary};

#[cfg(test)]
mod module_host_tests;

#[cfg(test)]
mod lazy_promotion_tests {
    #[test]
    fn promotion_bits_are_opt_in_bounded_and_not_telemetry_capped() {
        let mut state = super::State::default();
        state.record_lazy_batch(129, 130);
        assert!(state.lazy_promotion.is_none());
        state.enable_lazy_promotion(true);
        for batch in 0..130 { state.record_lazy_batch(batch, 130); }
        let bits = state.lazy_promotion.as_ref().unwrap().clone();
        assert_eq!(bits.len(), 3);
        assert_eq!(bits.iter().map(|bits| bits.count_ones()).sum::<u32>(), 130);
        state.record_lazy_batch(0, 130);
        assert_eq!(state.lazy_promotion.as_ref().unwrap(), &bits);
        state.enable_lazy_promotion(false);
        assert!(state.lazy_promotion.is_none());
        assert!(state.take_lazy_eager_profile().is_empty());
    }
}

/// Host-owned background compilation of hot interpreted functions.
pub use crate::dynamic::{enable_background_tier_up, take_tier_up_requests, install_tier_up, cancel_tier_up,
    enable_tier_up_checkpoints, TierUpHistory, TierUpWake, take_cached_tier_ups, take_tier_up_requests_limited,
    TierUpRequest, TierUpTicket, CompiledTierUp, TierUpTotals, take_tier_up_totals,
    enable_background_tier_up_workers, poll_tier_up, finish_tier_up, settle_tier_up_compiles};

/// Enable Web Crypto for a standalone artifact before its run entry.
pub use crate::web_crypto::enable as enable_crypto;

/// Release unused script units and the ECMAScript module units of collected realms.
/// See [`crate::dynamic::release_unused_script_units`] for the safety contract.
///
/// # Safety
/// Units, ownership metadata and native modules must be matching compiler output.
/// Every entry Func and other Wasmtime handle obtained from script-unit links
/// must have been discarded and must not be used after this call. Foreign Wasm
/// instances must not retain imports from these script units. Call between
/// guest turns. JavaScript Function objects remain usable and keep their code.
pub unsafe fn release_unused_script_units<T:Host>(store:&mut impl wasmtime::AsContextMut<Data=T>)->anyhow::Result<usize> {
    unsafe{crate::dynamic::release_unused_script_units(store)}
}

mod retaining_paths;
pub use retaining_paths::{named_retaining_paths, RetainingPathLabels};

mod host_entry;
pub use host_entry::{ListenerList, PageEntry};

/// Opt-in OS building blocks for the deny-by-default `Host` hooks.
pub mod os;
pub use os::{StdDns, StdEnv, StdFs};
#[cfg(feature = "http")]
pub use os::{HttpFetch, IpFilter};

#[cfg(test)]
#[path="../tests/support/standalone_host.rs"]
mod standalone_host;
