//! Host-owned workers; no Store, GC reference or instance crosses threads.
use super::*;
use crate::units::tier_up_cache::{BatchPlans, DemandGroup, DemandGroups, GroupSource, Observed, Profile};
use std::sync::{Arc, OnceLock};
pub(super) mod visit;
pub use visit::{TierUpHistory, TierUpWake, enable_tier_up_checkpoints, take_cached_tier_ups};
#[cfg(feature = "http")]
mod http;
mod workers;
mod late;
#[cfg(feature = "adaptive-codegen")]
mod learn;
pub(crate) use late::enabled as late_calls_enabled;
pub(crate) use late::rebind_late_calls;
#[cfg(feature = "http")]
pub(crate) use workers::{http_install_failed, poll_node_tier_up, promote_http_program};
#[cfg(feature = "http")]
pub(crate) use http::prepare_http_program;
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

#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Demand,
    /// Post-warmup Tier-2 super-unit consolidation merging fragmented units of one base.
    Consolidate,
    /// Failed speculative compiles return to the ordinary heat policy.
    #[cfg(feature = "http")]
    Http { disk_cache: bool },
}

struct Pending {
    heat: u64,
    origin: Origin,
    ticket: TierUpTicket,
    program: Arc<crate::lazy::Program>,
    base: u32,
    batches: Vec<u32>,
    /// A grouping hint never queues a function that isn't already hot.
    group: Option<DemandGroup>,
    opened_turn: u32,
    dispatched: bool,
    /// The queue's crossing count when this batch opened, and its functions'
    /// source bytes: the coalescing window (`Window`).
    opened: u64,
    bytes: usize,
    opened_at: Option<std::time::Instant>,
    /// An indexed or speculative batch is ready to probe immediately.
    cached: bool,
    /// Demand ESM probes only after coalescing. Never probe a rejected batch
    /// again before compiling it against this Store's canonical names.
    cache_rejected: bool,
    /// Waited long enough for a group. A changed plan must not start over.
    expired: bool,
    /// Call targets that were not installed at dispatch (`late`).
    late: Vec<u32>,
}

// Large individual functions in bundled server modules can cost hundreds
// of milliseconds to optimize. Require sustained traffic before paying it.
// The existing guest counter keeps its accumulated heat and crosses once
// more at this absolute floor. Never repeatedly multiply a threshold.
fn node_heat_floor(bytes: usize) -> u32 {
    if bytes < 12 << 10 { 0 } else { (bytes / 2).min(16 << 10) as u32 }
}

/// A large closure and its enclosing function can cross their heat floors
/// just a few calls apart. Compiling the enclosing function already emits
/// the nested bodies. Give it a head start when both are hot, but only once:
/// a closure created earlier can escape and still need its own native entry.
fn hot_enclosing_function(
    program: &crate::lazy::Program,
    queue: &Queue,
    base: u32,
    id: u32,
    directory: u32,
    data: &[u8],
    floor: u32,
) -> bool {
    let Some(local) = id.checked_sub(base) else { return false };
    let Some(child) = program.function(local as usize) else { return false };
    if !program.batch(child.batch as usize).is_some_and(|ids| ids.len() == 1) {
        return false;
    }
    // Function ids normally follow source order. Keep this a bounded hint
    // even on very large bundles. A missed parent just costs a compilation.
    for index in (local.saturating_sub(16)..local).rev() {
        let Some(parent) = program.function(index as usize) else { continue };
        if parent.candidate.script != child.candidate.script
            || parent.candidate.start >= child.candidate.start
            || parent.candidate.end < child.candidate.end
        {
            continue;
        }
        if queue.pending.iter().any(|p| p.base == base && p.batches.contains(&parent.batch)) {
            return true;
        }
        let slot = directory as usize + (base + index) as usize * 4;
        let Ok(record) = read_u32(data, slot) else { continue };
        if record == 0 { continue; }
        let Ok(threshold) = read_u32(data, record as usize + 12) else { continue };
        if threshold == 0 || threshold == u32::MAX { continue; }
        let Ok(heat) = read_u32(data, record as usize + 8) else { continue };
        if heat >= floor - floor / 16 && threshold.saturating_sub(heat) <= floor / 8 {
            return true;
        }
    }
    false
}

// Account for fixed per-batch overhead too. Favor groups of frequently
// called small siblings over large cold functions when all workers are busy.
fn node_priority(heat: u64, bytes: usize) -> u64 {
    heat.saturating_mul(1024) / 1024u64.saturating_add(bytes as u64)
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

/// When an open batch is dispatched. Requests that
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
/// `OFFSCRIPT_TIER_BATCH_WINDOW`, `_IDLE_WINDOW`, `_FUNCTIONS` and `_BYTES`
/// override the defaults (16, 2, 32, 32 KiB).
#[derive(Clone, Copy)]
struct Window {
    crossings: u64,
    idle_crossings: u64,
    functions: usize,
    bytes: usize,
    functions_override: bool,
    bytes_override: bool,
}

impl Window {
    fn get() -> Self {
        static WINDOW: std::sync::OnceLock<Window> = std::sync::OnceLock::new();
        *WINDOW.get_or_init(|| {
            let read_opt = |name: &str| {
                std::env::var(name).ok().and_then(|value| value.parse::<usize>().ok())
            };
            let read = |name: &str, default: usize| read_opt(name).unwrap_or(default);
            let functions_env = read_opt("OFFSCRIPT_TIER_BATCH_FUNCTIONS");
            let bytes_env = read_opt("OFFSCRIPT_TIER_BATCH_BYTES");
            Window {
                crossings: read("OFFSCRIPT_TIER_BATCH_WINDOW", 16) as u64,
                idle_crossings: read("OFFSCRIPT_TIER_BATCH_IDLE_WINDOW", 2) as u64,
                functions: functions_env.unwrap_or(32).max(1),
                bytes: bytes_env.unwrap_or(32 << 10).max(1),
                functions_override: functions_env.is_some(),
                bytes_override: bytes_env.is_some(),
            }
        })
    }
    /// Scale default batch limits for large bundled modules so functions warming
    /// together don't shatter every 32 KiB. Explicit env overrides win verbatim.
    fn effective_functions(&self, program: &crate::lazy::Program) -> usize {
        if self.functions_override {
            return self.functions;
        }
        let count = program.functions();
        if count >= 256 {
            self.functions.max(160)
        } else if count >= 64 {
            self.functions.max(96)
        } else {
            self.functions
        }
    }
    fn effective_bytes(&self, program: &crate::lazy::Program) -> usize {
        if self.bytes_override {
            return self.bytes;
        }
        let count = program.functions();
        if count >= 256 {
            self.bytes.max(192 << 10)
        } else if count >= 64 {
            self.bytes.max(128 << 10)
        } else {
            self.bytes
        }
    }
    fn full(&self, pending: &Pending) -> bool {
        pending.batches.len() >= self.effective_functions(&pending.program)
            || pending.bytes >= self.effective_bytes(&pending.program)
    }
    /// A planned group was within the budgets when it was compiled. Its members
    /// can arrive in another order, so a large one must not close it early.
    fn room(&self, pending: &Pending) -> bool {
        match pending.group {
            Some(group) if group.live() => pending.batches.len() < usize::from(group.count),
            _ => !self.full(pending),
        }
    }
    fn crossings(&self, queue: &Queue) -> u64 {
        if queue.deterministic { self.crossings } else { self.idle_crossings }
    }
    fn ready(&self, pending: &Pending, queue: &Queue) -> bool {
        // An expired group has already waited once. Even if the compiler
        // was busy, do not send it through the fragmentation wait below.
        if pending.expired || pending.cached || pending.cache_rejected { return true; }
        if pending.origin == Origin::Consolidate {
            // Never consolidate while this namespace still has demand work queued or in flight.
            if queue.pending.iter().any(|other| other.base == pending.base && other.origin != Origin::Consolidate) {
                return false;
            }
            let is_single_unit = queue
                .consolidate
                .get(&pending.base)
                .is_some_and(|e| e.fragments.len() == 1 && !e.needs_multi_consolidation());
            if is_single_unit {
                if queue.pending.iter().any(|other| other.origin != Origin::Consolidate) {
                    return false;
                }
                return if queue.node_demand {
                    let age_turns = queue.node_turns.wrapping_sub(pending.opened_turn);
                    (age_turns >= single_unit_node_turns() && queue.node_idle_turns >= CONSOLIDATE_IDLE_TURNS)
                        || age_turns >= CONSOLIDATE_NODE_TURNS
                } else {
                    queue.crossings.saturating_sub(pending.opened) >= CONSOLIDATE_CROSSINGS
                };
            }
            return if queue.node_demand {
                queue.node_idle_turns >= CONSOLIDATE_IDLE_TURNS
                    || queue.node_turns.wrapping_sub(pending.opened_turn) >= CONSOLIDATE_NODE_TURNS
            } else {
                queue.crossings.saturating_sub(pending.opened) >= CONSOLIDATE_CROSSINGS
            };
        }
        if !pending.group.is_some_and(DemandGroup::live) && self.full(pending) { return true; }
        let age = queue.crossings.saturating_sub(pending.opened);
        if let Some(group) = pending.group {
            // Two requests without new promotions are common while a sibling
            // approaches its heat threshold. Bound both long guest turns and
            // quiet request streams. Explicit drains always bypass this wait.
            // A live claim may describe another Store's workload: wait less.
            let (crossings, turns, idle) = if group.live() { LIVE_WAIT } else { (2048, 768, 128) };
            return pending.batches.len() == usize::from(group.count) || age >= crossings
                || queue.node_turns.wrapping_sub(pending.opened_turn) >= turns
                || queue.node_idle_turns >= idle;
        }
        // A first member dispatched alone can prevent reuse of an entire
        // stored unit. Give the outstanding plan lookup a few more crossings
        // to publish its result. Never wait on disk or hold a full queue.
        if queue.node_demand && pending.origin == Origin::Demand
            && age < if pending.batches.len() > 1 { PLAN_CROSSINGS } else { 16 }
            && queue.node_turns.wrapping_sub(pending.opened_turn) < 8
            && queue.groups.get(&pending.base).is_some_and(|slot| slot.get().is_none())
        {
            return false;
        }
        // A module that keeps opening units is fragmenting: let each later one
        // gather more functions. Requests also bound the wait while other
        // modules keep resetting the idle count.
        let shift = queue.units.get(&pending.base).map_or(0, |&units| unit_wait_shift(units));
        age >= self.crossings(queue) << shift || queue.node_demand
            && (queue.node_idle_turns >= 2 << shift
                || shift != 0 && queue.node_turns.wrapping_sub(pending.opened_turn) >= 256)
    }
}

fn is_closed(bits: &[u64], batch: u32) -> bool {
    bits.get(batch as usize / 64).is_some_and(|word| word >> (batch % 64) & 1 != 0)
}

/// Doublings of the coalescing window after `units` earlier units of one
/// linked Node module. The first few keep the ordinary latency; the longest
/// wait is 128 idle requests or 128 crossings with the default window.
fn unit_wait_shift(units: u8) -> u32 {
    u32::from(units.saturating_sub(3).min(6))
}

/// Resolved on a compiler worker. Only workers of one listener can share claims.
type ModuleGroups = Arc<GroupSlot>;

#[derive(Default)]
struct GroupSlot {
    value: OnceLock<GroupSource>,
    shared: Option<Arc<BatchPlans>>,
}

impl GroupSlot {
    fn new(plans: Option<&Arc<BatchPlans>>) -> ModuleGroups {
        Arc::new(Self { shared: plans.cloned(), value: OnceLock::new() })
    }

    fn get(&self) -> Option<&GroupSource> { self.value.get() }
}
/// A mixed batch can miss several stored units at once. Give its plan more
/// time to arrive without delaying singletons. Eight turns still end the wait.
const PLAN_CROSSINGS: u64 = 128;
/// Crossings, requests and idle requests to wait for a live claim's members.
const LIVE_WAIT: (u64, u32, u8) = (256, 96, 16);
const GROUP_NAMESPACES: usize = 128;
/// A linked Node server can heat over a thousand functions before its
/// compiler catches up. Dropping a batch resets its heat and can split a
/// group with cached code. Bound the backlog separately from worker slots.
const NODE_PENDING_BATCHES: usize = 2048;
/// Namespaces whose units are counted; further ones keep the short window.
const COUNTED_NAMESPACES: usize = 1024;

/// Post-warmup Tier-2 super-unit consolidation bounds & quiescence thresholds.
const CONSOLIDATE_IDLE_TURNS: u8 = 6;
const SINGLE_UNIT_NODE_TURNS: u32 = 12;
const SINGLE_UNIT_DEFAULT_NODE_TURNS: u32 = 16;
const CONSOLIDATE_NODE_TURNS: u32 = 32;
const CONSOLIDATE_CROSSINGS: u64 = 512;
const CONSOLIDATE_CHUNK_FUNCTIONS: usize = 192;
const CONSOLIDATE_CHUNK_BYTES: usize = 256 << 10;
const MAX_CONSOLIDATE_NAMESPACES: usize = 128;
const MAX_CONSOLIDATIONS_PER_BASE: u8 = 2;
const MAX_SINGLE_UNIT_TIER2_PER_STORE: u8 = 32;
const MAX_DEFAULT_SINGLE_UNIT_TIER2_PER_STORE: u8 = 4;
const MAX_CONSOLIDATE_FUNCTIONS_PER_BASE: usize = 512;
const MAX_RETIRED_UNITS: usize = 256;

/// Superseded code indices with `(new code, old flags, new flags)`.
type CodeRemap = std::collections::HashMap<u32, (u32, u32, u32)>;

/// Minor collections after which `settle_installs` looks again for the
/// closures that kept a retired unit. New closures take the new code, so the
/// old ones can only disappear in a collection, and mostly in a full one.
const RETIRED_RECHECK_MINORS: u64 = 32;
/// From this many functions on, a first unit follows another worker's even if
/// that has some which are cold here. Smaller ones compile fast.
const SHARED_UNIT: usize = 8;

pub(crate) fn consolidate_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("OFFSCRIPT_TIER_CONSOLIDATE").as_deref() != Ok("0"))
}

#[cfg(test)]
std::thread_local! {
    static TEST_SINGLE_UNIT_TIER2: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Sites of the unit installed last that got this Store's own shapes.
    static TEST_KNOWN_SHAPES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn single_unit_tier2_forced() -> bool {
    #[cfg(test)]
    if TEST_SINGLE_UNIT_TIER2.with(std::cell::Cell::get) {
        return true;
    }
    static FORCED: OnceLock<bool> = OnceLock::new();
    *FORCED.get_or_init(|| std::env::var("OFFSCRIPT_SINGLE_UNIT_TIER2").as_deref() == Ok("1"))
}

pub(crate) fn single_unit_tier2_enabled() -> bool {
    #[cfg(test)]
    if TEST_SINGLE_UNIT_TIER2.with(std::cell::Cell::get) {
        return consolidate_enabled();
    }
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        consolidate_enabled()
            && std::env::var("OFFSCRIPT_SINGLE_UNIT_TIER2").as_deref() != Ok("0")
    })
}

fn single_unit_node_turns() -> u32 {
    if single_unit_tier2_forced() {
        SINGLE_UNIT_NODE_TURNS
    } else {
        SINGLE_UNIT_DEFAULT_NODE_TURNS
    }
}

fn max_single_unit_promotions() -> u8 {
    if single_unit_tier2_forced() {
        MAX_SINGLE_UNIT_TIER2_PER_STORE
    } else {
        MAX_DEFAULT_SINGLE_UNIT_TIER2_PER_STORE
    }
}

fn min_single_unit_warm_cells(fn_count: usize) -> usize {
    if single_unit_tier2_forced() {
        1
    } else if fn_count >= 10 {
        3
    } else if fn_count >= 3 {
        6
    } else {
        usize::MAX
    }
}

struct PreservedFeedback {
    calls: crate::call_feedback::Snapshot,
    params: crate::param_feedback::Snapshot,
    reads: crate::tier0::read_feedback::Snapshot,
}

struct InstalledFragment {
    instance: wasmtime::Instance,
    code: std::ops::Range<u32>,
    batches: Vec<u32>,
    physical_data_start: u32,
    ic_layout: Vec<crate::lookups::compact_ic::FunctionIcLayout>,
    is_consolidated: bool,
}

struct RetiredUnit {
    base: u32,
    instance: wasmtime::Instance,
    code: std::ops::Range<u32>,
}

struct BaseConsolidation {
    program: Arc<crate::lazy::Program>,
    module: bool,
    batches: Vec<u32>,
    /// True whenever at least one demand fragment installed since the last
    /// consolidation wave covered all promoted batches of this namespace.
    dirty: bool,
    consolidations: u8,
    single_unit_promoted: bool,
    fragments: Vec<InstalledFragment>,
    last_install_crossing: u64,
    /// Batches covered by completed consolidated chunks in the current wave.
    consolidated_batches: Vec<u32>,
    calls: crate::call_feedback::Snapshot,
    params: crate::param_feedback::Snapshot,
    reads: crate::tier0::read_feedback::Snapshot,
}

impl BaseConsolidation {
    fn needs_multi_consolidation(&self) -> bool {
        self.dirty
            && self.loose().take(2).count() == 2
            && self.batches.len() >= 2
            && self.consolidations < MAX_CONSOLIDATIONS_PER_BASE
    }

    /// The units that no consolidation covers yet. A second wave combines only
    /// those: compiling the first one's chunks again takes seconds and seldom
    /// improves them.
    fn loose(&self) -> impl Iterator<Item = &InstalledFragment> {
        self.fragments.iter().filter(|fragment| !fragment.is_consolidated)
    }

    /// The sorted batches that the next wave combines.
    fn wave(&self) -> Vec<u32> {
        let done: std::collections::HashSet<u32> = self.fragments.iter().filter(|fragment| fragment.is_consolidated)
            .flat_map(|fragment| fragment.batches.iter().copied()).collect();
        self.batches.iter().copied().filter(|batch| !done.contains(batch)).collect()
    }

    fn needs_single_unit_tier2(&self) -> bool {
        single_unit_tier2_enabled()
            && self.module
            && self.dirty
            && !self.single_unit_promoted
            && self.consolidations == 0
            && self.fragments.len() == 1
            && !self.fragments[0].is_consolidated
            && !self.fragments[0].ic_layout.is_empty()
    }

    fn needs_consolidation(&self) -> bool {
        self.needs_multi_consolidation() || self.needs_single_unit_tier2()
    }
    fn merge_feedback(&mut self, fb: PreservedFeedback) {
        if self.calls.len() < MAX_CONSOLIDATE_FUNCTIONS_PER_BASE {
            for (id, sites) in fb.calls {
                if self.calls.len() >= MAX_CONSOLIDATE_FUNCTIONS_PER_BASE && !self.calls.contains_key(&id) {
                    continue;
                }
                let entry = self.calls.entry(id).or_default();
                for site in sites {
                    if !entry.iter().any(|s| s.offset == site.offset && s.construct == site.construct) {
                        entry.push(site);
                    }
                }
            }
        }
        if self.params.len() < MAX_CONSOLIDATE_FUNCTIONS_PER_BASE {
            for (id, params) in fb.params {
                if self.params.len() >= MAX_CONSOLIDATE_FUNCTIONS_PER_BASE && !self.params.contains_key(&id) {
                    continue;
                }
                self.params.entry(id).or_insert(params);
            }
        }
        if self.reads.len() < MAX_CONSOLIDATE_FUNCTIONS_PER_BASE {
            for (id, reads) in fb.reads {
                if self.reads.len() >= MAX_CONSOLIDATE_FUNCTIONS_PER_BASE && !self.reads.contains_key(&id) {
                    continue;
                }
                self.reads.entry(id).or_insert(reads);
            }
        }
    }

    fn clear_feedback(&mut self) {
        self.calls.clear();
        self.params.clear();
        self.reads.clear();
    }
}

/// Partition sorted `batches` of `program` into deterministic balanced super-unit
/// chunks, each within `CONSOLIDATE_CHUNK_FUNCTIONS` functions and
/// `CONSOLIDATE_CHUNK_BYTES` source bytes (unless a single batch exceeds them),
/// so all workers in a multi-worker server compute identical `.tier` chunk keys.
fn plan_consolidation_chunks(program: &crate::lazy::Program, batches: &[u32]) -> Vec<Vec<u32>> {
    let mut sorted = batches.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.is_empty() {
        return Vec::new();
    }
    let metrics: Vec<(u32, usize, usize)> = sorted
        .into_iter()
        .map(|b| {
            let fns = program.batch(b as usize).map_or(0, |ids| ids.len());
            let bytes = source_bytes(program, b);
            (b, fns, bytes)
        })
        .collect();
    let total_fns: usize = metrics.iter().map(|(_, f, _)| *f).sum();
    let total_bytes: usize = metrics.iter().map(|(_, _, b)| *b).sum();
    if total_fns <= CONSOLIDATE_CHUNK_FUNCTIONS && total_bytes <= CONSOLIDATE_CHUNK_BYTES {
        return vec![metrics.into_iter().map(|(b, _, _)| b).collect()];
    }
    let min_chunks = total_fns
        .div_ceil(CONSOLIDATE_CHUNK_FUNCTIONS)
        .max(total_bytes.div_ceil(CONSOLIDATE_CHUNK_BYTES))
        .max(1);
    let target_fns = total_fns.div_ceil(min_chunks).min(CONSOLIDATE_CHUNK_FUNCTIONS);
    let target_bytes = total_bytes.div_ceil(min_chunks).min(CONSOLIDATE_CHUNK_BYTES);

    let mut chunks: Vec<Vec<u32>> = Vec::with_capacity(min_chunks);
    let mut cur = Vec::new();
    let (mut cur_fns, mut cur_bytes) = (0usize, 0usize);
    for (batch, fns, bytes) in metrics {
        let hard_over = !cur.is_empty()
            && (cur_fns + fns > CONSOLIDATE_CHUNK_FUNCTIONS
                || cur_bytes + bytes > CONSOLIDATE_CHUNK_BYTES);
        let soft_over = !cur.is_empty()
            && chunks.len() + 1 < min_chunks
            && (cur_fns + fns > target_fns || cur_bytes + bytes > target_bytes);
        if hard_over || soft_over {
            chunks.push(std::mem::take(&mut cur));
            cur_fns = 0;
            cur_bytes = 0;
        }
        cur.push(batch);
        cur_fns += fns;
        cur_bytes += bytes;
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
}

pub(super) struct Queue {
    manual: Option<Box<visit::Manual>>,
    limit: usize,
    serial: u64,
    /// Hot-entry crossings so far (new and pending functions alike).
    crossings: u64,
    /// Managed workers compile at the next safe point while the guest waits.
    deterministic: bool,
    /// Only linked Node listeners have a request boundary at which to
    /// drain sparse demand batches without blocking the guest.
    node_demand: bool,
    node_idle_turns: u8,
    node_turns: u32,
    #[cfg(feature = "adaptive-codegen")]
    observe: Option<Box<learn::Observe>>,
    acknowledge: wasmtime::Func,
    pending: Vec<Pending>,
    #[cfg(feature = "http")]
    http_seeded: bool,
    #[cfg(feature = "http")]
    http_promotions: Option<Box<http::Promotions>>,
    totals: TierUpTotals,
    workers: Option<Box<workers::Workers>>,
    /// Per namespace base, built at its first request; `None` without a cache.
    caches: std::collections::HashMap<u32, Option<CacheIndex>>,
    /// A compiler worker reads the plan on the first dispatch. A function that
    /// gets hot looks up an immutable snapshot, whose pointer is copied under a
    /// lock. No disk access, and nothing at all on an ordinary entry.
    pub(super) plans: Option<Arc<BatchPlans>>,
    groups: std::collections::HashMap<u32, ModuleGroups>,
    group_prefetches: usize,
    /// Namespaces in `groups` whose plan has not been applied to the batches
    /// that opened before it was read. Each is added once, with its slot.
    unplanned: Vec<u32>,
    /// Namespaces whose plan was applied, and the version that was. Other
    /// Stores add the units that they start. At most `GROUP_NAMESPACES`.
    planned: Vec<(u32, u32)>,
    /// One bit per program batch that was installed or cancelled here, for the
    /// namespaces in `groups`. A group with such a member never fills.
    closed: std::collections::HashMap<u32, Box<[u64]>>,
    /// Demand units dispatched per linked Node module (`unit_wait_shift`).
    units: std::collections::HashMap<u32, u8>,
    /// The canonical names linked before the first tier-up installation, and
    /// the names generation then. A Node listener takes them at its first
    /// dispatch, which the guest's own execution places: how many modules
    /// load before the installation depends on whether the code was stored,
    /// and changes both this set and the later names' addresses. Later requests compile against these alone:
    /// names that earlier tier-up units registered get offsets that depend on
    /// installation order, so code embedding them could not be reused by a
    /// later run (`tier_up_cache`). A unit naming them carries its own copy,
    /// which linking resolves to the canonical one.
    stable_names: Option<(Arc<Vec<(u32, Vec<u8>)>>, u64)>,
    /// Installed units whose call targets are still interpreted.
    late: late::Callers,
    /// Per-namespace promoted batch history for Tier-2 super-unit consolidation.
    consolidate: std::collections::HashMap<u32, BaseConsolidation>,
    /// Completed single-unit Tier-2 promotions in this Store (bounded).
    single_unit_promotions: u8,
    /// Preserved feedback for in-flight demand tickets (`ticket.serial`), committed
    /// into `consolidate` only on successful installation.
    in_flight_feedback: std::collections::HashMap<u64, PreservedFeedback>,
    /// The harvested sites of each dispatched consolidation, with this Store's
    /// own shapes, for the unit it gets (`fill_shape_words`).
    in_flight_shapes: std::collections::HashMap<u64, Arc<crate::lookups::compact_ic::HarvestedSnapshots>>,
    /// Superseded fragmented instances waiting to retire cleanly between turns.
    retired_units: Vec<RetiredUnit>,
    /// The minor and full collection counts when `settle_installs` last left
    /// `retired_units` waiting for the closures that hold their code.
    retired_checked: Option<(u64, u64)>,
    /// Superseded bodies whose live closures `settle_installs` has to rewrite.
    remap: CodeRemap,
}

impl Queue {
    pub(super) fn enable_node_demand(&mut self) {
        self.node_demand = !self.deterministic && self.manual.is_none() && self.workers.is_some();
        if self.node_demand {
            self.limit = self.limit.max(NODE_PENDING_BATCHES);
        }
    }

    /// Batches that opened before their namespace's plan was read can mix its
    /// groups, and then no stored unit matches them. Regroup them once, when
    /// the plan arrives: later requests are grouped as they are queued, and a
    /// group that expires must stay ungrouped.
    fn apply_late_plans(&mut self) {
        let mut at = 0;
        while at < self.unplanned.len() {
            let base = self.unplanned[at];
            match self.groups.get(&base) {
                Some(slot) if slot.get().is_none() => at += 1,
                slot => {
                    let slot = slot.cloned();
                    self.unplanned.swap_remove(at);
                    if let Some(live) = slot.as_ref().and_then(|slot| slot.get()) {
                        let version = live.version();
                        let plan = live.current();
                        if !plan.is_empty() { self.regroup(base, &plan); }
                        if self.plans.is_some() { self.planned.push((base, version)); }
                    }
                }
            }
        }
        // Follow units that other Stores started since. This runs only when a
        // batch is about to leave, so an unchanged plan costs one atomic load.
        for at in 0..self.planned.len() {
            let (base, applied) = self.planned[at];
            let Some(live) = self.groups.get(&base).and_then(|slot| slot.get()) else { continue };
            // Read before the plan: a claim in between is applied twice at worst.
            let version = live.version();
            if version == applied { continue; }
            let plan = live.current();
            self.planned[at].1 = version;
            self.regroup(base, &plan);
        }
    }

    /// These batches will not be requested again. Whatever still waits for
    /// them must not run into the limits of `Window::ready`.
    fn close(&mut self, base: u32, program: &crate::lazy::Program, batches: &[u32]) {
        if self.plans.is_none() { return; }
        let Some(slot) = self.groups.get(&base) else { return };
        let bits = self.closed.entry(base)
            .or_insert_with(|| vec![0; program.batches().div_ceil(64)].into_boxed_slice());
        for &batch in batches {
            if let Some(word) = bits.get_mut(batch as usize / 64) { *word |= 1 << (batch % 64); }
        }
        let waits = |p: &Pending| p.base == base && !p.dispatched && p.group.is_some();
        if !self.pending.iter().any(waits) { return; }
        let Some(plan) = slot.get().map(|live| live.current()) else { return };
        let done = plan.groups_with(|batch| batches.contains(&batch));
        for p in &mut self.pending {
            if waits(p) && p.group.is_some_and(|group| done.contains(&group)) { p.group = None; }
        }
    }

    /// Drop the demand for `batches` that no compiler has taken: they are
    /// being installed with others.
    fn forget_waiting(&mut self, base: u32, batches: &[u32]) {
        for other in self.pending.iter_mut().filter(|p| p.base == base && !p.dispatched && p.origin != Origin::Consolidate) {
            let (program, bytes) = (&other.program, &mut other.bytes);
            other.batches.retain(|batch| {
                let taken = batches.contains(batch);
                if taken { *bytes = bytes.saturating_sub(source_bytes(program, *batch)); }
                !taken
            });
        }
        self.pending.retain(|p| !p.batches.is_empty());
    }

    /// Whether every member of `group` can still join one ticket here. None
    /// is installed or cancelled, and for a live claim none is on a ticket
    /// that already left or gave up waiting.
    fn can_fill(&self, base: u32, plan: &DemandGroups, group: DemandGroup) -> bool {
        self.closed.get(&base).is_none_or(|bits| !plan.any_member(group, |batch| is_closed(bits, batch)))
            && !(group.live() && self.pending.iter().any(|p| p.base == base && (p.dispatched || p.expired)
                && p.batches.iter().any(|&batch| plan.find(batch) == Some(group))))
    }

    /// Queue the batches of `base`'s waiting tickets again under the rules of
    /// `enqueue`. None of these tickets has left the queue. The queued batch
    /// count and total heat stay the same, and no batch's wait starts over.
    /// A batch inside a larger live group waits for the rest of it.
    fn regroup(&mut self, base: u32, plan: &DemandGroups) {
        let Some(first_program) = self.pending.iter()
            .find(|p| p.base == base && !p.dispatched && !p.expired && p.group.is_none())
            .map(|p| p.program.clone())
        else { return; };
        let window = Window::get();
        let limit = window.effective_functions(&first_program).min(self.limit);
        let done = self.closed.get(&base)
            .map_or_else(Default::default, |bits| plan.groups_with(|batch| is_closed(bits, batch)));
        let hint = |batch: u32| plan.find(batch).filter(|g| usize::from(g.count) <= limit && !done.contains(g));
        let waiting = |p: &Pending| p.base == base && !p.dispatched && !p.cached && !p.cache_rejected
            && p.origin == Origin::Demand;
        let mut split = false;
        // Tickets added below are grouped already.
        for at in 0..self.pending.len() {
            let p = &mut self.pending[at];
            if !waiting(p) || p.group.is_some() || p.expired { continue; }
            let first = hint(p.batches[0]);
            // Joining also merges tickets that hold parts of one group.
            if !first.is_some_and(DemandGroup::live) && p.batches[1..].iter().all(|&batch| hint(batch) == first) { continue; }
            split = true;
            let batches = std::mem::take(&mut p.batches);
            // Heat is only known per ticket: share it evenly.
            let count = batches.len() as u64;
            let (share, extra) = (p.heat / count, p.heat % count);
            // This ticket keeps the group of its first member.
            p.group = first;
            p.heat = 0;
            p.bytes = 0;
            let (program, store) = (p.program.clone(), p.ticket.store);
            let (opened, opened_turn, opened_at) = (p.opened, p.opened_turn, p.opened_at);
            for (i, batch) in batches.into_iter().enumerate() {
                let group = hint(batch);
                let heat = share + u64::from((i as u64) < extra);
                let bytes = source_bytes(&program, batch);
                if let Some(target) = self.pending.iter_mut()
                    // A sibling can have arrived since this ticket opened.
                    // Fill its existing ticket before reusing this empty one.
                    .filter(|q| waiting(q) && q.group == group && window.room(q))
                    .min_by_key(|q| group.is_some() && q.batches.is_empty())
                {
                    target.heat = target.heat.saturating_add(heat);
                    target.bytes += bytes;
                    target.batches.push(batch);
                    if opened < target.opened {
                        target.opened = opened;
                        target.opened_turn = opened_turn;
                        target.opened_at = opened_at;
                    }
                } else {
                    self.serial += 1;
                    self.pending.push(Pending {
                        origin: Origin::Demand,
                        heat,
                        ticket: TierUpTicket { store, serial: self.serial },
                        program: program.clone(),
                        base,
                        batches: vec![batch],
                        group,
                        opened_turn,
                        dispatched: false,
                        opened,
                        bytes,
                        opened_at,
                        cached: false,
                        cache_rejected: false,
                        expired: false,
                        late: Vec::new(),
                    });
                }
            }
        }
        if !split { return; }
        // Every member of a ticket can have joined others.
        self.pending.retain(|p| !p.batches.is_empty());
        // A full or already dispatched ticket can hold part of a group.
        // Do not wait for members already queued on a different ticket.
        let mut members = std::collections::HashMap::new();
        for p in self.pending.iter().filter(|p| p.base == base) {
            for group in p.batches.iter().copied().filter_map(hint) {
                *members.entry(group).or_insert(0usize) += 1;
            }
        }
        for p in &mut self.pending {
            if waiting(p) && p.group.is_some_and(|g| members.get(&g).is_some_and(|&n| n > p.batches.len())) {
                p.group = None;
            }
        }
    }

    /// Expired guesses must not turn a normal compile into many tiny ones.
    /// These tickets have never left the queue. Only combine on the same
    /// namespace, within the normal byte and batch budgets.
    fn coalesce_expired_groups(&mut self, finish: bool) {
        if self.groups.is_empty() { return; }
        let window = Window::get();
        let mut at = 0;
        while at < self.pending.len() {
            let p = &self.pending[at];
            if !p.dispatched && !p.cache_rejected && (p.group.is_some_and(DemandGroup::live) || !window.full(p))
                && p.group.is_some_and(|g| p.batches.len() < usize::from(g.count))
                && (finish || window.ready(p, self))
            {
                if let Some(other) = self.pending[..at].iter().position(|q|
                    q.base == p.base && q.group.is_none() && !q.dispatched && !q.cache_rejected
                        && !q.cached && q.origin == Origin::Demand
                        && q.bytes + p.bytes <= window.effective_bytes(&q.program)
                        && q.batches.len() + p.batches.len() <= window.effective_functions(&q.program))
                {
                    let expired = self.pending.remove(at);
                    let target = &mut self.pending[other];
                    target.heat = target.heat.saturating_add(expired.heat);
                    target.bytes += expired.bytes;
                    target.batches.extend(expired.batches);
                    target.expired = true;
                    continue;
                }
                self.pending[at].group = None;
                self.pending[at].expired = true;
            }
            at += 1;
        }
    }

    pub(super) fn history(&self) -> Option<&TierUpHistory> {
        self.manual.as_ref().map(|manual| &manual.history)
    }

    /// Enqueue or refresh a quiescence-gated consolidation ticket for `base`
    /// once it has fragmented into `>= 2` installed units or qualifies for
    /// single-unit Tier-2 IC harvesting.
    fn enqueue_or_refresh_consolidation(&mut self, store_id: u64, base: u32, opened: u64, opened_turn: u32) {
        let Some(entry) = self.consolidate.get(&base) else { return };
        if !entry.needs_consolidation() {
            return;
        }
        if !entry.needs_multi_consolidation()
            && self.single_unit_promotions >= max_single_unit_promotions()
        {
            return;
        }
        // If a consolidation wave for `base` is already dispatched in flight, wait for it to finish.
        if self.pending.iter().any(|p| p.base == base && p.origin == Origin::Consolidate && p.dispatched) {
            return;
        }
        let batches = entry.wave();
        let bytes: usize = batches.iter().map(|&b| source_bytes(&entry.program, b)).sum();
        if let Some(existing) = self.pending.iter_mut()
            .find(|p| p.base == base && p.origin == Origin::Consolidate && !p.dispatched)
        {
            existing.batches = batches;
            existing.bytes = bytes;
            existing.opened = opened;
            existing.opened_turn = opened_turn;
            return;
        }
        self.serial += 1;
        self.pending.push(Pending {
            origin: Origin::Consolidate,
            heat: 0,
            ticket: TierUpTicket { store: store_id, serial: self.serial },
            program: entry.program.clone(),
            base,
            batches,
            group: None,
            opened_turn,
            dispatched: false,
            opened,
            bytes,
            opened_at: tier_stats().then(std::time::Instant::now),
            cached: false,
            cache_rejected: false,
            expired: false,
            late: Vec::new(),
        });
    }

    /// Retire ready single-unit Tier-2 promotion tickets whose installed Tier-1
    /// unit did not reach the warm IC cell threshold (e.g. cold boot-only or
    /// trivial 1-fn wrapper modules), and prioritize the hottest candidates
    /// within the per-Store single-unit budget.
    fn retire_unwarmed_single_unit_promotions(&mut self, data: &[u8]) {
        let window = Window::get();
        let max_promotions = max_single_unit_promotions();
        let mut drop_bases = Vec::new();
        let mut warm_candidates: Vec<(usize, u32)> = Vec::new();
        for p in &self.pending {
            if p.origin != Origin::Consolidate || p.dispatched || !window.ready(p, self) {
                continue;
            }
            let Some(entry) = self.consolidate.get(&p.base) else { continue };
            if entry.needs_multi_consolidation() || entry.fragments.len() != 1 {
                continue;
            }
            if self.single_unit_promotions >= max_promotions {
                drop_bases.push(p.base);
                continue;
            }
            let frag = &entry.fragments[0];
            let mut warm_cells = 0usize;
            for fn_layout in &frag.ic_layout {
                for site in &fn_layout.sites {
                    let is_warm = (frag.physical_data_start as usize)
                        .checked_add(site.rel_offset as usize)
                        .and_then(|at| data.get(at..at + crate::lookups::SITE_BYTES))
                        .is_some_and(|cell| match site.kind {
                            crate::lookups::compact_ic::IcSiteKind::Read => {
                                crate::lookups::compact_ic::harvest_read_or_method_cell(cell, false).is_some()
                                    || crate::tier0::read_feedback::hint_from_cell(cell).is_some()
                            }
                            crate::lookups::compact_ic::IcSiteKind::Method => {
                                crate::lookups::compact_ic::harvest_read_or_method_cell(cell, true).is_some()
                                    || crate::tier0::read_feedback::hint_from_cell(cell).is_some()
                            }
                            crate::lookups::compact_ic::IcSiteKind::Store => {
                                crate::lookups::compact_ic::harvest_store_cell(cell).is_some()
                            }
                        });
                    if is_warm {
                        warm_cells += 1;
                    }
                }
            }
            let fn_count: usize = entry
                .batches
                .iter()
                .map(|&b| entry.program.batch(b as usize).map_or(0, |ids| ids.len()))
                .sum();
            if warm_cells < min_single_unit_warm_cells(fn_count) {
                drop_bases.push(p.base);
            } else {
                warm_candidates.push((warm_cells, p.base));
            }
        }
        let budget_left = usize::from(max_promotions.saturating_sub(self.single_unit_promotions));
        if warm_candidates.len() > budget_left {
            warm_candidates.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            for &(_, base) in &warm_candidates[budget_left..] {
                drop_bases.push(base);
            }
        }
        if drop_bases.is_empty() {
            return;
        }
        for &base in &drop_bases {
            if let Some(entry) = self.consolidate.get_mut(&base) {
                entry.dirty = false;
                entry.single_unit_promoted = true;
            }
        }
        self.pending.retain(|p| {
            !(p.origin == Origin::Consolidate && !p.dispatched && drop_bases.contains(&p.base))
        });
    }

    /// In non-Node managed mode, enqueue consolidation tickets for fragmented
    /// namespaces whose crossing count has gone quiet for `CONSOLIDATE_CROSSINGS`.
    fn enqueue_quiet_crossing_consolidations(&mut self, store_id: u64) {
        if !consolidate_enabled() || self.consolidate.is_empty() { return; }
        let crossings = self.crossings;
        let ready_bases: Vec<(u32, u64)> = self.consolidate.iter()
            .filter(|&(base, entry)| {
                entry.needs_consolidation()
                    && crossings.saturating_sub(entry.last_install_crossing) >= CONSOLIDATE_CROSSINGS
                    && !self.pending.iter().any(|p| p.base == *base)
            })
            .map(|(&base, entry)| (base, entry.last_install_crossing))
            .collect();
        for (base, opened) in ready_bases {
            self.enqueue_or_refresh_consolidation(store_id, base, opened, self.node_turns);
        }
    }

    /// Split any ready, undispatched consolidation ticket exceeding one super-unit
    /// chunk budget into balanced chunks right before dispatch. The workers of
    /// one server cut a linked module alike, even if some of them have not
    /// promoted all of the functions in a chunk.
    fn split_ready_consolidations(&mut self, data: &[u8], directory: usize) {
        let window = Window::get();
        let mut at = 0;
        while at < self.pending.len() {
            let p = &self.pending[at];
            if p.origin == Origin::Consolidate && !p.dispatched && window.ready(p, self) {
                let cut = |batches: &[u32]| plan_consolidation_chunks(&p.program, batches);
                let shared = self.plans.as_ref().zip(shared_namespace(&p.program, p.base, true));
                let chunks = match shared {
                    Some((plans, namespace)) => plans.chunks.plan(namespace, &p.batches, |batch| {
                        p.program.batch(batch as usize).is_some_and(|ids| p.program.batch_full_tier(batch)
                            && ids.iter().all(|id| !cancelled(data, directory, p.base, id)))
                    }, cut),
                    None => cut(&p.batches),
                };
                if chunks.len() > 1 || chunks[0] != p.batches {
                    let program = p.program.clone();
                    let store = p.ticket.store;
                    let base = p.base;
                    let opened = p.opened;
                    let opened_turn = p.opened_turn;
                    let opened_at = p.opened_at;
                    let mut iter = chunks.into_iter();
                    let first = iter.next().unwrap();
                    self.pending[at].bytes = first.iter().map(|&b| source_bytes(&program, b)).sum();
                    self.pending[at].batches = first;
                    for chunk in iter {
                        let bytes = chunk.iter().map(|&b| source_bytes(&program, b)).sum();
                        self.serial += 1;
                        self.pending.push(Pending {
                            origin: Origin::Consolidate,
                            heat: 0,
                            ticket: TierUpTicket { store, serial: self.serial },
                            program: program.clone(),
                            base,
                            batches: chunk,
                            group: None,
                            opened_turn,
                            dispatched: false,
                            opened,
                            bytes,
                            opened_at,
                            cached: false,
                            cache_rejected: false,
                            expired: false,
                            late: Vec::new(),
                        });
                    }
                }
            }
            at += 1;
        }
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
    plans: crate::speculative::Plans,
    reads: crate::tier0::read_feedback::Snapshot,
    xm_targets: Vec<crate::call_feedback::CrossModuleTarget>,
    xm_inlines: Vec<crate::spec_inline::CrossModuleInlineSource>,
    harvested_ics: Arc<crate::lookups::compact_ic::HarvestedSnapshots>,
    /// What other workers of this server had observed when they compiled.
    peers: Option<Arc<BatchPlans>>,
    request: crate::lazy::LazyRequest,
    ids: Vec<u32>,
    batches: Vec<u32>,
    cache: Option<Arc<crate::units::tier_up_cache::Identity>>,
    replay_digest: Option<[u8; 32]>,
    worker_cache: bool,
    /// Tiered server units can call their own runtime directly via `call rel32`.
    /// Keep the code alive on the compiler worker without borrowing any Store data.
    link_runtime: Option<wasmtime::Module>,
    /// Replaces units that stayed hot, so this process serves for a while.
    consolidates: bool,
    groups: Option<ModuleGroups>,
    /// Only part of a planned group is hot, and its whole unit is stored.
    whole: Option<Box<WholeGroup>>,
    cached: bool,
    /// Count blocks in linked server modules with a private cache namespace.
    #[cfg(feature = "adaptive-codegen")]
    learn: bool,
}

/// A planned group of which a request has only the hot part. The request never
/// compiles the others, only accepts a stored unit that already holds them.
struct WholeGroup {
    batches: Vec<u32>,
    ids: Vec<u32>,
}

/// What installing a group's unit for its hot part must check and publish.
struct WholeUnit {
    group: Box<WholeGroup>,
    /// The functions that the request did not include.
    others: Vec<u32>,
    profile: Arc<Profile>,
    /// Built-ins whose calls the profile keeps. The Store must ignore the
    /// others in live feedback too, but must not load metadata to know them.
    builtins: Option<crate::function_tables::ObjectCodes>,
}

/// Native code prepared on a worker, ready to install on the Store thread.
pub struct CompiledTierUp {
    #[cfg(feature = "adaptive-codegen")]
    publish: Option<Arc<learn::Publish>>,
    ticket: TierUpTicket,
    unit: Arc<ScriptUnit>,
    module: wasmtime::Module,
    /// Loaded from the tier-up cache: its name dependencies are checked
    /// against the store before linking.
    cached: bool,
    /// Holds more functions than its ticket asked for.
    whole: Option<Box<WholeUnit>>,
}

/// Bounded worker->installer side table of placed 32-byte property IC layouts
/// keyed by `(ticket.store, ticket.serial)` (and verified against `id_base`),
/// keeping `CompiledTierUp`'s struct fields untouched across sibling modules
/// (`workers.rs`, `visit.rs`) while isolating concurrent multi-worker Stores.
type StashedIcLayoutMap =
    std::collections::HashMap<(u64, u64), (u32, Vec<crate::lookups::compact_ic::FunctionIcLayout>)>;

fn stash_compiled_ic_layout(
    ticket: TierUpTicket,
    id_base: u32,
    layout: Vec<crate::lookups::compact_ic::FunctionIcLayout>,
) {
    if layout.is_empty() {
        return;
    }
    let map = compiled_ic_layouts();
    let mut guard = map.lock().unwrap();
    if guard.len() >= 1024 {
        guard.clear();
    }
    guard.insert((ticket.store, ticket.serial), (id_base, layout));
}

fn take_compiled_ic_layout(
    ticket: TierUpTicket,
    expected_base: u32,
) -> Vec<crate::lookups::compact_ic::FunctionIcLayout> {
    let Some(map) = COMPILED_IC_LAYOUTS.get() else {
        return Vec::new();
    };
    match map.lock().unwrap().remove(&(ticket.store, ticket.serial)) {
        Some((stashed_base, layout)) if stashed_base == expected_base => layout,
        _ => Vec::new(),
    }
}

static COMPILED_IC_LAYOUTS: OnceLock<std::sync::Mutex<StashedIcLayoutMap>> = OnceLock::new();

fn compiled_ic_layouts() -> &'static std::sync::Mutex<StashedIcLayoutMap> {
    COMPILED_IC_LAYOUTS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

impl CompiledTierUp {
    pub fn ticket(&self) -> TierUpTicket { self.ticket }
}

impl TierUpRequest {
    /// Monotonic opening time when OFFSCRIPT_TIER_STATS is enabled.
    pub fn opened_at(&self) -> Option<std::time::Instant> { self.opened_at }

    pub fn ticket(&self) -> TierUpTicket {
        self.ticket
    }
    pub fn functions(&self) -> usize {
        self.ids.len()
    }

    /// Whether this batch belongs to a linked ES module.
    pub fn is_module(&self) -> bool {
        self.request.program.scripts.first().is_some_and(|script| script.module)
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
        let (unit, dependencies, ic_layout) = crate::units::on_compiler_thread(|| {
            self.frontend_with_layout(&*crate::units::runtime_metadata(self.variant, self.options)?)
        })?;
        let compiled = self.compile_native(unit, dependencies, &ic_layout, engine, native);
        stash_compiled_ic_layout(self.ticket, self.request.id_base, ic_layout);
        compiled
    }

    fn full_tier(&self) -> bool { self.request.program.batch_full_tier(self.request.batch) }

    /// A previous run's batch: its relocatable unit and mapped native code.
    fn load_cached(&self, engine: &wasmtime::Engine) -> Option<CompiledTierUp> {
        let cache = self.cache.as_ref().filter(|_| self.cached)?;
        let param_digest = crate::param_feedback::hint_digest_snapshot(&self.request.param_feedback);
        let load = |digest: [u8; 32]| cache.load_batch(engine, &self.ids, self.full_tier(), digest, || {
            crate::units::tier_up_cache::Entry {
                ids: self.ids.clone(), batches: self.batches.clone(), heat: self.heat,
                param_digest: digest, param_tags: Box::default(),
            }
        });
        // Always prefer exact code. Only try a different compatible profile
        // once, then compile from live observations without importing hints.
        let (matched, (unit, module)) = load(param_digest).map(|hit| (param_digest, hit)).or_else(|| {
            let prior = self.replay_digest.filter(|&digest| digest != param_digest)?;
            let loaded = load(prior)?;
            if tier_stats() {
                eprintln!("offscript-tier-partial-replay: {}", serde_json::json!({
                    "ticket": self.ticket.serial, "functions": self.ids.len(),
                    "observed": self.request.param_feedback.len()}));
            }
            Some((prior, loaded))
        })?;
        if tier_stats() {
            eprintln!("offscript-tier-up-cached: {}", serde_json::json!({
                "ticket": self.ticket.serial, "functions": self.ids.len(), "ids": self.ids,
                "wasm": unit.wasm.len(), "data": unit.data.len(), "text": module.text().len()}));
        }
        // Continue training under the record that matched. Its group was
        // remembered when it was first stored. The live observations describe
        // only an exact match; code for another profile is not published.
        #[cfg(feature = "adaptive-codegen")]
        let publish = if self.learn && matched == param_digest && module.offscript_block_counters().is_some() {
            learn::admit_cached(unit.wasm.len()).map(|permit| learn::Publish::register(
                cache, self.cache_entry(matched), self.full_tier(), matched, &unit.wasm, &module, permit,
            ))
        } else { None };
        #[cfg(not(feature = "adaptive-codegen"))]
        let _ = matched;
        Some(CompiledTierUp {
            #[cfg(feature = "adaptive-codegen")]
            publish,
            ticket: self.ticket, unit, module, cached: true, whole: None })
    }

    /// The stored unit of the whole planned group, when only part of it is
    /// hot. A miss costs the plan and at most one record read, on the worker
    /// that then compiles the hot part.
    fn load_group(&mut self, engine: &wasmtime::Engine, exact: &str) -> Option<CompiledTierUp> {
        if !self.xm_targets.is_empty() || !self.harvested_ics.is_empty() { return None; }
        let group = self.whole.take().filter(|_| self.cached)?;
        // A still-cold target can be local to the cached group, even when
        // the smaller request would have bound it later.
        let inside = if late::enabled() { group.ids.as_slice() } else { &[] };
        let (unit, module, cache) = self.cache.as_ref()?.load_group(engine, exact, &group.batches, &group.ids,
            |profile| profile.serves(&self.request, &self.ids, inside))?;
        let profile = cache.profile()?.clone();
        if tier_stats() {
            eprintln!("offscript-tier-up-cached: {}", serde_json::json!({
                "ticket": self.ticket.serial, "functions": group.ids.len(), "ids": group.ids, "hot": self.ids.len(),
                "wasm": unit.wasm.len(), "data": unit.data.len(), "text": module.text().len()}));
        }
        // Continue training under the record just read: `cache` names it and
        // keeps its profile, whatever the digest here. This entry describes
        // the whole unit, never the hot part.
        #[cfg(feature = "adaptive-codegen")]
        let publish = if self.learn && module.offscript_block_counters().is_some() {
            learn::admit_cached(unit.wasm.len()).map(|permit| learn::Publish::register(
                &cache, crate::units::tier_up_cache::Entry {
                    heat: self.heat, ids: group.ids.clone(), batches: group.batches.clone(),
                    param_digest: [0; 32], param_tags: Box::default(),
                }, self.full_tier(), [0; 32], &unit.wasm, &module, permit,
            ))
        } else { None };
        let others = group.ids.iter().copied().filter(|id| self.ids.binary_search(id).is_err()).collect();
        // Only a whole unit needs this, so other cache hits load no metadata.
        let builtins = crate::units::runtime_metadata(self.variant, self.options).ok()
            .and_then(|runtime| Some(runtime.code_entries().ok()?.object_codes().clone()));
        Some(CompiledTierUp {
            #[cfg(feature = "adaptive-codegen")]
            publish,
            ticket: self.ticket, unit, module, cached: true,
            whole: Some(Box::new(WholeUnit { group, others, profile, builtins })) })
    }

    /// This batch's index entry for `param_digest`, the live observations' digest.
    fn cache_entry(&self, param_digest: [u8; 32]) -> crate::units::tier_up_cache::Entry {
        let param_tags = if !self.worker_cache && !self.portable && param_digest != [0; 32] && self.ids.len() > 1 {
            self.ids.iter().map(|id| self.request.param_feedback.get(id)
                .map_or(0, |params| crate::param_feedback::hint_tags(params))).collect()
        } else { Box::default() };
        crate::units::tier_up_cache::Entry {
            heat: self.heat, ids: self.ids.clone(), batches: self.batches.clone(),
            param_digest, param_tags,
        }
    }

    fn frontend(
        &self,
        runtime: &crate::units::Runtime,
    ) -> Result<(crate::units::DynamicUnit, Vec<(u32, Vec<u8>)>)> {
        let (unit, deps, _) = self.frontend_with_layout(runtime)?;
        Ok((unit, deps))
    }

    fn frontend_with_layout(
        &self,
        runtime: &crate::units::Runtime,
    ) -> Result<(
        crate::units::DynamicUnit,
        Vec<(u32, Vec<u8>)>,
        Vec<crate::lookups::compact_ic::FunctionIcLayout>,
    )> {
        if self.portable {
            let (unit, deps) = runtime.compile_visit_tier_up(&self.request, &self.ids)?;
            Ok((unit, deps, Vec::new()))
        } else {
            runtime.compile_background_tier_up(
                &self.request,
                &self.ids,
                self.cache.is_some(),
                &self.plans,
                &self.reads,
                &self.xm_targets,
                &self.xm_inlines,
                (!self.harvested_ics.is_empty()).then_some(&self.harvested_ics),
            )
        }
    }

    /// Hash and open the cache only on the compiler worker. Demand batches
    /// have now coalesced and all scalar-entry proofs have been collected.
    /// A stale retry still publishes the corrected record but must neither
    /// read the rejected code nor join another worker loading it.
    fn prepare_worker_cache(&mut self, engine: &wasmtime::Engine) -> Option<String> {
        if !self.worker_cache || self.cache.is_some() { return None; }
        let module = self.is_module();
        let Some(mut cache) = crate::units::tier_up_cache::Identity::new(
            engine, self.variant, self.options, &self.request.program, self.request.id_base,
            module.then(|| crate::units::tier_up_cache::names_end(&self.request.names)),
        ) else {
            // No worker can read a plan without a cache. Finish this lookup
            // so later demand in this module need not wait for it.
            if let Some(groups) = &self.groups {
                groups.value.get_or_init(Default::default);
            }
            return None;
        };
        #[cfg(feature = "adaptive-codegen")]
        if self.learn { cache.bind_learning(); }
        cache.link_runtime = self.link_runtime.clone();
        if module {
            // Built-ins without frontend lowering cannot affect the unit.
            // Drop those observations before naming *and* compiling it so a
            // sibling that reached the threshold earlier can share the work.
            let calls = &mut self.request.call_feedback;
            if calls.values().flatten().any(|site| crate::call_feedback::native_code(site.target).is_some())
                && let Ok(runtime) = crate::units::runtime_metadata(self.variant, self.options)
                && let Ok(entries) = runtime.code_entries()
            {
                entries.object_codes().retain_module_sites(calls);
            }
            if let Some(peers) = self.peers.take() { self.adopt_observations(&mut cache, &peers); }
            // A group's profile describes its own functions only, not a
            // clone's calls, cross-module targets, or harvested shape constants.
            let own = (!crate::spec_inline::chain::enabled()
                || self.request.call_feedback.keys().all(|id| self.ids.binary_search(id).is_ok()))
                && self.xm_targets.is_empty()
                && self.harvested_ics.is_empty();
            // Fold the sorted cross-module target descriptors, any inlined
            // cross-module candidate bodies, and any harvested Tier-2 constant
            // own-shape IC snapshots into the batch's module_feedback digest
            // without mutating tier_up_cache.rs: insert 160-bit SHA-256 markers
            // into compiled_call_targets in disjoint tag ranges for
            // bind_module_batch, then immediately remove them.
            let xm_markers = xm_cache_markers(&self.xm_targets, &self.xm_inlines);
            let ic_markers = harvested_ic_cache_markers(&self.harvested_ics);
            if let Some(markers) = xm_markers {
                self.request.compiled_call_targets.extend(markers);
            }
            if let Some(markers) = ic_markers {
                self.request.compiled_call_targets.extend(markers);
            }
            cache.bind_module_batch(&self.request, &self.plans, &self.reads, self.groups.is_some() && self.batches.len() > 1 && own);
            if let Some(markers) = xm_markers {
                for marker in markers { self.request.compiled_call_targets.remove(&marker); }
            }
            if let Some(markers) = ic_markers {
                for marker in markers { self.request.compiled_call_targets.remove(&marker); }
            }
            if let Some(groups) = &self.groups {
                let live = groups.value.get_or_init(|| cache.live_groups(self.request.program.batches(), groups.shared.as_deref()));
                // Before compiling: another Store that is about to dispatch
                // some of these functions can still wait for this unit.
                if let GroupSource::Live(live) = live { live.claim(&self.batches); }
            }
        }
        let flight = (module && self.cached).then(|| cache.record_name(
            &self.ids, self.full_tier(), crate::param_feedback::hint_digest_snapshot(&self.request.param_feedback),
        ));
        self.cache = Some(Arc::new(cache));
        flight
    }

    /// Workers that promote the same functions seldom have observed quite the
    /// same: one has taken a branch that another has not, or knows a name by
    /// another address. Such observations are only hints. Take those of the
    /// first worker to ask for this unit if they cover most of ours, so that
    /// both get the same code.
    fn adopt_observations(&mut self, cache: &mut crate::units::tier_up_cache::Identity, peers: &BatchPlans) {
        use crate::units::tier_up_cache::Observations;
        let markers = xm_cache_markers(&self.xm_targets, &self.xm_inlines);
        self.request.compiled_call_targets.extend(markers.into_iter().flatten());
        cache.bind_module_batch(&self.request, &self.plans, &Default::default(), false);
        for marker in markers.into_iter().flatten() { self.request.compiled_call_targets.remove(&marker); }
        let unit = cache.record_name(&self.ids, self.full_tier(), [0; 32]);
        let own = Observations {
            harvested: self.harvested_ics.clone(),
            reads: std::mem::take(&mut self.reads),
            params: std::mem::take(&mut self.request.param_feedback),
        };
        let shared = peers.observations(unit, own);
        self.harvested_ics = shared.harvested.clone();
        self.reads = shared.reads.clone();
        self.request.param_feedback = shared.params.clone();
    }

    fn compile_on_worker(
        &self,
        engine: &wasmtime::Engine,
        reclaim: Option<fn() -> bool>,
        native: impl FnOnce(&wasmtime::Engine, &[u8], bool) -> Result<wasmtime::Module>,
    ) -> Result<CompiledTierUp> {
        crate::load_timings::mark("tier worker start");
        if self.consolidates && let Some(runtime) = &self.link_runtime {
            back_runtime_with_huge_pages(runtime);
        }
        if let Some(hit) = self.load_cached(engine) { return Ok(hit); }
        let stats = tier_stats();
        let started = stats.then(thread_cpu_ms);
        let (unit, dependencies, ic_layout) = {
            let runtime = crate::units::runtime_metadata(self.variant, self.options)?;
            if let Some(reclaim) = reclaim {
                runtime.release_preparation_memory(reclaim);
            }
            self.frontend_with_layout(&runtime)
        }?;
        crate::load_timings::mark("tier frontend done");
        let frontend = started.map(|started| thread_cpu_ms() - started);
        let (wasm, data, names) = (unit.wasm.len(), unit.data.len(), unit.names.len());
        let compiled = self.compile_native(unit, dependencies, &ic_layout, engine, native);
        stash_compiled_ic_layout(self.ticket, self.request.id_base, ic_layout);
        crate::load_timings::mark("tier native done");
        if let (Some(started), Some(frontend), Ok(compiled)) = (started, frontend, &compiled) {
            eprintln!("offscript-tier-up-compile: {}", serde_json::json!({
                "ticket": self.ticket.serial, "functions": self.ids.len(), "ids": self.ids,
                "wasm": wasm, "data": data, "names": names, "text": compiled.module.text().len(),
                "frontend_ms": frontend, "native_ms": thread_cpu_ms() - started - frontend,
            }));
        }
        compiled
    }

    /// Compile code that counts its blocks. The cache must hold it, since
    /// that is where `learn` finds the Wasm to compile again; otherwise the
    /// caller compiles ordinary code.
    #[cfg(feature = "adaptive-codegen")]
    fn compile_counted(&self, unit: &Arc<ScriptUnit>, engine: &wasmtime::Engine) -> Option<(wasmtime::Module, Arc<learn::Publish>)> {
        let cache = self.cache.as_ref().filter(|_| self.learn)?;
        let (counted, permit) = learn::instrument(engine, &unit.wasm)?;
        let param_digest = crate::param_feedback::hint_digest_snapshot(&self.request.param_feedback);
        let entry = self.cache_entry(param_digest);
        // Stored with zero counts, so that a run too short to lay it out again
        // still saves its compiles.
        let mapped = cache.store_counted(&entry, self.full_tier(), param_digest, unit, counted, self.groups.is_some());
        learn::stored(mapped.is_some());
        let mapped = mapped?;
        let publish = learn::Publish::register(cache, entry, self.full_tier(), param_digest, &unit.wasm, &mapped, permit);
        Some((mapped, publish))
    }

    fn compile_native(
        &self, unit: crate::units::DynamicUnit, mut dependencies: Vec<(u32, Vec<u8>)>,
        ic_layout: &[crate::lookups::compact_ic::FunctionIcLayout],
        engine: &wasmtime::Engine,
        native: impl FnOnce(&wasmtime::Engine, &[u8], bool) -> Result<wasmtime::Module>,
    ) -> Result<CompiledTierUp> {
        if !ic_layout.is_empty() {
            append_ic_layout_dependency(ic_layout, &mut dependencies);
        }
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
        #[cfg(feature = "adaptive-codegen")]
        if let Some((module, publish)) = self.compile_counted(&unit, engine) {
            return Ok(CompiledTierUp { publish: Some(publish), ticket: self.ticket, module, unit, cached: false, whole: None });
        }
        let mut module = native(engine, &unit.wasm, true)?;
        ensure!(wasmtime::Engine::same(module.engine(), engine), "tier-up compiler returned a module for a different Engine");
        if let Some(cache) = &self.cache {
            let param_digest = crate::param_feedback::hint_digest_snapshot(&self.request.param_feedback);
            let entry = self.cache_entry(param_digest);
            let mapped = cache.store(&entry, self.full_tier(), param_digest, &unit, &module, self.groups.is_some());
            // Install the published file's mapping and free the compiler's
            // anonymous copy of the same image.
            if let Some(mapped) = mapped { module = mapped; }
        }
        Ok(CompiledTierUp {
            #[cfg(feature = "adaptive-codegen")]
            publish: None,
            ticket: self.ticket, module, unit, cached: false, whole: None })
    }
}

/// The runtime's hot functions come first in its code (see
/// `docs/runtime-layout-training.md`) and take a little over 2 MiB.
const HOT_RUNTIME_BYTES: usize = 4 << 20;

/// Put the hot part of the runtime on huge pages, once per process. Requests
/// spread over hundreds of its 4 KiB pages, far more than the instruction TLB
/// holds. This costs private memory, so only do it for a process that keeps
/// running the same code, and it takes milliseconds, so only on a compiler
/// thread. `OFFSCRIPT_HUGE_RUNTIME=0` turns it off.
fn back_runtime_with_huge_pages(runtime: &wasmtime::Module) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if std::env::var_os("OFFSCRIPT_HUGE_RUNTIME").is_some_and(|value| value == "0") { return; }
        let started = std::time::Instant::now();
        let bytes = runtime.offscript_use_huge_pages(HOT_RUNTIME_BYTES);
        if tier_stats() {
            eprintln!("offscript-tier-huge-runtime: {}", serde_json::json!({
                "bytes": bytes, "ms": started.elapsed().as_secs_f64() * 1000.0}));
        }
    });
}

/// Units have some 15 MiB of code in a large application.
const HUGE_UNIT_BYTES: usize = 32 << 20;

/// Put the code of units on huge pages, for the same reason and on the same
/// terms as the runtime's. Units keep coming, so this is called repeatedly, and
/// each time it only looks at the pieces that changed. `OFFSCRIPT_HUGE_UNITS=0`
/// turns it off.
fn back_units_with_huge_pages(engine: &wasmtime::Engine) {
    if std::env::var_os("OFFSCRIPT_HUGE_UNITS").is_some_and(|value| value == "0") { return; }
    let started = std::time::Instant::now();
    let bytes = engine.offscript_use_huge_pages(HUGE_UNIT_BYTES);
    if tier_stats() {
        eprintln!("offscript-tier-huge-units: {}", serde_json::json!({
            "bytes": bytes, "ms": started.elapsed().as_secs_f64() * 1000.0}));
    }
}

/// Encode 160 bits of SHA-256 over `xm_targets` and `xm_inlines` into 8
/// disjoint `u32` markers (`0xf000_0000..0xf080_0000`) so
/// `tier_up_cache::Identity::bind_module_batch` distinguishes any two units
/// with different cross-module link tables or inlined candidate source bodies.
fn xm_cache_markers(
    xm_targets: &[crate::call_feedback::CrossModuleTarget],
    xm_inlines: &[crate::spec_inline::CrossModuleInlineSource],
) -> Option<[u32; 8]> {
    if xm_targets.is_empty() { return None; }
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(b"offscript-xm-targets-v2\0");
    digest.update((xm_targets.len() as u32).to_le_bytes());
    for xm in xm_targets {
        digest.update(xm.script_identity.0.to_le_bytes());
        digest.update(xm.script_identity.1.to_le_bytes());
        digest.update(xm.local_id.to_le_bytes());
        digest.update(xm.expected_arguments.to_le_bytes());
        digest.update([u8::from(xm.arrow), u8::from(xm.construct)]);
    }
    digest.update((xm_inlines.len() as u32).to_le_bytes());
    for inl in xm_inlines {
        digest.update((inl.slot as u32).to_le_bytes());
        digest.update(inl.script_identity.0.to_le_bytes());
        digest.update(inl.script_identity.1.to_le_bytes());
        digest.update(inl.local_id.to_le_bytes());
        digest.update(inl.expected_arguments.to_le_bytes());
        digest.update([u8::from(inl.strict), u8::from(inl.undefined_constant), u8::from(inl.module)]);
        digest.update((inl.source.len() as u32).to_le_bytes());
        digest.update(inl.source.as_bytes());
    }
    let bytes: [u8; 32] = digest.finalize().into();
    let mut markers = [0u32; 8];
    for (i, slot) in markers.iter_mut().enumerate() {
        let bit_at = i * 20;
        let byte = bit_at / 8;
        let shift = bit_at % 8;
        let word = u32::from_le_bytes([
            bytes[byte],
            bytes[byte + 1],
            bytes[byte + 2],
            bytes.get(byte + 3).copied().unwrap_or(0),
        ]);
        *slot = 0xf000_0000 | ((i as u32) << 20) | ((word >> shift) & 0x000f_ffff);
    }
    Some(markers)
}

const IC_LAYOUT_DEP_TAG: u32 = 0x8000_0040;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum HarvestedDepKind {
    OwnData,
    Getter,
    ProtoData,
    Absent,
}

fn harvested_kind_tag(kind: crate::lookups::compact_ic::HarvestedKind) -> u8 {
    use crate::lookups::compact_ic::HarvestedKind::*;
    match kind { OwnData => 1, OwnGetter => 2, ProtoData => 3, ProtoGetter => 4, Absent => 5 }
}

fn append_ic_layout_dependency(
    ic_layout: &[crate::lookups::compact_ic::FunctionIcLayout],
    dependencies: &mut Vec<(u32, Vec<u8>)>,
) {
    let Ok(fn_count) = u16::try_from(ic_layout.len()) else { return };
    if fn_count == 0 {
        return;
    }
    let mut payload = Vec::with_capacity(4 + ic_layout.len() * 24);
    payload.extend_from_slice(&fn_count.to_le_bytes());
    for fn_layout in ic_layout {
        let Ok(site_count) = u16::try_from(fn_layout.sites.len()) else { return };
        payload.extend_from_slice(&fn_layout.local_id.to_le_bytes());
        payload.extend_from_slice(&site_count.to_le_bytes());
        for site in &fn_layout.sites {
            let Ok(name_len) = u16::try_from(site.name_bytes.len()) else { return };
            let kind_tag = match site.kind {
                crate::lookups::compact_ic::IcSiteKind::Read => 1u8,
                crate::lookups::compact_ic::IcSiteKind::Store => 2u8,
                crate::lookups::compact_ic::IcSiteKind::Method => 3u8,
            };
            payload.extend_from_slice(&site.rel_offset.to_le_bytes());
            payload.push(kind_tag);
            payload.extend_from_slice(&name_len.to_le_bytes());
            payload.extend_from_slice(&site.name_bytes);
            let Some((words, form)) = site.constant else {
                payload.push(0);
                continue;
            };
            payload.push(harvested_kind_tag(form.kind));
            payload.extend_from_slice(&words.to_le_bytes());
            // Slots are below 64.
            payload.extend_from_slice(&[u8::from(form.root), form.slot1 as u8, form.slot2.map_or(u8::MAX, |slot| slot as u8)]);
        }
    }
    dependencies.push((IC_LAYOUT_DEP_TAG, payload));
}

fn decode_ic_layout_dependencies(
    dependencies: &[(u32, Vec<u8>)],
) -> Vec<crate::lookups::compact_ic::FunctionIcLayout> {
    let Some((_, payload)) = dependencies.iter().find(|(tag, _)| *tag == IC_LAYOUT_DEP_TAG) else {
        return Vec::new();
    };
    if payload.len() < 2 {
        return Vec::new();
    }
    let fn_count = u16::from_le_bytes([payload[0], payload[1]]) as usize;
    let mut cur = 2usize;
    let mut out = Vec::with_capacity(fn_count);
    for _ in 0..fn_count {
        let Some(hdr) = payload.get(cur..cur + 6) else { return Vec::new() };
        cur += 6;
        let local_id = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let site_count = u16::from_le_bytes([hdr[4], hdr[5]]) as usize;
        let mut sites = Vec::with_capacity(site_count);
        for _ in 0..site_count {
            let Some(shdr) = payload.get(cur..cur + 7) else { return Vec::new() };
            cur += 7;
            let rel_offset = u32::from_le_bytes([shdr[0], shdr[1], shdr[2], shdr[3]]);
            let kind = match shdr[4] {
                1 => crate::lookups::compact_ic::IcSiteKind::Read,
                2 => crate::lookups::compact_ic::IcSiteKind::Store,
                3 => crate::lookups::compact_ic::IcSiteKind::Method,
                _ => return Vec::new(),
            };
            let name_len = u16::from_le_bytes([shdr[5], shdr[6]]) as usize;
            let Some(name_bytes) = payload.get(cur..cur + name_len) else { return Vec::new() };
            cur += name_len;
            let Some(&tag) = payload.get(cur) else { return Vec::new() };
            cur += 1;
            let constant = if tag == 0 { None } else {
                use crate::lookups::compact_ic::HarvestedKind::*;
                let Some(&[a, b, c, d, root, slot1, slot2]) = payload.get(cur..cur + 7) else { return Vec::new() };
                cur += 7;
                let Some(kind) = [OwnData, OwnGetter, ProtoData, ProtoGetter, Absent].into_iter()
                    .find(|&kind| harvested_kind_tag(kind) == tag) else { return Vec::new() };
                Some((u32::from_le_bytes([a, b, c, d]), crate::lookups::compact_ic::SiteForm {
                    kind, root: root != 0, slot1: slot1.into(), slot2: (slot2 != u8::MAX).then_some(slot2.into()),
                }))
            };
            sites.push(crate::lookups::compact_ic::RecordedIcSite {
                rel_offset,
                kind,
                name_bytes: name_bytes.to_vec(),
                constant,
            });
        }
        out.push(crate::lookups::compact_ic::FunctionIcLayout { local_id, sites });
    }
    out
}

/// Give the sites of a unit that this Store has just linked, at `start`, the
/// shapes for which it has itself seen the property where the code looks. The
/// others keep `NO_SHAPE`: their constant path never runs, and the site works
/// from its cell as in Tier 1. So it does not matter whose unit it is, or what
/// the worker that compiled it had observed.
fn fill_shape_words(
    data: &mut [u8],
    start: u32,
    layout: &[crate::lookups::compact_ic::FunctionIcLayout],
    shapes: &crate::lookups::compact_ic::HarvestedSnapshots,
) -> usize {
    let mut filled = 0;
    for function in layout {
        let Some(own) = shapes.get(&function.local_id) else { continue };
        let mut seen = std::collections::BTreeMap::<_, u16>::new();
        for site in &function.sites {
            let occurrence = seen.entry((site.kind, site.name_bytes.as_slice())).or_default();
            let key = (site.kind, site.name_bytes.clone(), *occurrence);
            *occurrence = occurrence.saturating_add(1);
            let Some((words, form)) = site.constant else { continue };
            let Some(own) = own.get(&key).filter(|own| own.form() == form) else { continue };
            let at = start as usize + words as usize;
            let Some(cells) = data.get_mut(at..at + 8) else { continue };
            for (cell, word) in cells.chunks_exact_mut(4).zip(own.words()) {
                cell.copy_from_slice(&word.to_le_bytes());
            }
            filled += 1;
        }
    }
    filled
}

/// Encode 160 bits of SHA-256 over `harvested_ics` into 8 disjoint `u32`
/// markers (`0xf100_0000..0xf180_0000`) so `tier_up_cache::Identity::bind_module_batch`
/// isolates consolidated Tier-2 super-units with different baked constant-shape ICs.
fn harvested_ic_cache_markers(
    harvested_ics: &crate::lookups::compact_ic::HarvestedSnapshots,
) -> Option<[u32; 8]> {
    if harvested_ics.is_empty() {
        return None;
    }
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(b"offscript-harvested-ics-v3\0");
    digest.update((harvested_ics.len() as u32).to_le_bytes());
    for (&fn_id, sites) in harvested_ics {
        digest.update(fn_id.to_le_bytes());
        digest.update((sites.len() as u32).to_le_bytes());
        for ((kind, name_bytes, occ), own) in sites {
            let kind_tag = match kind {
                crate::lookups::compact_ic::IcSiteKind::Read => 1u8,
                crate::lookups::compact_ic::IcSiteKind::Store => 2u8,
                crate::lookups::compact_ic::IcSiteKind::Method => 3u8,
            };
            let form = own.form();
            digest.update([kind_tag, harvested_kind_tag(form.kind), u8::from(form.root)]);
            digest.update(occ.to_le_bytes());
            digest.update((name_bytes.len() as u32).to_le_bytes());
            digest.update(name_bytes.as_slice());
            digest.update(form.slot1.to_le_bytes());
            digest.update(form.slot2.unwrap_or(-1).to_le_bytes());
        }
    }
    let bytes: [u8; 32] = digest.finalize().into();
    let mut markers = [0u32; 8];
    for (i, slot) in markers.iter_mut().enumerate() {
        let bit_at = i * 20;
        let byte = bit_at / 8;
        let shift = bit_at % 8;
        let word = u32::from_le_bytes([
            bytes[byte],
            bytes[byte + 1],
            bytes[byte + 2],
            bytes.get(byte + 3).copied().unwrap_or(0),
        ]);
        *slot = 0xf100_0000 | ((i as u32) << 20) | ((word >> shift) & 0x000f_ffff);
    }
    Some(markers)
}

fn harvested_own_dep_checks(
    own: crate::lookups::compact_ic::HarvestedOwn,
) -> [(Option<(HarvestedDepKind, i32, u32, u32)>); 2] {
    use crate::lookups::compact_ic::HarvestedKind;
    let Ok(slot1) = u32::try_from(own.slot1) else {
        return [None, None];
    };
    match own.kind {
        HarvestedKind::OwnData => [
            Some((HarvestedDepKind::OwnData, own.shape1, slot1, own.key_offset)),
            own.shape2.and_then(|(s2, sl2)| {
                u32::try_from(sl2)
                    .ok()
                    .map(|u| (HarvestedDepKind::OwnData, s2, u, own.key_offset))
            }),
        ],
        HarvestedKind::OwnGetter => [
            Some((HarvestedDepKind::Getter, own.shape1, slot1, own.key_offset)),
            None,
        ],
        // The site proves from its cell that the prototype chain lacks it too.
        HarvestedKind::Absent => [Some((HarvestedDepKind::Absent, own.shape1, 0, own.key_offset)), None],
        HarvestedKind::ProtoData => [
            Some((HarvestedDepKind::Absent, own.shape1, 0, own.key_offset)),
            own.shape2.and_then(|(ps, pslot)| {
                u32::try_from(pslot)
                    .ok()
                    .map(|u| (HarvestedDepKind::ProtoData, ps, u, own.key_offset))
            }),
        ],
        HarvestedKind::ProtoGetter => [
            Some((HarvestedDepKind::Absent, own.shape1, 0, own.key_offset)),
            own.shape2.and_then(|(ps, pslot)| {
                u32::try_from(pslot)
                    .ok()
                    .map(|u| (HarvestedDepKind::Getter, ps, u, own.key_offset))
            }),
        ],
    }
}

/// Evaluate a batch of `(dep_kind, shape_word, slot, key_offset)` checks in a
/// single pass over the target Store's `fs_property_shape_hints` table,
/// returning the subset of checks that match live `PropertyShape`s.
fn valid_harvested_shape_set<T: crate::embedding::Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>,
    runtime: wasmtime::Instance,
    checks: &[(HarvestedDepKind, i32, u32, u32)],
) -> Result<std::collections::HashSet<(HarvestedDepKind, i32, u32, u32)>> {
    let mut valid = std::collections::HashSet::new();
    if checks.is_empty() {
        return Ok(valid);
    }
    let mut needed: std::collections::HashMap<i32, Vec<(HarvestedDepKind, u32, u32, i32)>> =
        std::collections::HashMap::new();
    for &(dep_kind, shape_word, slot, key_offset) in checks {
        let Ok(expected_key) = i32::try_from(key_offset) else { continue };
        if expected_key <= 0 || slot >= 64 {
            continue;
        }
        if dep_kind == HarvestedDepKind::Absent && shape_word == 1 {
            // Root empty shape (`id == 0`) always has 0 own keys.
            valid.insert((dep_kind, shape_word, slot, key_offset));
            continue;
        }
        if shape_word <= 1 {
            continue;
        }
        let list = needed.entry(shape_word).or_default();
        let entry = (dep_kind, slot, key_offset, expected_key);
        if !list.contains(&entry) {
            list.push(entry);
        }
    }
    if needed.is_empty() {
        return Ok(valid);
    }
    let mut outer = wasmtime::RootScope::new(&mut *store);
    let Some(hints_any) = runtime
        .get_cached_global(&mut outer, export_key!("global/fs_property_shape_hints"))
        .and_then(|g| g.get(&mut outer).any_ref().flatten().copied())
    else {
        return Ok(valid);
    };
    let hints = hints_any.unwrap_array(&outer).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    const SHAPE_KEYS_FIELD: usize = 2;
    const SHAPE_COUNT_FIELD: usize = 3;
    const SHAPE_ID_FIELD: usize = 4;
    const SHAPE_ATTRS_FIELD: usize = 6;
    let element = hints.ty(&outer).map_err(|e| anyhow::anyhow!("{e:#}"))?.element_type();
    let Some(shape_ty) = element.as_val_type().and_then(|ty| ty.as_ref())
        .and_then(|ty| ty.heap_type().as_concrete_struct().cloned())
    else {
        return Ok(valid);
    };
    // Find the wanted shapes without rooting the others: the table holds every
    // shape of the Store, and each `StructRef::field` takes the engine's type
    // registry lock, which the other workers of a server contend for.
    let mut found = Vec::new();
    wasmtime::offscript::gc_array_struct_i32_values(&outer, &hints, &shape_ty, SHAPE_ID_FIELD, |index, id| {
        let shape_word = id.saturating_add(1);
        if needed.contains_key(&shape_word) {
            found.push((index, shape_word));
        }
    })
    .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    for chunk in found.chunks(64) {
        let mut scope = wasmtime::RootScope::new(&mut outer);
        for &(idx, shape_word) in chunk {
            let val = hints.get(&mut scope, idx).map_err(|e| anyhow::anyhow!("{e:#}"))?;
            let Some(shape_any) = val.any_ref().flatten().copied() else { continue };
            let shape = shape_any.unwrap_struct(&scope).map_err(|e| anyhow::anyhow!("{e:#}"))?;
            let Some(reqs) = needed.remove(&shape_word) else { continue };
            let attrs_any = shape
                .field(&mut scope, SHAPE_ATTRS_FIELD)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                .any_ref()
                .flatten()
                .copied();
            let attrs_arr = match attrs_any {
                Some(a) => Some(a.unwrap_array(&scope).map_err(|e| anyhow::anyhow!("{e:#}"))?),
                None => None,
            };
            let count = (shape
                .field(&mut scope, SHAPE_COUNT_FIELD)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                .unwrap_i32()
                & 127) as u32;
            let Some(keys_any) = shape
                .field(&mut scope, SHAPE_KEYS_FIELD)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                .any_ref()
                .flatten()
                .copied()
            else {
                if needed.is_empty() {
                    return Ok(valid);
                }
                continue;
            };
            let keys = keys_any.unwrap_array(&scope).map_err(|e| anyhow::anyhow!("{e:#}"))?;
            let keys_len = keys.len(&scope).map_err(|e| anyhow::anyhow!("{e:#}"))?;
            let attrs_len = match &attrs_arr {
                Some(a) => a.len(&scope).map_err(|e| anyhow::anyhow!("{e:#}"))?,
                None => 0,
            };
            for (dep_kind, slot, key_offset, expected_key) in reqs {
                let ok = match dep_kind {
                    HarvestedDepKind::Absent => {
                        let upper = count.min(keys_len);
                        let mut absent = true;
                        for k_idx in 0..upper {
                            let k = keys
                                .get(&mut scope, k_idx)
                                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                                .unwrap_i32();
                            if k == expected_key {
                                absent = false;
                                break;
                            }
                        }
                        absent
                    }
                    HarvestedDepKind::OwnData => {
                        if attrs_arr.is_some() || slot >= count || slot >= keys_len {
                            false
                        } else {
                            keys.get(&mut scope, slot)
                                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                                .unwrap_i32()
                                == expected_key
                        }
                    }
                    HarvestedDepKind::ProtoData => {
                        if slot >= count || slot >= keys_len {
                            false
                        } else {
                            let key_ok = keys
                                .get(&mut scope, slot)
                                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                                .unwrap_i32()
                                == expected_key;
                            if !key_ok {
                                false
                            } else if let Some(attrs) = &attrs_arr {
                                slot < attrs_len
                                    && (attrs
                                        .get(&mut scope, slot)
                                        .map_err(|e| anyhow::anyhow!("{e:#}"))?
                                        .unwrap_i32()
                                        & 24)
                                        == 0
                            } else {
                                true
                            }
                        }
                    }
                    HarvestedDepKind::Getter => {
                        if slot >= count || slot >= keys_len {
                            false
                        } else if let Some(attrs) = &attrs_arr {
                            slot < attrs_len
                                && keys
                                    .get(&mut scope, slot)
                                    .map_err(|e| anyhow::anyhow!("{e:#}"))?
                                    .unwrap_i32()
                                    == expected_key
                                && (attrs
                                    .get(&mut scope, slot)
                                    .map_err(|e| anyhow::anyhow!("{e:#}"))?
                                    .unwrap_i32()
                                    & 24)
                                    != 0
                        } else {
                            false
                        }
                    }
                };
                if ok {
                    valid.insert((dep_kind, shape_word, slot, key_offset));
                }
            }
            if needed.is_empty() {
                return Ok(valid);
            }
        }
    }
    Ok(valid)
}

/// Verify that every baked `(dep_kind, shape_word, slot, key_offset)` in a
/// consolidated Tier-2 unit matches an actual `PropertyShape` in the target
/// Store's `fs_property_shape_hints` table.
/// `OFFSCRIPT_TIER_STATS=1`: one line per tier-up compile and install.
pub(super) fn tier_stats() -> bool {
    static STATS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STATS.get_or_init(|| std::env::var_os("OFFSCRIPT_TIER_STATS").is_some())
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
        .offscript()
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
        .offscript_mut()
        .dynamic
        .as_mut()
        .unwrap()
        .background = Some(Queue {
        limit,
        serial: 0,
        crossings: 0,
        deterministic: false,
        node_demand: false,
        node_idle_turns: 0,
        node_turns: 0,
        #[cfg(feature = "adaptive-codegen")]
        observe: None,
        caches: Default::default(),
        plans: None,
        groups: Default::default(),
        group_prefetches: 0,
        planned: Vec::new(),
        closed: Default::default(),
        unplanned: Vec::new(),
        units: Default::default(),
        stable_names: None,
        late: Default::default(),
        consolidate: Default::default(),
        single_unit_promotions: 0,
        in_flight_feedback: Default::default(),
        in_flight_shapes: Default::default(),
        retired_units: Vec::new(),
        retired_checked: None,
        remap: Default::default(),
        acknowledge,
        pending: Vec::new(),
        #[cfg(feature = "http")]
        http_seeded: false,
        #[cfg(feature = "http")]
        http_promotions: None,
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
    let state = caller.data().offscript().dynamic.as_ref().unwrap();
    if state.background.as_ref().is_some_and(|q| q.workers.is_some()) && !state.options.optimize_function_tables {
        return Ok(None);
    }
    if caller
        .data()
        .offscript()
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
        .offscript()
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
        return Ok(Some(caller.data().offscript().dynamic.as_ref().unwrap()
            .background.as_ref().unwrap().acknowledge));
    }
    let heat = tier_stats().then(|| read_u32(memory.data(&*caller), record as usize + 8)).transpose()?;
    // A hot crossing while an HTTP compile is in flight must not open the
    // namespace's disk index on the request thread just to find a duplicate.
    let queue = caller.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
    let duplicate = queue.pending.iter()
        .position(|pending| (pending.origin != Origin::Consolidate || pending.dispatched)
            && pending.base == base && pending.batches.contains(&batch));
    let bytes: usize = if duplicate.is_some() { 0 } else { source_bytes(program, batch) };
    let floor = node_heat_floor(bytes);
    if threshold < floor && queue.node_demand
        && program.scripts.first().is_some_and(|s| s.module)
    {
        let acknowledge = queue.acknowledge;
        memory.write(&mut *caller, record as usize + 12, &floor.to_le_bytes())?;
        return Ok(Some(acknowledge));
    }
    let replay = if duplicate.is_none() {
        cached_batch(caller, memory, directory, base, program, batch)?
    } else {
        None
    };
    let state = caller.data().offscript().dynamic.as_ref().unwrap();
    let queue = state.background.as_ref().unwrap();
    if floor != 0 && threshold == floor && queue.node_demand && replay.is_none()
        && program.scripts.first().is_some_and(|s| s.module)
        && hot_enclosing_function(program, queue, base, id, directory, memory.data(&*caller), floor)
    {
        let acknowledge = queue.acknowledge;
        memory.write(&mut *caller, record as usize + 12, &(floor + floor / 8).to_le_bytes())?;
        return Ok(Some(acknowledge));
    }
    let prefetch = duplicate.is_none() && queue.node_demand && queue.group_prefetches < GROUP_NAMESPACES
        && !queue.groups.contains_key(&base) && program.batches() > 1
        && program.scripts.first().is_some_and(|s| s.module)
        && caller.data().dynamic_disk_cache() && caller.data().module_cache()
        && crate::units::module_cache::enabled() && crate::units::tier_up_cache::enabled()
        && state.lazy_scripts.binary_search_by_key(&base, |s| s.base).is_ok_and(|at| {
            let script = &state.lazy_scripts[at];
            script.share_history && script.dynamic_key.is_none()
        });
    let state = caller
        .data_mut()
        .offscript_mut()
        .dynamic
        .as_mut()
        .unwrap();
    let store_id = state.id;
    let queue = state.background.as_mut().unwrap();
    let acknowledge = queue.acknowledge;
    queue.crossings += 1;
    let window = Window::get();
    // Coalesce queued requests from one namespace, bounded by the batch limit.
    let total: usize = queue
        .pending
        .iter()
        .filter(|pending| pending.origin != Origin::Consolidate)
        .map(|pending| pending.batches.len())
        .sum();
    if duplicate.is_none() && tier_stats() {
        eprintln!("offscript-tier-hot: {}", serde_json::json!({
            "crossing":queue.crossings, "id":id-base, "batch":batch, "threshold":threshold,
            "heat":heat,
        }));
    }
    if let Some(index) = duplicate {
        queue.pending[index].heat = queue.pending[index].heat.saturating_add(256);
    } else if let Some(batches) = replay.filter(|batches| total + batches.len() <= queue.limit) {
        queue.serial += 1;
        queue.pending.push(Pending {
            origin: Origin::Demand,
            heat: u64::from(threshold),
            ticket: TierUpTicket { store: store_id, serial: queue.serial },
            program: program.clone(),
            base,
            batches,
            group: None,
            opened_turn: queue.node_turns,
            dispatched: false,
            opened: queue.crossings,
            bytes: 0,
            opened_at: tier_stats().then_some(entered),
            cached: true,
            cache_rejected: false,
            expired: false,
            late: Vec::new(),
        });
    } else if total < queue.limit {
        queue.node_idle_turns = 0;
        if prefetch && queue.groups.len() < GROUP_NAMESPACES
            && let Some(workers) = &queue.workers
            && let Some((names, _)) = &queue.stable_names
            && let Some(groups) = workers.prefetch_groups(queue.plans.as_ref(), state.variant, state.options, program, base,
                crate::units::tier_up_cache::names_end(names))
        {
            queue.groups.insert(base, groups);
            queue.unplanned.push(base);
            queue.group_prefetches += 1;
        }
        let snapshot = queue.groups.get(&base).and_then(|groups| groups.get()).map(|live| live.current());
        let group = snapshot.as_deref().and_then(|groups| groups.find(batch))
            .filter(|g| usize::from(g.count) <= window.effective_functions(program).min(queue.limit))
            .filter(|&g| snapshot.as_deref().is_some_and(|groups| queue.can_fill(base, groups, g)));
        // A lookup started on the first hot crossing can finish before the
        // second. Adopt its hint for an already queued member in this case.
        if let (Some(groups), Some(group)) = (snapshot.as_deref(), group) {
            for p in &mut queue.pending {
                if p.base == base && !p.dispatched && p.group.is_none() && !p.cache_rejected && !p.expired
                    && p.origin == Origin::Demand && p.batches.iter().all(|&b| groups.find(b) == Some(group))
                {
                    p.group = Some(group);
                    break;
                }
            }
        }
        if let Some(pending) = queue
            .pending
            .iter_mut()
            .find(|pending| pending.base == base && pending.group == group && !pending.cached && !pending.cache_rejected
                && pending.origin == Origin::Demand && !pending.dispatched && window.room(pending))
        {
            pending.heat = pending.heat.saturating_add(u64::from(threshold));
            pending.batches.push(batch);
            pending.bytes += bytes;
        } else {
            queue.serial += 1;
            queue.pending.push(Pending {
                origin: Origin::Demand,
                heat: u64::from(threshold),
                ticket: TierUpTicket {
                    store: store_id,
                    serial: queue.serial,
                },
                program: program.clone(),
                base,
                batches: vec![batch],
                group,
                opened_turn: queue.node_turns,
                dispatched: false,
                opened: queue.crossings,
                bytes,
                opened_at: tier_stats().then_some(entered),
                cached: false,
                cache_rejected: false,
                expired: false,
                late: Vec::new(),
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
            .offscript_mut()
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
    if caller.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().manual.is_some() { visit::checkpoint(caller)?; }
    // In non-Node managed mode, enqueue quiet fragmented namespaces once enough
    // crossings have elapsed since their last fragment installed.
    {
        let state = caller.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        let store_id = state.id;
        let queue = state.background.as_mut().unwrap();
        if !queue.node_demand && !queue.deterministic && queue.manual.is_none() && queue.workers.is_some() {
            queue.enqueue_quiet_crossing_consolidations(store_id);
        }
    }
    workers::dispatch(caller)?;
    Ok(Some(acknowledge))
}

fn source_bytes(program: &crate::lazy::Program, batch: u32) -> usize {
    program.batch(batch as usize).map_or(0, |ids| ids.iter()
        .filter_map(|id| program.function_span(id as usize)).map(|(start, end)| (end - start) as usize).sum())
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
    // A linked module uses an exact probe on the compiler worker. Never
    // replay the script index or open the disk cache on a hot ESM entry.
    if program.scripts.first().is_some_and(|script| script.module) { return Ok(None); }
    let known = caller.data().offscript().dynamic.as_ref().unwrap()
        .background.as_ref().unwrap().caches.contains_key(&base);
    if !known {
        let state = caller.data().offscript().dynamic.as_ref().unwrap();
        let dynamic = state.eval_key(base);
        let identity = if !state.namespace_shares_history(base) {
                None
            } else if let Some(manual) = &state.background.as_ref().unwrap().manual {
                crate::units::tier_up_cache::Identity::for_visit(manual.history.clone(), caller.data().dynamic_disk_cache(), caller.engine(), state.variant, state.options, program, dynamic)
            } else if dynamic.is_none() && caller.data().dynamic_disk_cache() {
                crate::units::tier_up_cache::Identity::new(caller.engine(), state.variant, state.options, program, base, None)
            } else { None };
        let index = identity.map(|identity| CacheIndex::new(identity, caller.engine(), program));
        caller.data_mut().offscript_mut().dynamic.as_mut().unwrap()
            .background.as_mut().unwrap().caches.insert(base, index);
    }
    let queue = caller.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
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
/// Consolidation tickets never bypass their quiescence gate on `finish` or `full`.
fn dispatchable(queue: &Queue, finish: bool) -> impl Fn(&Pending) -> bool + '_ {
    let window = Window::get();
    // A full queue admits no more siblings: waiting for them only keeps every
    // other hot function interpreted.
    let full = queue.node_demand
        && queue.pending.iter().filter(|p| p.origin != Origin::Consolidate).map(|p| p.batches.len()).sum::<usize>() >= queue.limit;
    move |pending: &Pending| {
        if pending.dispatched { return false; }
        if pending.origin == Origin::Consolidate {
            return window.ready(pending, queue);
        }
        finish || full || window.ready(pending, queue)
    }
}

fn batch_ids(program: &crate::lazy::Program, batches: &[u32]) -> Vec<u32> {
    batches.iter().flat_map(|batch| program.batch(*batch as usize).unwrap().iter()).collect()
}

/// Sort the function list and add every alias. Distinct Scope-layout stubs
/// can share a bytecode header and counter. Install every alias before
/// releasing that header, so a later call cannot compile synchronously.
fn expand_aliases(
    data: &[u8], directory: usize, base: u32, program: &crate::lazy::Program, ids: &mut Vec<u32>,
) -> Result<()> {
    ids.sort_unstable();
    let original = ids.len();
    let header = |id: u32| read_u32(data, directory + (base + id) as usize * 4);
    // Small batches dominate and a single descriptor is common. The
    // common case needs neither a hash table nor a hash per function.
    let mut small = [0; 8];
    let large: Option<std::collections::HashSet<u32>> = if original <= small.len() {
        for (slot, &id) in small.iter_mut().zip(ids.iter()) { *slot = header(id)?; }
        None
    } else {
        Some(ids.iter().copied().map(header).collect::<Result<_>>()?)
    };
    for id in 0..program.functions() as u32 {
        let record = header(id)?;
        if record != 0
            && large.as_ref().map_or_else(|| small[..original].contains(&record), |set| set.contains(&record))
            && ids[..original].binary_search(&id).is_err()
        {
            ids.push(id);
        }
    }
    if ids.len() != original { ids.sort_unstable(); }
    Ok(())
}

/// Every batch of the planned group that `pending` holds only part of, if its
/// unit is stored and no other request can install one of the rest.
fn whole_group(queue: &Queue, pending: &Pending) -> Option<Vec<u32>> {
    if !queue.node_demand || pending.origin != Origin::Demand || pending.cached || pending.cache_rejected { return None; }
    let groups = queue.groups.get(&pending.base)?.get()?.current();
    let group = groups.find(pending.batches[0]).filter(|group| group.named)?;
    if usize::from(group.count) <= pending.batches.len()
        || pending.batches.iter().any(|&batch| groups.find(batch) != Some(group)) { return None; }
    let batches = groups.members(group);
    unclaimed(queue, pending, &batches).then_some(batches)
}

/// Whether nothing but undispatched demand also holds one of `batches`. A
/// request that rejected stored code compiles next, at the same dispatch.
fn unclaimed(queue: &Queue, pending: &Pending, batches: &[u32]) -> bool {
    !queue.pending.iter().any(|other| other.ticket != pending.ticket && other.base == pending.base
        && (other.dispatched || other.cache_rejected || other.origin != Origin::Demand)
        && other.batches.iter().any(|batch| batches.contains(batch)))
}

/// How the workers of a server name a linked module in what they share.
fn shared_namespace(program: &crate::lazy::Program, base: u32, consolidated: bool) -> Option<crate::units::tier_up_cache::Namespace> {
    program.scripts.first().filter(|script| script.module)
        .map(|script| crate::units::tier_up_cache::Namespace { source: script.identity, base, consolidated })
}

/// Compile the same functions as another worker did when most of those that
/// `pending` holds are the same. Returns what is left of them, for a ticket of
/// its own.
fn follow_sibling(queue: &mut Queue, at: usize, data: &[u8], directory: usize) -> Option<Vec<u32>> {
    let pending = &queue.pending[at];
    if pending.origin != Origin::Demand || pending.batches.len() < SHARED_UNIT || pending.group.is_some()
        || pending.cached || pending.cache_rejected { return None; }
    let namespace = shared_namespace(&pending.program, pending.base, false)?;
    let mut own = pending.batches.clone();
    own.sort_unstable();
    let batches = queue.plans.as_ref()?.chunks.join(namespace, &own, |batch| {
        pending.program.batch(batch as usize).is_some_and(|ids| {
            pending.program.batch_full_tier(batch) == pending.program.batch_full_tier(own[0])
                && interpreted(data, directory, pending.base, &ids.iter().collect::<Vec<_>>()).unwrap_or(false)
        }) && unclaimed(queue, pending, &[batch])
    });
    let pending = &mut queue.pending[at];
    let Some(batches) = batches else {
        pending.batches = own;
        return None;
    };
    own.retain(|batch| batches.binary_search(batch).is_err());
    pending.batches = batches;
    (!own.is_empty()).then_some(own)
}

/// Whether a function failed to compile here and stays interpreted.
fn cancelled(data: &[u8], directory: usize, base: u32, id: u32) -> bool {
    read_u32(data, directory + (base + id) as usize * 4)
        .is_ok_and(|record| record != 0 && read_u32(data, record as usize + 12).is_ok_and(|threshold| threshold == u32::MAX))
}

/// Whether all are still interpreted: none installed or cancelled.
fn interpreted(data: &[u8], directory: usize, base: u32, ids: &[u32]) -> Result<bool> {
    for id in ids {
        let record = read_u32(data, directory + (base + id) as usize * 4)?;
        if record == 0 || matches!(read_u32(data, record as usize + 12)?, 0 | u32::MAX) { return Ok(false); }
    }
    Ok(true)
}

/// The spellings of the free names of `ids` that the store's name table
/// (address, count) gained after a snapshot of `known` names. The table only
/// grows, in address order. Copies only what this batch captures.
fn late_names(
    data: &[u8], (table, count): (u32, u32), known: usize, program: &crate::lazy::Program, ids: &[u32],
) -> Result<std::collections::BTreeMap<i32, String>> {
    let mut late = std::collections::BTreeMap::new();
    if count as usize <= known || !program.scripts.iter().any(|s| s.nested) { return Ok(late); }
    let entries = table as usize + 4;
    let rows = data.get(entries + known * 8..entries + count as usize * 8).context("name table out of bounds")?.as_chunks::<8>().0;
    let word = |row: &[u8; 8], at: usize| u32::from_le_bytes([row[at], row[at + 1], row[at + 2], row[at + 3]]);
    let first = word(&rows[0], 0);
    for (key, _) in ids.iter().flat_map(|&id| program.free(id).iter()) {
        if (key as u32) < first { continue; }
        let Ok(row) = rows.binary_search_by_key(&(key as u32), |row| word(row, 0)) else { continue };
        let std::collections::btree_map::Entry::Vacant(entry) = late.entry(key) else { continue };
        let start = key as u32 as usize;
        let text = data.get(start..start + word(&rows[row], 4) as usize * 2).context("name out of bounds")?;
        // An unspelled name keeps the by-name path.
        if let Ok(name) = char::decode_utf16(text.as_chunks::<2>().0.iter().map(|unit| u16::from_le_bytes(*unit)))
            .collect::<std::result::Result<_, _>>() { entry.insert(name); }
    }
    Ok(late)
}

/// Every canonical name's offset, from the request's `names`, the runtime's
/// own table and the entries linked since `names` was read.
fn canonical_offsets<'a>(
    names: &'a [(u32, Vec<u8>)], data: &'a [u8], tables: &NameTables,
) -> std::collections::HashMap<&'a [u8], i32> {
    let mut map: std::collections::HashMap<&[u8], i32> = names
        .iter()
        .filter_map(|(offset, text)| Some((text.as_slice(), i32::try_from(*offset).ok()?)))
        .collect();
    let mut add = |table: usize, from: usize, to: usize| {
        for row in (from..to).map(|index| table + 4 + index * 8) {
            let (Ok(offset), Ok(length)) = (read_u32(data, row), read_u32(data, row + 4)) else { break };
            let start = offset as usize;
            if let (Ok(offset @ 1..), Some(text)) = (i32::try_from(offset), data.get(start..start + length as usize * 2)) {
                map.entry(text).or_insert(offset);
            }
        }
    };
    if tables.table != 0 && let Ok(count) = read_u32(data, tables.table) {
        add(tables.table, 0, count as usize);
    }
    if tables.linked_table != 0 {
        add(tables.linked_table, names.len(), tables.linked_count);
    }
    map
}

fn take_requests<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, limit: usize, finish: bool,
) -> Result<Vec<TierUpRequest>> {
    let mut store = store.as_context_mut();
    if store
        .data()
        .offscript()
        .dynamic
        .as_ref()
        .and_then(|s| s.background.as_ref())
        .is_some_and(|q| !q.retired_units.is_empty())
    {
        let _ = settle_installs(&mut store);
    }
    let started = store
        .data()
        .offscript()
        .lazy_profiles
        .is_some()
        .then(std::time::Instant::now);
    let state = store
        .data()
        .offscript()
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
    let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
    let capture_allowed = queue.manual.is_some() && store.data().share_tier_up_history();
    // Dispatch temporarily owns the workers, so the queue's worker field is
    // empty here. Only listeners that poll between requests can install code.
    #[cfg(feature = "adaptive-codegen")]
    let learn_units = (queue.node_demand || queue.http_seeded) && queue.manual.is_none()
        && store.engine().offscript_supports_block_counters();
    let cache_modules = queue.manual.is_none() && store.data().dynamic_disk_cache()
        && store.data().module_cache() && crate::units::module_cache::enabled()
        && crate::units::tier_up_cache::enabled();
    let stable = queue.manual.is_none().then(|| queue.stable_names.clone()).flatten();
    let (names, names_generation, later) = match stable {
        Some((names, generation)) => (names, generation, name_table(&mut store, runtime, memory)?),
        None => {
            let names = link_names(&mut store, runtime, memory)?;
            let state = store.data_mut().offscript_mut().dynamic.as_mut().unwrap();
            let snapshot = (names, state.names_generation);
            let queue = state.background.as_mut().unwrap();
            if queue.node_demand {
                // Move the compiler view into the stable snapshot. Leaving
                // a second handle in the linker would copy every name when
                // it next appends to the guest table. A dynamic compilation
                // can still materialize its own, current view on demand.
                queue.stable_names = Some(snapshot.clone());
                state.names = None;
            }
            // link_names just read the current table in full.
            (snapshot.0, snapshot.1, (0, 0))
        }
    };
    let data_start = u32::try_from(memory.data_size(&store))?;
    let table_length = runtime
        .get_cached_table(&mut store, export_key!("table/fs_js_code_table"))
        .map_or(0, |t| t.size(&store) as usize);
    let directory = global_i32(&mut store, runtime, RuntimeGlobal::Tier0Directory)? as usize;
    let name_tables = NameTables::read(&mut store, runtime, memory)?;
    let link_runtime = store.engine().offscript_links_imports()
        .then(|| runtime.module(&store).clone());
    let (data, host) = memory.data_and_store_mut(&mut store);
    let state = host.offscript_mut().dynamic.as_mut().unwrap();
    let mut requests = Vec::new();
    let queue = state.background.as_mut().unwrap();
    queue.apply_late_plans();
    queue.coalesce_expired_groups(finish);
    queue.retire_unwarmed_single_unit_promotions(data);
    queue.split_ready_consolidations(data, directory);
    // Construct once. On a Node listener this counts pending batches.
    let mut ready: Vec<_> = {
        let ready = dispatchable(queue, finish);
        queue.pending.iter().enumerate().filter(|(_, p)| ready(p)).map(|(at, _)| at).collect()
    };
    let has_consolidate = ready.iter().any(|&at| queue.pending[at].origin == Origin::Consolidate);
    if queue.manual.is_some() { ready.sort_by_key(|at| std::cmp::Reverse(queue.pending[*at].heat)); }
    if (queue.node_demand && ready.len() > limit) || has_consolidate {
        ready.sort_unstable_by_key(|&at| {
            let p = &queue.pending[at];
            let consolidate = p.origin == Origin::Consolidate;
            let prio = if queue.node_demand {
                std::cmp::Reverse(node_priority(p.heat, p.bytes))
            } else {
                std::cmp::Reverse(0)
            };
            (consolidate, prio, p.ticket.serial)
        });
    }
    #[cfg(feature = "http")]
    if queue.http_promotions.is_some() {
        let added = http::expand_demand(queue, &state.lazy_scripts, data, directory, &ready[..ready.len().min(limit)], cache_modules)?;
        if started.is_some() { queue.totals.requests += added as u64; }
    }
    for &at in ready.iter().take(limit) {
        if let Some(rest) = follow_sibling(queue, at, data, directory) {
            queue.serial += 1;
            let pending = &queue.pending[at];
            let split = Pending {
                origin: Origin::Demand,
                heat: pending.heat,
                ticket: TierUpTicket { store: pending.ticket.store, serial: queue.serial },
                program: pending.program.clone(),
                base: pending.base,
                bytes: rest.iter().map(|&batch| source_bytes(&pending.program, batch)).sum(),
                batches: rest,
                group: None,
                opened_turn: pending.opened_turn,
                dispatched: false,
                opened: pending.opened,
                opened_at: pending.opened_at,
                cached: false,
                cache_rejected: false,
                expired: false,
                late: Vec::new(),
            };
            queue.pending.push(split);
        }
    }
    let queue_caches = &queue.caches;
    for &at in ready.iter().take(limit) {
        let whole = whole_group(queue, &queue.pending[at]);
        let pending = &mut queue.pending[at];
        let mut ids = batch_ids(&pending.program, &pending.batches);
        expand_aliases(data, directory, pending.base, &pending.program, &mut ids)?;
        if tier_stats() {
            let spans: Vec<_> = ids.iter().map(|id| pending.program.function_span(*id as usize)).collect();
            eprintln!("offscript-tier-dispatch: {}", serde_json::json!({
                "ticket":pending.ticket.serial, "opened":pending.opened, "crossing":queue.crossings,
                "base":pending.base, "ids":ids, "spans":spans, "cached":pending.cached, "finish":finish,
            }));
        }
        let linked_at = state.lazy_scripts.binary_search_by_key(&pending.base, |s| s.base).ok();
        let history = queue.manual.as_ref().map(|manual| &manual.history)
            .filter(|_| capture_allowed && linked_at.is_none_or(|at| state.lazy_scripts[at].share_history));
        let source_hash = pending.program.scripts.first().and_then(|script| {
            if !crate::call_feedback::script::enabled() || history.is_none()
                || pending.program.scripts.len() != 1
            {
                return None;
            }
            let linked = &mut state.lazy_scripts[linked_at?];
            linked.dynamic_key.is_none().then(|| *linked.call_feedback_key
                .get_or_insert_with(|| crate::param_feedback::source_hash(&script.text)))
        });
        // Module policy is pinned at link time and can also be withdrawn
        // by the host before dispatch. Generated code is never a module hit.
        let module = pending.program.scripts.first().is_some_and(|s| s.module);
        let (mut call_feedback, mut xm_targets) = if let Some((history, hash)) = history.zip(source_hash) {
            let mut capture = crate::call_feedback::script::Capture::new(history.tracked_script_calls(hash));
            let batch = crate::call_feedback::snapshot_with_script(data, directory, pending.base, &pending.program, &ids, &mut capture);
            history.merge_script_calls(hash, capture.finish());
            (batch, Vec::new())
        } else if module && queue.manual.is_none() && state.lazy_scripts.len() > 1 {
            let namespaces: Vec<_> = state.lazy_scripts.iter()
                .filter(|s| s.dynamic_key.is_none() && s.program.tiered)
                .map(|s| crate::call_feedback::LinkedNamespace { base: s.base, program: &s.program })
                .collect();
            crate::call_feedback::snapshot_with_namespaces(
                data, directory, pending.base, &pending.program, &ids, &namespaces, late::enabled(),
            )
        } else {
            (crate::call_feedback::snapshot(data, directory, pending.base, &pending.program, &ids), Vec::new())
        };
        let mut param_feedback = crate::param_feedback::snapshot(data, directory, pending.base, &ids);
        // For consolidation super-units, merge preserved initial feedback for any
        // function whose Tier-0 feedback cell was cleared or is absent.
        if pending.origin == Origin::Consolidate
            && let Some(saved) = queue.consolidate.get(&pending.base)
        {
            for &id in &ids {
                if let Some(sites) = saved.calls.get(&id) {
                    let entry = call_feedback.entry(id).or_default();
                    for site in sites {
                        if !entry.iter().any(|s| s.offset == site.offset && s.construct == site.construct) {
                            entry.push(site.clone());
                        }
                    }
                }
                if !param_feedback.contains_key(&id)
                    && let Some(params) = saved.params.get(&id)
                {
                    param_feedback.insert(id, params.clone());
                }
            }
        }
        if let Some(history) = history {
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
                        history.record_param_feedback(
                            source_hash.unwrap_or_else(|| crate::param_feedback::source_hash(&script.text)),
                            entries,
                        );
                    }
                }
            }
        }
        if crate::param_feedback::stats() && !param_feedback.is_empty() {
            let num_fns = param_feedback.values().filter(|p| p.iter().any(|k| k.is_number())).count();
            eprintln!(
                "offscript-param-feedback: base={} batch_ids={} recorded={} numeric_fns={}",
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
        // Keep `worker_cache` enabled for `Origin::Consolidate` whenever module
        // caching is active so consolidated Tier-2 super-units retain near-code
        // direct `call rel32` runtime linking (`link_runtime`), adaptive block
        // layout PGO (`learn`), and multi-worker `.tier` VMA sharing while also
        // baking verified zero-memory-load `HarvestedOwn` constant-shape ICs!
        let worker_cache = match pending.origin {
            Origin::Demand | Origin::Consolidate => module,
            #[cfg(feature = "http")]
            Origin::Http { disk_cache } => disk_cache,
        };
        let worker_cache = worker_cache && (!module || cache_modules && linked_at.is_some_and(|at| {
            let script = &state.lazy_scripts[at];
            script.share_history && script.dynamic_key.is_none()
        }));
        let groups = if queue.node_demand && worker_cache && module && !pending.cache_rejected && pending.origin == Origin::Demand {
            if queue.groups.len() < GROUP_NAMESPACES {
                let slot = queue.groups.entry(pending.base);
                if matches!(slot, std::collections::hash_map::Entry::Vacant(_)) { queue.unplanned.push(pending.base); }
                Some(slot.or_insert_with(|| GroupSlot::new(queue.plans.as_ref())).clone())
            } else {
                queue.groups.get(&pending.base).cloned()
            }
        } else { None };
        let index = queue_caches.get(&pending.base).and_then(Option::as_ref);
        let live_origin = matches!(pending.origin, Origin::Demand | Origin::Consolidate);
        // The calls of small callees in other units, so that this unit can
        // inline through them.
        let mut clones = if module && live_origin && queue.manual.is_none() && index.is_none()
            && pending.program.tiered && pending.program.batch_full_tier(pending.batches[0])
            && state.options.optimize_call_arguments && crate::spec_inline::chain::enabled()
        {
            crate::spec_inline::chain::extend(data, directory, pending.base, &pending.program, &ids, &mut call_feedback)
        } else { Vec::new() };
        // Compile a chunk for the calls that the first worker to ask for it
        // has seen, unless they differ much from those here.
        let consolidates = pending.origin == Origin::Consolidate;
        if worker_cache && live_origin && !pending.cache_rejected && !pending.cached
            && (consolidates || pending.batches.len() >= SHARED_UNIT)
            && let Some((plans, namespace)) = queue.plans.as_ref().zip(shared_namespace(&pending.program, pending.base, consolidates))
        {
            let own = crate::units::tier_up_cache::Calls { sites: call_feedback, targets: xm_targets, clones };
            let calls = Arc::unwrap_or_clone(plans.chunks.calls(namespace, &pending.batches, own));
            (call_feedback, xm_targets, clones) = (calls.sites, calls.targets, calls.clones);
        }
        let xm_inlines = if !xm_targets.is_empty()
            && module
            && queue.manual.is_none()
            && index.is_none()
            && pending.program.tiered
            && pending.program.batch_full_tier(pending.batches[0])
            && state.options.optimize_call_arguments
            && crate::spec_inline::xm_inline_enabled()
        {
            let mut slot_counts = std::collections::BTreeMap::<usize, usize>::new();
            for site in call_feedback.values().flatten() {
                if !site.construct
                    && let Some(slot) = crate::call_feedback::xm_slot(site.target)
                    && slot < xm_targets.len()
                {
                    *slot_counts.entry(slot).or_default() += 1;
                }
            }
            let mut ranked: Vec<(std::cmp::Reverse<usize>, usize)> = slot_counts
                .into_iter()
                .map(|(slot, cnt)| (std::cmp::Reverse(cnt), slot))
                .collect();
            ranked.sort_unstable();
            let mut selected = Vec::new();
            let mut total_bytes = 0usize;
            for (_, slot) in ranked {
                if selected.len() >= crate::spec_inline::MAX_XM_INLINE_CANDIDATES {
                    break;
                }
                let xm = &xm_targets[slot];
                let Some(cand) = state
                    .lazy_scripts
                    .iter()
                    .filter(|ns| ns.dynamic_key.is_none() && ns.program.tiered)
                    .find_map(|ns| crate::spec_inline::select_xm_inline_candidate(slot, xm, &ns.program))
                else {
                    continue;
                };
                if total_bytes + cand.source.len() > crate::spec_inline::MAX_XM_INLINE_TOTAL_BYTES {
                    continue;
                }
                total_bytes += cand.source.len();
                selected.push(cand);
            }
            selected.sort_unstable_by_key(|c| c.slot);
            selected
        } else {
            Vec::new()
        };
        let compiled_call_targets: std::collections::BTreeSet<u32> = call_feedback.values().flatten()
            .map(|site| site.target).filter(installed).collect();
        // Train linked application modules only. A worker-owned namespace
        // keeps counted images out of the ordinary script and visit caches.
        #[cfg(feature = "adaptive-codegen")]
        let learn = learn_units && module && worker_cache && index.is_none()
            && linked_at.is_some_and(|at| state.lazy_scripts[at].dynamic_key.is_none());
        // Match the indexed group after expanding aliases. Never change the
        // feedback policy of linked modules, visits or speculative HTTP work.
        let replay_digest = if pending.cached && !pending.cache_rejected && queue.manual.is_none()
            && !worker_cache && !module && pending.origin == Origin::Demand
        {
            index.and_then(|index| index.by_batch.get(&pending.batches[0])?.iter().rev()
                .map(|&at| &index.entries[at])
                .find(|entry| entry.ids == ids && entry.batches == pending.batches)
                .and_then(|entry| entry.compatible_digest(&param_feedback)))
        } else { None };
        // Only live demand/consolidation batches with bound module namespaces. No visit,
        // partial feedback replay, prewarm or history may invent a resume PC.
        let plans = if module && live_origin && queue.manual.is_none()
            && index.is_none() && state.options.optimize_call_arguments
        {
            crate::speculative::snapshot(data, directory, pending.base, &ids, &call_feedback, &compiled_call_targets)
        } else { Default::default() };
        let mut reads = if module && live_origin && queue.manual.is_none()
            && index.is_none() && state.options.optimize_lookups && crate::tier0::read_feedback::enabled()
        {
            crate::tier0::read_feedback::snapshot(data, directory, pending.base, &ids)
        } else { Default::default() };
        let mut harvested_ics = crate::lookups::compact_ic::HarvestedSnapshots::new();
        if pending.origin == Origin::Consolidate
            && let Some(saved) = queue.consolidate.get(&pending.base)
        {
            for &id in &ids {
                if !reads.contains_key(&id)
                    && let Some(saved_reads) = saved.reads.get(&id)
                {
                    reads.insert(id, saved_reads.clone());
                }
            }
            if state.options.optimize_lookups && !saved.fragments.is_empty() {
                // The runtime's own index answers for the few names that the
                // sites use. Without one, read all the names once.
                let canon_names = if name_tables.indexed() { None } else {
                    Some(canonical_offsets(&names, data, &name_tables))
                };
                let canonical = |text: &[u8]| -> Option<i32> {
                    match &canon_names {
                        Some(offsets) => offsets.get(text).copied(),
                        None => i32::try_from(name_tables.find(data, text).ok()??).ok(),
                    }
                };
                let mut seen_fns = std::collections::HashSet::new();
                for frag in saved.fragments.iter().rev() {
                    for fn_layout in &frag.ic_layout {
                        if ids.binary_search(&fn_layout.local_id).is_err()
                            || !seen_fns.insert(fn_layout.local_id)
                        {
                            continue;
                        }
                        let need_hints = crate::tier0::read_feedback::enabled()
                            && !reads.contains_key(&fn_layout.local_id);
                        let mut fn_hints = Vec::new();
                        let mut fn_harvested = std::collections::BTreeMap::new();
                        let mut occ_counts: std::collections::BTreeMap<(crate::lookups::compact_ic::IcSiteKind, &[u8]), u16> =
                            std::collections::BTreeMap::new();
                        for site in &fn_layout.sites {
                            let occ = {
                                let entry = occ_counts.entry((site.kind, site.name_bytes.as_slice())).or_insert(0);
                                let cur = *entry;
                                *entry = entry.saturating_add(1);
                                cur
                            };
                            let Some(cell_at) = (frag.physical_data_start as usize)
                                .checked_add(site.rel_offset as usize)
                            else {
                                continue;
                            };
                            let Some(cell) = data.get(cell_at..cell_at + crate::lookups::SITE_BYTES) else {
                                continue;
                            };
                            if crate::lookups::compact_ic::enabled()
                                && let Some(canon_off) = canonical(site.name_bytes.as_slice())
                                && canon_off > 0
                            {
                                let harvested = match site.kind {
                                    crate::lookups::compact_ic::IcSiteKind::Read => {
                                        crate::lookups::compact_ic::harvest_read_or_method_cell(cell, false)
                                    }
                                    crate::lookups::compact_ic::IcSiteKind::Method => {
                                        crate::lookups::compact_ic::harvest_read_or_method_cell(cell, true)
                                    }
                                    crate::lookups::compact_ic::IcSiteKind::Store => {
                                        crate::lookups::compact_ic::harvest_store_cell(cell)
                                    }
                                };
                                if let Some(mut own) = harvested {
                                    own.key_offset = canon_off as u32;
                                    fn_harvested.insert((site.kind, site.name_bytes.clone(), occ), own);
                                }
                            }
                            if matches!(
                                site.kind,
                                crate::lookups::compact_ic::IcSiteKind::Read
                                    | crate::lookups::compact_ic::IcSiteKind::Method
                            ) && need_hints
                                && let Some(hint) = crate::tier0::read_feedback::hint_from_cell(cell)
                                && !(site.kind == crate::lookups::compact_ic::IcSiteKind::Method
                                    && hint == crate::tier0::read_feedback::Hint::Missing)
                                && let Some(canon_off) = canonical(site.name_bytes.as_slice())
                            {
                                fn_hints.push((canon_off, hint));
                            }
                        }
                        if !fn_harvested.is_empty() {
                            harvested_ics.insert(fn_layout.local_id, fn_harvested);
                        }
                        if !fn_hints.is_empty() {
                            crate::tier0::read_feedback::canonicalize(&mut fn_hints);
                            if !fn_hints.is_empty() {
                                reads.insert(fn_layout.local_id, fn_hints);
                            }
                        }
                    }
                }
            }
        }
        // Snapshot compact initial feedback for demand batches so later
        // super-unit consolidation never loses param/read/call observations.
        let preserve = pending.origin == Origin::Demand
            && consolidate_enabled()
            && queue.manual.is_none()
            && pending.program.tiered
            && (pending.program.batches() > 1 || (single_unit_tier2_enabled() && module))
            && pending.program.batch_full_tier(pending.batches[0])
            && state.options.optimize_function_tables
            && linked_at.is_some_and(|at| state.lazy_scripts[at].dynamic_key.is_none())
            && queue.consolidate.get(&pending.base).map_or(
                queue.consolidate.len() < MAX_CONSOLIDATE_NAMESPACES,
                |entry| entry.consolidations < MAX_CONSOLIDATIONS_PER_BASE,
            );
        if preserve {
            let mut preserved_calls = crate::call_feedback::Snapshot::new();
            for (&id, sites) in &call_feedback {
                if ids.binary_search(&id).is_err() { continue; }
                let local: Vec<_> = sites.iter()
                    .filter(|s| crate::call_feedback::xm_slot(s.target).is_none())
                    .cloned()
                    .collect();
                if !local.is_empty() {
                    preserved_calls.insert(id, local);
                }
            }
            if !preserved_calls.is_empty() || !param_feedback.is_empty() || !reads.is_empty() {
                queue.in_flight_feedback.insert(pending.ticket.serial, PreservedFeedback {
                    calls: preserved_calls,
                    params: param_feedback.clone(),
                    reads: reads.clone(),
                });
            }
        }
        // A stored unit resumes no live bytecode, so it replaces no plan.
        let whole = match whole.filter(|_| worker_cache && plans.is_empty() && reads.is_empty()) {
            Some(batches) => {
                let mut ids = batch_ids(&pending.program, &batches);
                // An installed sibling rules out the whole unit. Check before
                // rescanning the namespace. Aliases share the same header.
                if interpreted(data, directory, pending.base, &ids)? {
                    expand_aliases(data, directory, pending.base, &pending.program, &mut ids)?;
                    Some(Box::new(WholeGroup { batches, ids }))
                } else { None }
            }
            None => None,
        };
        // Name the callees that are still interpreted too, so that this code
        // can bind to them once they are installed.
        pending.late = if module && queue.manual.is_none() && late::enabled() {
            late::targets(data, directory, pending.base, &pending.program, &ids, &call_feedback)
        } else { Vec::new() };
        let late_names = if clones.is_empty() { late_names(data, later, names.len(), &pending.program, &ids)? } else {
            late_names(data, later, names.len(), &pending.program, &[&ids[..], &clones[..]].concat())?
        };
        requests.push(TierUpRequest {
            plans, reads,
            xm_targets,
            xm_inlines,
            harvested_ics: Arc::new(harvested_ics),
            peers: queue.plans.clone().filter(|_| worker_cache && !pending.cache_rejected),
            whole,
            replay_digest,
            ticket: pending.ticket,
            opened_at: pending.opened_at,
            heat: pending.heat,
            portable: queue.manual.is_some() && queue_caches.get(&pending.base).is_some_and(Option::is_some),
            variant: state.variant,
            options: state.options,
            ids,
            batches: pending.batches.clone(),
            cache: index.map(|index| index.identity.clone()),
            worker_cache,
            link_runtime: link_runtime.clone(),
            consolidates: pending.origin == Origin::Consolidate,
            groups,
            #[cfg(feature = "adaptive-codegen")]
            learn,
            cached: (pending.cached || worker_cache) && !pending.cache_rejected,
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
                late_names,
                data_start,
                table_length,
            },
        });
        pending.dispatched = true;
        if queue.node_demand && module && pending.origin == Origin::Demand
            && (queue.units.len() < COUNTED_NAMESPACES || queue.units.contains_key(&pending.base))
        {
            let units = queue.units.entry(pending.base).or_default();
            *units = units.saturating_add(1);
        }
    }
    // The memory/Host borrows above end before these Store-thread queries.
    // Validate any harvested Tier-2 shape specializations against the live
    // Store's `fs_property_shape_hints` in ONE single batched pass across all
    // requests (avoiding O(sites * table_len) reflection scans on the worker).
    {
        let mut all_checks = Vec::new();
        for request in &requests {
            for sites in request.harvested_ics.values() {
                for own in sites.values() {
                    for c in harvested_own_dep_checks(*own).into_iter().flatten() {
                        all_checks.push(c);
                    }
                }
            }
        }
        if !all_checks.is_empty() {
            let valid = valid_harvested_shape_set(&mut store, runtime, &all_checks)
                .unwrap_or_default();
            for request in &mut requests {
                if request.harvested_ics.is_empty() {
                    continue;
                }
                let harvested = Arc::make_mut(&mut request.harvested_ics);
                for sites in harvested.values_mut() {
                    sites.retain(|_, own| {
                        let checks = harvested_own_dep_checks(*own);
                        let mut any = false;
                        for c in checks.into_iter().flatten() {
                            any = true;
                            if !valid.contains(&c) {
                                return false;
                            }
                        }
                        any
                    });
                }
                harvested.retain(|_, sites| !sites.is_empty());
            }
        }
        let queue = store.data_mut().offscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap();
        for request in requests.iter().filter(|request| !request.harvested_ics.is_empty()) {
            queue.in_flight_shapes.insert(request.ticket.serial, request.harvested_ics.clone());
        }
    }
    // Resolve the already-published scalar proof once per distinct installed
    // target, never per JS call. Nothing rooted is attached to a request.
    let peek = runtime.get_cached_typed_func::<i32, i32>(&mut store, export_key!("func/fs_lazy_scalar_code")).ok();
    let construct_peek = requests.iter().any(|r| !r.request.compiled_construct_targets.is_empty())
        .then(|| runtime.get_cached_typed_func::<i32, i32>(&mut store, export_key!("func/fs_lazy_construct_scalar_code")).ok()).flatten();
    for (request, at) in requests.iter_mut().zip(ready) {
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
        // Neither proof query runs guest JavaScript or changes the queue.
        // Borrow the pending list in place, once the Store calls have ended.
        let late_count = if late::enabled() {
            let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
            let pending = &queue.pending[at];
            debug_assert!(pending.ticket == request.ticket);
            request.request.compiled_call_targets.extend(pending.late.iter().copied());
            pending.late.len()
        } else { 0 };
        if let Some(installed) = installed {
            let mut counts = serde_json::Map::new();
            counts.insert("late_targets".into(), serde_json::json!(late_count));
            counts.insert("xm_targets".into(), serde_json::json!(request.xm_targets.len()));
            for key in ["sites", "arrows", "cross_module", "outside_batch", "already_compiled", "outside_arrow", "outside_uncompiled", "outside_no_scalar", "outside_scalar_ready", "outside_construct_ready"] {
                counts.insert(key.into(), serde_json::json!(0));
            }
            for site in request.request.call_feedback.values().flatten() {
                let target = &site.target;
                let mut add = |key: &str| {
                    let value = counts.entry(key).or_insert(serde_json::json!(0));
                    *value = serde_json::json!(value.as_u64().unwrap() + 1);
                };
                add("sites");
                if let Some(slot) = crate::call_feedback::xm_slot(*target) {
                    add("cross_module");
                    if request.xm_targets.get(slot).is_some_and(|xm| xm.arrow) { add("arrows"); }
                    continue;
                }
                let arrow = request.request.program.function(*target as usize).is_some_and(|f| f.candidate.kind == jawsm::lazy::LazyKind::Arrow);
                let outside = request.ids.binary_search(target).is_err();
                if arrow { add("arrows"); }
                if outside {
                    add("outside_batch");
                    if installed.contains(target) { add("already_compiled"); }
                    add(if arrow && !request.request.compiled_call_targets.contains(target) { "outside_arrow" }
                        else if !installed.contains(target) && !request.request.compiled_call_targets.contains(target) { "outside_uncompiled" }
                        else if site.construct && request.request.compiled_construct_targets.contains(target) { "outside_construct_ready" }
                        else if !request.request.compiled_call_targets.contains(target) { "outside_no_scalar" } else { "outside_scalar_ready" });
                }
            }
            eprintln!("offscript-call-feedback: {}", serde_json::Value::Object(counts));
            eprintln!("offscript-call-entry-snapshot: {}", serde_json::json!({"queries": queries, "failures": failures, "cpu_ms": query_cpu}));
        }
    }
    if let Some(started) = started {
        store.data_mut().offscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap().totals.snapshot_ms +=
            started.elapsed().as_secs_f64() * 1e3;
    }
    Ok(requests)
}

pub fn take_tier_up_totals<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>,
) -> TierUpTotals {
    store
        .data_mut()
        .offscript_mut()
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
    let Some(state) = store.data_mut().offscript_mut().dynamic.as_mut() else {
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
    queue.in_flight_feedback.remove(&ticket.serial);
    queue.in_flight_shapes.remove(&ticket.serial);
    let pending = queue.pending.remove(index);
    if pending.origin == Origin::Consolidate {
        return true;
    }
    queue.close(pending.base, &pending.program, &pending.batches);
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

/// Forget a dispatched request whose result was discarded without being
/// installed (`settle_tier_up_compiles`). Unlike cancellation, its functions
/// keep their finite polling threshold, so a later hot entry requests them
/// again; the queue entry, its program and its batch-limit share are released.
pub(super) fn release_tier_up<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    ticket: TierUpTicket,
) -> bool {
    let mut store = store.as_context_mut();
    let Some(state) = store.data_mut().offscript_mut().dynamic.as_mut() else { return false };
    if state.id != ticket.store { return false; }
    let Some(queue) = &mut state.background else { return false };
    let Some(index) = queue.pending.iter().position(|p| p.ticket == ticket) else { return false };
    if let Some(manual) = &mut queue.manual { manual.cancel(ticket); }
    queue.in_flight_feedback.remove(&ticket.serial);
    queue.in_flight_shapes.remove(&ticket.serial);
    // Keep FIFO dispatch order for the remaining requests.
    queue.pending.remove(index);
    true
}

/// An immutable artifact cache is not an instantiated namespace owner. Cancel
/// ordinary namespaces with no live Function/frame; stale worker results already
/// return false from install. No guest callback is executed.
pub(super) fn retire_namespaces<T:crate::embedding::Host>(store:&mut impl wasmtime::AsContextMut<Data=T>,dead:&std::collections::HashSet<u32>) {
    if dead.is_empty(){return;}
    let tickets:Vec<_>=store.as_context().data().offscript().dynamic.as_ref().and_then(|s|s.background.as_ref())
        .map(|q|q.pending.iter().filter(|p|dead.contains(&p.base)).map(|p|p.ticket).collect()).unwrap_or_default();
    for ticket in tickets {cancel_tier_up(store,ticket);}
    if let Some(queue)=store.as_context_mut().data_mut().offscript_mut().dynamic.as_mut().and_then(|s|s.background.as_mut()) {
        queue.caches.retain(|base,_|!dead.contains(base));
        queue.groups.retain(|base,_|!dead.contains(base));
        queue.planned.retain(|(base,_)|!dead.contains(base));
        queue.closed.retain(|base,_|!dead.contains(base));
        queue.unplanned.retain(|base|!dead.contains(base));
        queue.units.retain(|base,_|!dead.contains(base));
        queue.consolidate.retain(|base,_|!dead.contains(base));
        queue.retired_units.retain(|unit|!dead.contains(&unit.base));
        queue.late.retire(dead);
    }
}

/// Instances just released: stop learning their layouts and drop late waiters.
#[cfg(feature = "adaptive-codegen")]
pub(super) fn release_instances<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, gone: &[wasmtime::Instance],
) {
    if let Some(queue) = store.as_context_mut().data_mut().offscript_mut().dynamic.as_mut()
        .and_then(|state| state.background.as_mut())
    {
        if let Some(learning) = queue.observe.as_mut() {
            learning.release(gone);
        }
        queue.late.release(gone);
        queue.retired_units.retain(|unit| !gone.contains(&unit.instance));
        for entry in queue.consolidate.values_mut() {
            entry.fragments.retain(|frag| !gone.contains(&frag.instance));
        }
    }
}

/// Read the published `(id, code, flags)` records from `$fs_lazy_bodies` for `ids`.
fn read_lazy_bodies<T: crate::embedding::Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>,
    runtime: wasmtime::Instance,
    base: u32,
    ids: &[u32],
) -> Result<Vec<(u32, u32, u32)>> {
    let mut out = Vec::with_capacity(ids.len());
    let mut scope = wasmtime::RootScope::new(&mut *store);
    let Some(directory) = runtime
        .get_cached_global(&mut scope, export_key!("global/fs_lazy_bodies"))
        .and_then(|g| g.get(&mut scope).any_ref().flatten().copied())
    else {
        return Ok(out);
    };
    let directory = directory.unwrap_array(&scope).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let dir_len = directory.len(&scope).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    for &id in ids {
        let Some(global_id) = base.checked_add(id) else { continue };
        let page_idx = global_id >> 6;
        if page_idx >= dir_len { continue; }
        let page_val = directory.get(&mut scope, page_idx).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let Some(page_any) = page_val.any_ref().flatten().copied() else { continue };
        let page = page_any.unwrap_array(&scope).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let slot = global_id & 63;
        if slot >= page.len(&scope).map_err(|e| anyhow::anyhow!("{e:#}"))? { continue; }
        let raw = page.get(&mut scope, slot).map_err(|e| anyhow::anyhow!("{e:#}"))?.unwrap_i64() as u64;
        if raw != 0 {
            let packed = raw - 1;
            out.push((id, packed as u32, (packed >> 32) as u32));
        }
    }
    Ok(out)
}

/// Add bodies replaced by a consolidated unit to those whose closures still
/// wait. One replaced again meanwhile goes straight to the last code: the
/// code in between can be released with its unit.
fn supersede(waiting: &mut CodeRemap, replaced: CodeRemap) {
    for entry in waiting.values_mut() {
        if let Some(&(code, _, flags)) = replaced.get(&entry.0) {
            (entry.0, entry.2) = (code, flags);
        }
    }
    waiting.extend(replaced);
}

/// Whether to look again for the closures that kept a retired unit when the
/// `(minor, full)` collection counts were `checked`. They can only disappear
/// in a collection. Collectors that do not count report zeros.
fn recheck_retired(checked: Option<(u64, u64)>, (minor, full): (u64, u64)) -> bool {
    checked.is_none_or(|(minors, fulls)| {
        (minor, full) == (0, 0) || full != fulls || minor.wrapping_sub(minors) >= RETIRED_RECHECK_MINORS
    })
}

/// Copy `CODE_TABLES[new_code]` into `CODE_TABLES[old_code]` for every
/// superseded body whose ABI contract matches, so callers that hold the old
/// index run the consolidated code. Returns the number of copied elements.
fn copy_consolidated_entries<T: crate::embedding::Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>,
    runtime: wasmtime::Instance,
    remap: &CodeRemap,
) -> usize {
    let mut copied = 0usize;
    let contract_mask = !crate::call_protocol::BINDING_BITS;
    let tables: Vec<_> = CODE_TABLES
        .iter()
        .filter_map(|&key| runtime.get_cached_table(&mut *store, key))
        .collect();
    for (&old_code, &(new_code, old_flags, new_flags)) in remap {
        if (old_flags as i32 & contract_mask) != (new_flags as i32 & contract_mask) {
            continue;
        }
        for table in &tables {
            if let Some(val) = table.get(&mut *store, u64::from(new_code))
                && table.set(&mut *store, u64::from(old_code), val).is_ok()
            {
                copied += 1;
            }
        }
    }
    copied
}

/// Finish the consolidations installed since the last call: point the live
/// closures of superseded bodies at the new code (keeping protocol, leaf and
/// binding marks exact), and between guest turns release the superseded
/// instances whose code no live closure uses. Both need every live closure,
/// so one walk of the heap serves both and every unit installed together.
/// Until then the old code keeps working: its instances are still there.
/// Returns `(rewritten closures, released instances)`.
fn settle_installs<T: crate::embedding::Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>,
) -> Result<(usize, usize)> {
    if !tier_stats() {
        return settle_installs_now(store);
    }
    let codes = store.data().offscript().dynamic.as_ref().and_then(|s| s.background.as_ref()).map_or(0, |q| q.remap.len());
    let started = thread_cpu_ms();
    let settled = settle_installs_now(store)?;
    if codes != 0 || settled != (0, 0) {
        eprintln!("offscript-tier-settle: {}", serde_json::json!({
            "remapped_codes": codes, "remapped_closures": settled.0, "retired_units": settled.1,
            "ms": thread_cpu_ms() - started,
        }));
    }
    Ok(settled)
}

fn settle_installs_now<T: crate::embedding::Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>,
) -> Result<(usize, usize)> {
    let Some(state) = store.data_mut().offscript_mut().dynamic.as_mut() else { return Ok((0, 0)) };
    let runtime = state.runtime;
    let Some(queue) = state.background.as_mut() else { return Ok((0, 0)) };
    let mut remap = std::mem::take(&mut queue.remap);
    let retired = !queue.retired_units.is_empty();
    let checked = queue.retired_checked;
    if remap.is_empty() && !retired {
        return Ok((0, 0));
    }
    let (_, _, _, _, minor, full) = wasmtime::AsContext::as_context(&*store).gc_heap_quick_stats();
    let release = retired
        && recheck_retired(checked, (minor, full))
        && wasmtime::WasmBacktrace::force_capture(&*store).frames().is_empty()
        && global_i32(&mut *store, runtime, RuntimeGlobal::Tier0Top)? == 0;
    if remap.is_empty() && !release {
        return Ok((0, 0));
    }
    let function_ty = runtime
        .get_cached_func(&mut *store, export_key!("func/fs_function_with_site"))
        .and_then(|f| f.ty(&*store).params().next())
        .and_then(|v| v.as_ref()?.heap_type().as_concrete_struct().cloned());
    let Some(function_ty) = function_ty else { return Ok((0, 0)) };
    let is_i32 = |field: usize| {
        use wasmtime::{StorageType, ValType};
        function_ty.field(field).is_some_and(|f| matches!(f.element_type(), StorageType::ValType(ValType::I32)))
    };
    if !is_i32(FUNCTION_CODE_FIELD) {
        return Ok((0, 0));
    }
    if function_ty.fields().len() != 9 || !is_i32(6) || !is_i32(7) {
        remap.clear();
    }
    // One mark per code index between the lowest and the highest one asked
    // about, so that a closure costs one load.
    const REWRITE: u8 = 1;
    const LIVE: u8 = 2;
    let (first, mut marks) = {
        let units = &store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().retired_units;
        let ranges = units.iter().filter(|_| release).map(|unit| unit.code.clone())
            .chain(remap.keys().map(|&code| code..code + 1));
        let (first, end) = ranges.fold((u32::MAX, 0), |(first, end), range| (first.min(range.start), end.max(range.end)));
        (first, vec![0u8; end.saturating_sub(first) as usize])
    };
    for code in remap.keys() {
        marks[(code - first) as usize] = REWRITE;
    }
    let mark_live = |marks: &mut [u8], code: i32| {
        if let Some(mark) = marks.get_mut((code as u32).wrapping_sub(first) as usize) {
            *mark |= LIVE;
        }
    };
    let mut rewritten = 0usize;
    if !remap.is_empty() {
        let mut scope = wasmtime::RootScope::new(&mut *store);
        // Root only the closures to rewrite: a server holds thousands of others.
        let found = wasmtime::offscript::gc_heap_exact_struct_refs_where(
            &mut scope, &function_ty, FUNCTION_CODE_FIELD,
            |code| match marks.get_mut((code as u32).wrapping_sub(first) as usize) {
                Some(&mut REWRITE) => true,
                Some(mark) => { *mark |= LIVE; false }
                None => false,
            },
        )
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let Some(found) = found else { return Ok((0, 0)) };
        const PLAIN_MASK: i32 = crate::call_protocol::PLAIN | crate::call_protocol::AGNOSTIC;
        for item in found {
            let Some(func) = item.any_ref().flatten().and_then(|r| r.as_struct(&scope).ok().flatten()) else { continue };
            let old_code = func.field(&mut scope, FUNCTION_CODE_FIELD)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                .unwrap_i32() as u32;
            let Some(&(new_code, _old_flags, new_flags)) = remap.get(&old_code) else { continue };
            func.set_field(&mut scope, FUNCTION_CODE_FIELD, wasmtime::Val::I32(new_code as i32))
                .map_err(|e| anyhow::anyhow!("{e:#}"))?;
            mark_live(&mut marks, new_code as i32);
            let old_strict = func.field(&mut scope, 7)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                .unwrap_i32();
            let new_strict = (old_strict & !PLAIN_MASK) | ((new_flags as i32) & PLAIN_MASK);
            if new_strict != old_strict {
                func.set_field(&mut scope, 7, wasmtime::Val::I32(new_strict))
                    .map_err(|e| anyhow::anyhow!("{e:#}"))?;
            }
            let old_builtin = func.field(&mut scope, 6)
                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                .unwrap_i32();
            let mut new_builtin = if (new_flags as i32) & crate::call_protocol::LEAF != 0 {
                old_builtin | crate::call_protocol::LEAF_BUILTIN
            } else {
                old_builtin & !crate::call_protocol::LEAF_BUILTIN
            };
            if new_strict & 16 != 0 {
                new_builtin = (new_builtin & !crate::call_protocol::BINDING_BUILTIN)
                    | (((new_flags as i32) >> 4) & crate::call_protocol::BINDING_BUILTIN);
            }
            if new_builtin != old_builtin {
                func.set_field(&mut scope, 6, wasmtime::Val::I32(new_builtin))
                    .map_err(|e| anyhow::anyhow!("{e:#}"))?;
            }
            rewritten += 1;
        }
    }
    if !release {
        return Ok((rewritten, 0));
    }
    // The walk above saw every closure, unless functions can have subtypes.
    if remap.is_empty() || !function_ty.finality().is_final() {
        let walked = wasmtime::offscript::gc_heap_struct_i32_queries(
            &*store,
            &mut [(&function_ty, FUNCTION_CODE_FIELD, &mut |code| mark_live(&mut marks, code))],
        )
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        if !walked {
            return Ok((rewritten, 0));
        }
    }
    let candidates: Vec<wasmtime::Instance> = {
        let state = store.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        let active = &state.script_instances;
        let queue = state.background.as_mut().unwrap();
        // Drop any entry already released by `release_unused_script_units`.
        queue.retired_units.retain(|u| active.iter().any(|(inst, _, _)| *inst == u.instance));
        queue.retired_checked = Some((minor, full));
        let mut out = Vec::new();
        for unit in &queue.retired_units {
            let codes = (unit.code.start - first) as usize..(unit.code.end - first) as usize;
            if marks[codes].iter().all(|mark| mark & LIVE == 0) && !out.contains(&unit.instance) {
                out.push(unit.instance);
            }
        }
        out
    };
    if candidates.is_empty() {
        return Ok((rewritten, 0));
    }
    let clear: Vec<_> = CODE_TABLES
        .iter()
        .filter_map(|&key| runtime.get_cached_table(&mut *store, key))
        .collect();
    // SAFETY: between guest turns (empty backtrace, Tier0Top == 0); no live
    // `$Function` holds a code index in any candidate's range; Wasmtime checks
    // stacks and GC funcref references before releasing each instance.
    let released = unsafe { wasmtime::offscript::release_instances(&mut *store, &candidates, &clear) }
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let gone: Vec<_> = candidates
        .into_iter()
        .zip(released)
        .filter_map(|(inst, ok)| ok.then_some(inst))
        .collect();
    if !gone.is_empty() {
        let offscript = store.data_mut().offscript_mut();
        offscript.stacks.forget_code();
        let state = offscript.dynamic.as_mut().unwrap();
        state.script_instances.retain(|(inst, _, _)| !gone.contains(inst));
        if let Some(queue) = state.background.as_mut() {
            #[cfg(feature = "adaptive-codegen")]
            if let Some(learning) = queue.observe.as_mut() {
                learning.release(&gone);
            }
            queue.late.release(&gone);
            queue.retired_units.retain(|unit| !gone.contains(&unit.instance));
            for entry in queue.consolidate.values_mut() {
                entry.fragments.retain(|frag| !gone.contains(&frag.instance));
            }
        }
    }
    Ok((rewritten, gone.len()))
}

/// Whether a unit with more functions than `ticket` asked for can still be
/// linked. The others may have been compiled or collected feedback since the
/// request, and the entries that the code calls directly must be published in
/// this Store: it would call them the slow way for good.
fn whole_unit_fits<T: crate::embedding::Host>(
    store: &mut wasmtime::StoreContextMut<'_, T>, runtime: wasmtime::Instance, memory: wasmtime::Memory,
    ticket: TierUpTicket, whole: &WholeUnit,
) -> Result<bool> {
    let directory = global_i32(&mut *store, runtime, RuntimeGlobal::Tier0Directory)? as usize;
    let data = memory.data(&*store);
    let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
    let Some(pending) = queue.pending.iter().find(|p| p.ticket == ticket) else { return Ok(false) };
    let (base, program) = (pending.base, &pending.program);
    if !unclaimed(queue, pending, &whole.group.batches)
        || !interpreted(data, directory, base, &whole.group.ids)? { return Ok(false); }
    // Those that got hot meanwhile wait in the queue.
    let hot: std::collections::HashSet<u32> = queue.pending.iter().filter(|p| p.base == base && p.ticket != ticket)
        .flat_map(|p| &p.batches).filter(|batch| whole.group.batches.contains(batch))
        .flat_map(|&batch| program.batch(batch as usize).unwrap().iter()).collect();
    let seen = Observed::read(data, directory, base, program, &whole.others, whole.builtins.as_ref());
    if !whole.others.iter().all(|id| whole.profile.accepts(*id, hot.contains(id), &seen)) { return Ok(false); }
    let functions = program.functions();
    // Only a recorded, ordinary call to another unit can bind later.
    // A target inside this group has no external entry to bind.
    let later = if late::enabled() {
        whole.profile.late_targets().filter(|&target| {
            whole.group.ids.binary_search(&target).is_err()
                && program.function(target as usize).is_some()
                && late::waiting(data, directory, base, target)
        }).take(late::TARGETS_PER_UNIT).collect::<std::collections::BTreeSet<_>>()
    } else { Default::default() };
    for (targets, name, bind_later) in [(&whole.profile.calls, export_key!("func/fs_lazy_scalar_code"), true),
        (&whole.profile.constructs, export_key!("func/fs_lazy_construct_scalar_code"), false)] {
        if targets.is_empty() { continue; }
        let Ok(peek) = runtime.get_cached_typed_func::<i32, i32>(&mut *store, name) else { return Ok(false) };
        for &target in targets {
            if target as usize >= functions { return Ok(false); }
            if bind_later && later.contains(&target) { continue; }
            let Some(index) = base.checked_add(target) else { return Ok(false) };
            if !peek.call(&mut *store, index as i32).is_ok_and(|code| code >= 0) { return Ok(false); }
        }
    }
    Ok(true)
}

/// Install at a host safe point on the Store's owning thread. Returns false for
/// cancelled, already installed or foreign-realm tickets without touching Wasm.
/// A linking/trap error requires discarding the realm, as for dynamic linking.
pub fn install_tier_up<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    compiled: CompiledTierUp,
) -> Result<bool> {
    let mut store = store.as_context_mut();
    let installed = install_unsettled(&mut store, compiled)?;
    if installed {
        settle_installs(&mut store)?;
    }
    Ok(installed)
}

/// `install_tier_up` without the heap walk that ends it, for a caller that
/// installs several units: it must call `settle_installs` after the last one.
fn install_unsettled<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    compiled: CompiledTierUp,
) -> Result<bool> {
    let mut store = store.as_context_mut();
    let started = store
        .data()
        .offscript()
        .lazy_profiles
        .is_some()
        .then(std::time::Instant::now);
    let state = store
        .data()
        .offscript()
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
    let is_consolidate = pending.origin == Origin::Consolidate;
    let module = pending.program.scripts.first().is_some_and(|script| script.module);
    if !state.options.optimize_function_tables {
        ensure!(global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top)? == 0,
            "unindexed tier-up installs between guest turns");
    }
    // Like synchronous lazy compilation, this only publishes future entries.
    // Active tier-0 register windows and suspended continuations are untouched.
    if compiled.cached {
        // A stored batch may embed canonical-name offsets that this store
        // assigned differently: verify them before linking, or compile it
        // afresh for this Store.
        let memory = runtime.get_cached_memory(&mut store, export_key!("memory")).context("runtime memory")?;
        let name_deps = compiled.unit.dependencies.iter().filter(|(offset, _)| *offset != IC_LAYOUT_DEP_TAG)
            .map(|(offset, text)| (*offset, text.as_slice()));
        let fits = match &compiled.whole {
            Some(whole) => whole_unit_fits(&mut store, runtime, memory, compiled.ticket, whole)?,
            None => true,
        };
        let valid = fits && validate_native_names(&mut store, runtime, memory, std::iter::empty(), name_deps)?;
        if !valid {
            let queue = store.data_mut().offscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap();
            if let Some(pending) = queue.pending.iter_mut().find(|p| p.ticket == compiled.ticket) {
                pending.cached = false;
                pending.cache_rejected = true;
                pending.dispatched = false;
            }
            if tier_stats() { eprintln!("offscript-tier-up-cached: {{\"ticket\":{},\"stale\":true}}", compiled.ticket.serial); }
            return Ok(false);
        }
    }
    if store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().is_some_and(|q| q.manual.is_none() && q.stable_names.is_none()) {
        let memory = runtime.get_cached_memory(&mut store, export_key!("memory")).context("runtime memory")?;
        let names = link_names(&mut store, runtime, memory)?;
        let state = store.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        let generation = state.names_generation;
        let queue = state.background.as_mut().unwrap();
        queue.stable_names = Some((names, generation));
        if queue.node_demand { state.names = None; }
    }
    // For consolidation super-units, capture published `(id, code, flags)` BEFORE
    // `entry` overwrites `$fs_lazy_bodies` so we can atomically remap live closures.
    let (consolidate_ids, old_bodies) = if is_consolidate {
        let memory = runtime.get_cached_memory(&mut store, export_key!("memory")).context("runtime memory")?;
        let directory = global_i32(&mut store, runtime, RuntimeGlobal::Tier0Directory)? as usize;
        let (program, batches) = {
            let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
            let pending = queue.pending.iter().find(|p| p.ticket == compiled.ticket).unwrap();
            (pending.program.clone(), pending.batches.clone())
        };
        let mut ids = batch_ids(&program, &batches);
        expand_aliases(memory.data(&store), directory, base, &program, &mut ids)?;
        let old = read_lazy_bodies(&mut store, runtime, base, &ids)?;
        (ids, old)
    } else {
        (Vec::new(), Vec::new())
    };
    let unit_physical_data_start = {
        let memory = runtime.get_cached_memory(&mut store, export_key!("memory")).context("runtime memory")?;
        let mem_data_start = u32::try_from(memory.data_size(&store))?;
        let key_table = compiled
            .module
            .imports()
            .any(|import| import.module() == "offscript:unit" && import.name() == "fs_unit_key_table");
        let aligned_bytes = compiled.unit.data.len().checked_add(3).context("unit data size overflow")? & !3;
        let key_bytes = if key_table {
            compiled.unit.names.len().checked_mul(4).context("unit key table size overflow")?
        } else {
            0
        };
        let bytes = aligned_bytes.checked_add(key_bytes).context("unit data size overflow")?;
        let (arena_start, arena_end) = super::arena_bounds(&mut store, runtime)?;
        super::aligned_lazy_start(arena_start, arena_end, bytes)
            .filter(|_| arena_end <= mem_data_start)
            .unwrap_or(mem_data_start)
    };
    let mut compiled_ic_layout = take_compiled_ic_layout(compiled.ticket, base);
    if compiled_ic_layout.is_empty() {
        compiled_ic_layout = decode_ic_layout_dependencies(&compiled.unit.dependencies);
    }
    let stats = tier_stats().then(thread_cpu_ms);
    let entry = link_tier_up_unit(&mut store, &compiled.unit, &compiled.module, base)?;
    let known_shapes = {
        let memory = runtime.get_cached_memory(&mut store, export_key!("memory")).context("runtime memory")?;
        let (data, host) = memory.data_and_store_mut(&mut store);
        let queue = host.offscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap();
        queue.in_flight_shapes.remove(&compiled.ticket.serial)
            .map_or(0, |shapes| fill_shape_words(data, unit_physical_data_start, &compiled_ic_layout, &shapes))
    };
    #[cfg(test)]
    TEST_KNOWN_SHAPES.with(|n| n.set(known_shapes));
    let mut preseeded_ic_cells = 0usize;
    if is_consolidate && !compiled_ic_layout.is_empty() {
        let memory = runtime.get_cached_memory(&mut store, export_key!("memory")).context("runtime memory")?;
        let (mem_data, host) = memory.data_and_store_mut(&mut store);
        if let Some(saved) = host
            .offscript()
            .dynamic
            .as_ref()
            .and_then(|s| s.background.as_ref())
            .and_then(|q| q.consolidate.get(&base))
        {
            for new_fn in &compiled_ic_layout {
                let Some((old_data_start, old_fn)) = saved.fragments.iter().rev().find_map(|frag| {
                    frag.ic_layout
                        .iter()
                        .find(|f| f.local_id == new_fn.local_id)
                        .map(|f| (frag.physical_data_start, f))
                }) else {
                    continue;
                };
                let mut old_sites = std::collections::BTreeMap::<
                    (crate::lookups::compact_ic::IcSiteKind, &[u8], u16),
                    u32,
                >::new();
                let mut old_occ = std::collections::BTreeMap::<
                    (crate::lookups::compact_ic::IcSiteKind, &[u8]),
                    u16,
                >::new();
                for s in &old_fn.sites {
                    let occ = {
                        let e = old_occ.entry((s.kind, s.name_bytes.as_slice())).or_insert(0);
                        let c = *e;
                        *e = e.saturating_add(1);
                        c
                    };
                    old_sites.insert((s.kind, s.name_bytes.as_slice(), occ), s.rel_offset);
                }
                let mut new_occ = std::collections::BTreeMap::<
                    (crate::lookups::compact_ic::IcSiteKind, &[u8]),
                    u16,
                >::new();
                for s in &new_fn.sites {
                    let occ = {
                        let e = new_occ.entry((s.kind, s.name_bytes.as_slice())).or_insert(0);
                        let c = *e;
                        *e = e.saturating_add(1);
                        c
                    };
                    let Some(&old_rel) = old_sites.get(&(s.kind, s.name_bytes.as_slice(), occ)) else {
                        continue;
                    };
                    if (s.rel_offset as usize)
                        .checked_add(crate::lookups::SITE_BYTES)
                        .is_none_or(|end| end > compiled.unit.data.len())
                    {
                        continue;
                    }
                    let (Some(old_at), Some(new_at)) = (
                        (old_data_start as usize).checked_add(old_rel as usize),
                        (unit_physical_data_start as usize).checked_add(s.rel_offset as usize),
                    ) else {
                        continue;
                    };
                    let Some(src_slice) = mem_data.get(old_at..old_at + crate::lookups::SITE_BYTES) else {
                        continue;
                    };
                    let mut buf = [0u8; crate::lookups::SITE_BYTES];
                    buf.copy_from_slice(src_slice);
                    if let Some(dst_slice) = mem_data.get_mut(new_at..new_at + crate::lookups::SITE_BYTES)
                        && dst_slice.iter().all(|&b| b == 0)
                        && crate::lookups::compact_ic::preseed_scalar_cell(&buf, dst_slice)
                    {
                        preseeded_ic_cells += 1;
                    }
                }
            }
        }
    }
    #[cfg(feature = "adaptive-codegen")]
    learn::track(&mut store, &compiled);
    let linked = stats.map(|started| thread_cpu_ms() - started);
    let strict = global_i32(&mut store, runtime, RuntimeGlobal::StrictMode)?;
    let result = entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]);
    set_global_i32(&mut store, runtime, RuntimeGlobal::StrictMode, strict as u32)?;
    result.map_err(|e| anyhow::anyhow!("{e:#}"))?;
    if let (Some(started), Some(linked)) = (stats, linked) {
        let generated = store.data().offscript().dynamic.as_ref().unwrap().eval_key(base).is_some();
        eprintln!("offscript-tier-up-install: {}", serde_json::json!({
            "ticket": compiled.ticket.serial, "base": base, "module": module, "generated": generated, "link_ms": linked, "run_ms": thread_cpu_ms() - started - linked,
            "data": compiled.unit.data.len(), "names": compiled.unit.names.len(), "shapes": known_shapes,
            "since_open_ms": opened_at.map_or(0., |at| at.elapsed().as_secs_f64() * 1e3), "cached": compiled.cached,
        }));
    }
    let (remapped_codes, copied_tables) = if is_consolidate && !old_bodies.is_empty() {
        let new_bodies = read_lazy_bodies(&mut store, runtime, base, &consolidate_ids)?;
        let new_map: std::collections::HashMap<u32, (u32, u32)> = new_bodies
            .into_iter()
            .map(|(id, code, flags)| (id, (code, flags)))
            .collect();
        let mut remap = CodeRemap::new();
        for (id, old_code, old_flags) in old_bodies {
            if let Some(&(new_code, new_flags)) = new_map.get(&id)
                && old_code != new_code
            {
                remap.insert(old_code, (new_code, old_flags, new_flags));
            }
        }
        let copied = copy_consolidated_entries(&mut store, runtime, &remap);
        let codes = remap.len();
        supersede(&mut store.data_mut().offscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap().remap, remap);
        (codes, copied)
    } else {
        (0, 0)
    };
    let state = store.data_mut().offscript_mut().dynamic.as_mut().unwrap();
    let store_id = state.id;
    let is_eval = state.eval_key(base).is_some();
    let optimize_function_tables = state.options.optimize_function_tables;
    let queue = state.background.as_mut().unwrap();
    let preserved = queue.in_flight_feedback.remove(&compiled.ticket.serial);
    let at = queue
        .pending
        .iter()
        .position(|p| p.ticket == compiled.ticket)
        .unwrap();
    let mut pending = queue.pending.remove(at);
    let mut whole_profile = None;
    if let Some(whole) = compiled.whole {
        if late::enabled() && module { whole_profile = Some(whole.profile); }
        // A member that got hot since the request has its code now.
        let batches = whole.group.batches;
        queue.forget_waiting(base, &batches);
        pending.batches = batches;
    }
    if is_consolidate {
        // Another worker's chunk can hold functions that were not promoted
        // here, or that wait for a compiler since the request.
        let installed = queue.consolidate.get(&base).map_or(&[][..], |entry| &entry.batches);
        let fresh: Vec<_> = pending.batches.iter().copied().filter(|batch| installed.binary_search(batch).is_err()).collect();
        if !fresh.is_empty() {
            queue.forget_waiting(base, &fresh);
            queue.close(base, &pending.program, &fresh);
            if let Some(entry) = queue.consolidate.get_mut(&base) {
                entry.batches.extend(fresh);
                entry.batches.sort_unstable();
            }
        }
    } else {
        // Another worker's unit can hold functions that wait here.
        queue.forget_waiting(base, &pending.batches);
        queue.close(base, &pending.program, &pending.batches);
    }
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
        store.data_mut().offscript_mut().record_linked_lazy_batch(
            pending.base,
            *batch,
            pending.program.batches(),
        );
    }
    // Linking recorded the new unit last. Only follow this exact module.
    let unit_entry = store.data().offscript().dynamic.as_ref().unwrap().script_instances.last()
        .map(|(instance, range, _)| (*instance, range.clone()))
        .filter(|(instance, _)| wasmtime::Module::same(instance.module(&store), &compiled.module));
    let unit = unit_entry.as_ref().map(|(instance, _)| *instance);
    if late::enabled() {
        let mut late = if module { std::mem::take(&mut pending.late) } else { Vec::new() };
        if module && let Some(profile) = whole_profile {
            // The larger unit can also call targets never seen by its hot part.
            let data = memory.data(&store);
            late.clear();
            late.extend(profile.calls.iter().copied().filter(|&id| late::waiting(data, directory, base, id))
                .take(late::TARGETS_PER_UNIT));
        }
        late::installed(&mut store, runtime, memory, directory, base, module.then_some(unit).flatten(), late)?;
    }
    if let Some(unit) = unit {
        late::bind_cross_module(&mut store, memory, directory, base, unit)?;
    }
    if is_consolidate {
        late::rebind_xm_after_consolidation(&mut store, base, unit)?;
    }
    // Update per-base consolidation records, schedule quiet consolidation in Node
    // managed mode, and retire superseded fragmented instances between turns.
    let mut superseded_count = 0usize;
    if consolidate_enabled() && optimize_function_tables && !is_eval
        && pending.program.tiered
        && (pending.program.batches() > 1 || (single_unit_tier2_enabled() && module))
        && pending.program.batch_full_tier(pending.batches[0])
    {
        let queue = store.data_mut().offscript_mut().dynamic.as_mut().unwrap().background.as_mut().unwrap();
        if queue.manual.is_none() && !queue.deterministic {
            if is_consolidate {
                let mut counted_single_unit = false;
                if let Some(entry) = queue.consolidate.get_mut(&base) {
                    let was_single_unit_wave = entry.fragments.len() == 1
                        && !entry.fragments[0].is_consolidated
                        && entry.consolidated_batches.is_empty();
                    entry.consolidated_batches.extend(pending.batches.iter().copied());
                    entry.consolidated_batches.sort_unstable();
                    entry.consolidated_batches.dedup();
                    let mut remaining = Vec::with_capacity(entry.fragments.len());
                    for frag in std::mem::take(&mut entry.fragments) {
                        let covered = !frag.batches.is_empty()
                            && frag.batches.iter().all(|b| entry.consolidated_batches.binary_search(b).is_ok());
                        if covered {
                            superseded_count += 1;
                            if queue.retired_units.len() < MAX_RETIRED_UNITS {
                                queue.retired_checked = None;
                                queue.retired_units.push(RetiredUnit {
                                    base,
                                    instance: frag.instance,
                                    code: frag.code,
                                });
                            }
                        } else {
                            remaining.push(frag);
                        }
                    }
                    entry.fragments = remaining;
                    if let Some((instance, code)) = unit_entry {
                        entry.fragments.push(InstalledFragment {
                            instance,
                            code,
                            batches: pending.batches.clone(),
                            physical_data_start: unit_physical_data_start,
                            ic_layout: compiled_ic_layout,
                            is_consolidated: true,
                        });
                    }
                    let more_chunks = queue.pending.iter()
                        .any(|p| p.base == base && p.origin == Origin::Consolidate);
                    let mut reschedule = None;
                    if !more_chunks {
                        let all_covered = entry.batches.iter()
                            .all(|b| entry.consolidated_batches.binary_search(b).is_ok());
                        entry.dirty = !all_covered;
                        entry.consolidated_batches.clear();
                        if was_single_unit_wave && superseded_count <= 1 {
                            entry.single_unit_promoted = true;
                            counted_single_unit = true;
                        } else {
                            entry.consolidations = entry.consolidations.saturating_add(1);
                        }
                        if entry.consolidations >= MAX_CONSOLIDATIONS_PER_BASE {
                            entry.clear_feedback();
                        } else if entry.needs_consolidation() && queue.node_demand && queue.workers.is_none() {
                            reschedule = Some((entry.last_install_crossing, queue.node_turns));
                        }
                    }
                    if counted_single_unit {
                        queue.single_unit_promotions = queue.single_unit_promotions.saturating_add(1);
                    }
                    if let Some((opened, opened_turn)) = reschedule {
                        queue.enqueue_or_refresh_consolidation(store_id, base, opened, opened_turn);
                    }
                }
            } else if pending.origin == Origin::Demand {
                let can_track = queue.consolidate.contains_key(&base)
                    || queue.consolidate.len() < MAX_CONSOLIDATE_NAMESPACES;
                if can_track {
                    let crossings = queue.crossings;
                    let turns = queue.node_turns;
                    let entry = queue.consolidate.entry(base).or_insert_with(|| BaseConsolidation {
                        program: pending.program.clone(),
                        module,
                        batches: Vec::new(),
                        dirty: false,
                        consolidations: 0,
                        single_unit_promoted: false,
                        fragments: Vec::new(),
                        last_install_crossing: crossings,
                        consolidated_batches: Vec::new(),
                        calls: Default::default(),
                        params: Default::default(),
                        reads: Default::default(),
                    });
                    entry.batches.extend(pending.batches.iter().copied());
                    entry.batches.sort_unstable();
                    entry.batches.dedup();
                    entry.dirty = true;
                    entry.last_install_crossing = crossings;
                    if let Some((instance, code)) = unit_entry {
                        entry.fragments.push(InstalledFragment {
                            instance,
                            code,
                            batches: pending.batches.clone(),
                            physical_data_start: unit_physical_data_start,
                            ic_layout: compiled_ic_layout,
                            is_consolidated: false,
                        });
                    }
                    if entry.consolidations < MAX_CONSOLIDATIONS_PER_BASE
                        && let Some(fb) = preserved
                    {
                        entry.merge_feedback(fb);
                    }
                    // In managed Node demand mode (`workers` temporarily taken by `poll`),
                    // keep one deferred quiescence-gated consolidation ticket so
                    // `poll_node_tier_up` ticks turns and dispatches once `base` goes quiet.
                    if queue.node_demand && queue.workers.is_none() {
                        queue.enqueue_or_refresh_consolidation(store_id, base, crossings, turns);
                    }
                }
            }
        }
    }
    if is_consolidate && tier_stats() {
        eprintln!("offscript-tier-consolidate: {}", serde_json::json!({
            "ticket": compiled.ticket.serial,
            "base": base,
            "module": module,
            "functions": consolidate_ids.len(),
            "batches": pending.batches.len(),
            "remapped_codes": remapped_codes,
            "copied_tables": copied_tables,
            "superseded_units": superseded_count,
            "preseeded_ic_cells": preseeded_ic_cells,
            "wasm": compiled.unit.wasm.len(),
            "text": compiled.module.text().len(),
        }));
    }
    if let Some(started) = started {
        let mid_turn = global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top)? != 0;
        let totals = &mut store
            .data_mut()
            .offscript_mut()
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

    pub(super) fn turn(store: &mut wasmtime::Store<crate::host::Host>, source: &str) {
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

    /// A unit's code is replaced under live closures: captured state and error
    /// stacks carry on, and only one copy of the code stays.
    #[test]
    fn replaced_unit_code_keeps_closures_and_error_stacks() {
        let (mut store, _) = setup_base(Default::default());
        enable_background_tier_up(&mut store, 64).unwrap();
        let source = "function replacedCounter() { var n = 0; return function replacedNext(o) { n += o.x; return n; }; }
            function replacedThrows(o) { if (o.x) { return o.x; } throw new Error('replaced'); }
            var replacedHeld = replacedCounter();
            for (var i = 0; i < 40; i++) { replacedHeld({ x: 1 }); replacedThrows({ x: 1 }); }";
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(4), batch_bytes: 4096, ..Default::default() };
        let unit = crate::embedding::compile_lazy_script_unit(&mut store, source, 1, &policy).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
        let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();

        let mut installed = Vec::new();
        for request in take_tier_up_requests(&mut store).unwrap() {
            let mut wasm = Vec::new();
            let compiled = request.compile(testing::engine(), |engine, bytes, full| {
                wasm = bytes.to_vec();
                crate::units::script_module(engine, bytes, full)
            }).unwrap();
            assert!(install_tier_up(&mut store, compiled).unwrap());
            let instance = store.data().offscript().dynamic.as_ref().unwrap().script_instances.last().unwrap().0;
            installed.push((instance, wasm));
        }
        assert!(!installed.is_empty());

        let observe = "print(replacedHeld({ x: 2 })); print(replacedThrows({ x: 5 }));
            try { replacedThrows({ x: 0 }); } catch (e) { print(e.stack); }";
        store.data_mut().stdout.clear();
        turn(&mut store, observe);
        let before = String::from_utf8(std::mem::take(&mut store.data_mut().stdout)).unwrap();
        assert!(before.starts_with("42\n5\n"), "{before}");
        let text = wasmtime::offscript::instance_retention_statistics(&store).native_text_bytes;

        for _ in 0..3 {
            for (instance, wasm) in &installed {
                let again = wasmtime::Module::new(testing::engine(), wasm).unwrap();
                // SAFETY: the same Wasm and engine.
                assert!(unsafe { super::super::replace_unit_code(&mut store, *instance, &again) }.unwrap());
            }
            store.gc(None).unwrap();
        }
        assert_eq!(wasmtime::offscript::instance_retention_statistics(&store).native_text_bytes, text, "one copy stays");

        turn(&mut store, observe);
        let after = String::from_utf8(std::mem::take(&mut store.data_mut().stdout)).unwrap();
        assert_eq!(after, before.replacen("42", "44", 1));
    }

    #[cfg(feature = "http")]
    #[test]
    fn node_demand_waits_for_sustained_heat_and_drains_sparse_turns() {
        use crate::embedding::{self, ModuleAnswer, ModuleEntry};
        let (mut store, runtime) = setup_base(Default::default());
        let host = store.data_mut();
        host.module_cache = Some(false);
        host.module_lazy = Some(Arc::new(crate::lazy::LazyOptions {
            tier_threshold: Some(2), batch_bytes: 1, ..Default::default()
        }));
        // Keep the test cheap while exercising a large source span.
        let source = format!("export function large(n) {{ /*{}*/ return n + 1; }}
            globalThis.nodeLarge = large;", "x".repeat(14 << 10));
        host.module_loader = Some(Box::new(move |_, _, key, _| ModuleAnswer::Ready {
            key: key.into(), url: key.into(), source: source.clone(),
        }));
        enable_background_tier_up_workers(&mut store, 8, 1, false, crate::units::script_module).unwrap();
        crate::dynamic::configure_node_tiering(&mut store);
        assert_eq!(embedding::import_module(&mut store, runtime, "large.mjs").unwrap(), ModuleEntry::Evaluated);
        turn(&mut store, "print(nodeLarge(3)); print(nodeLarge(7));");
        assert_eq!(finish_tier_up(&mut store).unwrap(), 0, "two calls should leave a large body interpreted");

        // Sparse, small batches should still install without a third call.
        turn(&mut store, "bgPendingOnly(1); bgPendingOnly(2);");
        poll_node_tier_up(&mut store).unwrap();
        let queue = store.data().embedded.dynamic.as_ref().unwrap().background.as_ref().unwrap();
        assert!(!queue.workers.as_ref().unwrap().started());
        poll_node_tier_up(&mut store).unwrap();
        let queue = store.data().embedded.dynamic.as_ref().unwrap().background.as_ref().unwrap();
        assert!(queue.workers.as_ref().unwrap().started());
        assert_eq!(finish_tier_up(&mut store).unwrap(), 1);

        store.data_mut().embedded.enable_lazy_profiling(true);
        turn(&mut store, "for (var i=0; i<10000; i++) nodeLarge(i);");
        finish_tier_up(&mut store).unwrap();
        assert_eq!(take_tier_up_totals(&mut store).installations, 1, "the raised threshold must stay reachable");
        turn(&mut store, "print(nodeLarge(41));");
        assert_eq!(store.data().stdout, b"4\n8\n42\n");
    }

    #[test]
    fn node_demand_waits_once_for_a_hot_enclosing_function() {
        use crate::embedding::{self, ModuleAnswer, ModuleEntry};
        let (mut store, runtime) = setup_base(Default::default());
        let host = store.data_mut();
        host.module_cache = Some(false);
        host.module_lazy = Some(Arc::new(crate::lazy::LazyOptions {
            tier_threshold: Some(2), batch_bytes: 1, ..Default::default()
        }));
        let source = format!("export function outer(n) {{
            function inner(m) {{ /*{}*/ return n + m; }}
            if (n === 1) globalThis.savedInner = inner;
            return inner(3);
        }}
        globalThis.nodeOuter = outer;", "x".repeat(14 << 10));
        host.module_loader = Some(Box::new(move |_, _, key, _| ModuleAnswer::Ready {
            key: key.into(), url: key.into(), source: source.clone(),
        }));
        enable_background_tier_up_workers(&mut store, 8, 1, false, crate::units::script_module).unwrap();
        crate::dynamic::configure_node_tiering(&mut store);
        assert_eq!(embedding::import_module(&mut store, runtime, "nested.mjs").unwrap(), ModuleEntry::Evaluated);
        store.data_mut().embedded.enable_lazy_profiling(true);
        turn(&mut store, "for (var i=0; i<7500; i++) nodeOuter(i);");
        finish_tier_up(&mut store).unwrap();
        let first = take_tier_up_totals(&mut store);
        assert_eq!(first.requests, 1, "only the enclosing body should be queued: {first:?}");
        assert_eq!(first.installations, 1);
        turn(&mut store, "print(nodeOuter(4)); for (var i=0; i<1500; i++) savedInner(i);");
        finish_tier_up(&mut store).unwrap();
        assert_eq!(take_tier_up_totals(&mut store).installations, 1, "the old closure still promotes");
        turn(&mut store, "print(savedInner(40));");
        assert_eq!(store.data().stdout, b"7\n41\n");
    }

    #[cfg(feature = "http")]
    #[test]
    fn http_promotes_once_without_replaying_or_replacing_live_state() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (mut store, _) = setup_base(Default::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        enable_background_tier_up_workers(&mut store, 64, 1, false, move |engine, wasm, full| {
            assert!(full);
            count.fetch_add(1, Ordering::Relaxed);
            crate::units::script_module(engine, wasm, full)
        }).unwrap();
        // Existing closures and suspended generators must keep their original
        // objects, scopes and register windows after native installation.
        turn(&mut store, "bgOld = bgFactory(10); print(bgOld(1)); bgGeneratorOld = bgGenerator(30); print(bgGeneratorOld.next().value);");
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        assert_eq!(promote_http_program(&mut store).unwrap(), 0);
        let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
        assert_eq!(queue.pending.len(), 1);
        assert!(queue.pending[0].origin != Origin::Demand && queue.pending[0].batches.len() > 1);
        assert_eq!(finish_tier_up(&mut store).unwrap(), 1);
        turn(&mut store, "print(bgOld(3)); print(bgGeneratorOld.next().value); print(bgFactory(1)(4));");
        assert_eq!(store.data().stdout, b"11\n30\n14\n31\n5\n");
        assert_eq!(promote_http_program(&mut store).unwrap(), 0);
        assert_eq!(finish_tier_up(&mut store).unwrap(), 0);
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[cfg(feature = "http")]
    #[test]
    fn http_worker_rejects_further_promotion_after_invalid_install() {
        let (mut store, _) = setup_base(Default::default());
        // Simulate a missing link entry after placement. Preserve the
        // module layout expected by the unit's indexed GC cache metadata.
        enable_background_tier_up_workers(&mut store, 64, 1, false, |engine, wasm, full| {
            let mut bytes = wasm.to_vec();
            let entry = b"offscript.dynamic.link";
            let start = bytes.windows(entry.len()).position(|name| name == entry).unwrap();
            bytes[start] = b'X';
            crate::units::script_module(engine, &bytes, full)
        }).unwrap();
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
        let unit = crate::embedding::compile_lazy_script_unit(
            &mut store, "function httpInvalidInstall(x) { return x + 1; }", 1, &policy,
        ).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
        let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        assert!(!http_install_failed(&store));
        promote_http_program(&mut store).unwrap();
        assert!(finish_tier_up(&mut store).is_err());
        assert!(http_install_failed(&store));
        assert!(promote_http_program(&mut store).is_err());
    }

    #[cfg(feature = "http")]
    #[test]
    fn http_cache_uses_exact_batch_on_worker_and_recompiles_stale_names() {
        use crate::units::tier_up_cache::TEST_STORE;
        let directory = cache_directory("http");
        let compile = |store: &mut wasmtime::Store<crate::host::Host>| {
            let mut requests = take_tier_up_requests(store).unwrap();
            assert_eq!(requests.len(), 1);
            let mut request = requests.pop().unwrap();
            assert!(request.worker_cache && request.cache.is_none());
            // A private disk cache exists only on the compiler thread.
            let engine = store.engine().clone();
            crate::units::on_compiler_thread(|| {
                TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "http".into())));
                request.prepare_worker_cache(&engine);
                let result = request.compile_on_worker(&engine, None, crate::units::script_module);
                TEST_STORE.with(|slot| *slot.borrow_mut() = None);
                result
            }).unwrap()
        };
        for run in 0..3 {
            let (mut store, _) = setup_base(Default::default());
            enable_background_tier_up_workers(&mut store, 64, 1, false, crate::units::script_module).unwrap();
            turn(&mut store, "print(bgPendingOnly(3));");
            super::http::enqueue_program(&mut store).unwrap();
            let mut compiled = compile(&mut store);
            assert_eq!(compiled.cached, run != 0);
            if run == 1 {
                // Simulate a dependency that this Store cannot validate.
                Arc::get_mut(&mut compiled.unit).unwrap().dependencies.push((u32::MAX, vec![65, 0]));
                assert!(!install_tier_up(&mut store, compiled).unwrap());
                compiled = compile(&mut store);
                assert!(!compiled.cached);
            }
            assert!(install_tier_up(&mut store, compiled).unwrap());
            turn(&mut store, "print(bgPendingOnly(7));");
            assert_eq!(store.data().stdout, b"6\n14\n");
        }
        let _ = std::fs::remove_dir_all(directory);
    }

    #[cfg(feature = "http")]
    #[test]
    fn speculative_module_captured_and_branch_exits() {
        if !crate::dynamic::tiered_modules() || std::env::var("OFFSCRIPT_SPECULATE").as_deref() == Ok("0") { return; }
        const SOURCES: &[(&str, &str)] = &[("captures.mjs", concat!(r#"
            function prepareCaptured(cases) { globalThis.cases = cases; }
            function choose(flag, p, n) { return flag ? p.x * n : p.y + n; }
            function short(o) { return o?.left ?? o?.right; }
            function test(x, p) { return x / 2 ? p.x * x : p.y + 1; }
            function lesser(p, k) { return p.x < k ? p.y + k : p.z - k; }
            globalThis.lesser = lesser;
            globalThis.point = { x: 3, y: 4, z: 10 };
            globalThis.choose = choose;
            globalThis.short = short;
            globalThis.test = test;
        "#, include_str!("../../tests/js/spec-captured-bindings.js")))];
        let mut store = super::http::tests::modules(64, SOURCES, false);
        let runtime = store.data().offscript().dynamic.as_ref().unwrap().runtime;
        let exits = runtime.get_global(&mut store, "global/fs_tier0_deopts").unwrap();
        turn(&mut store, r#"
            cases.preheat();
            choose(true, point, 2); choose(false, point, 2);
            short({left: null, right: 2}); short({left: 3, right: 4});
            test(1, point); test(0, point); lesser(point, 2); lesser(point, 5);
        "#);
        let requests = take_tier_up_requests(&mut store).unwrap();
        use crate::tier0::speculation::Step;
        let plans = || requests.iter().flat_map(|r| r.plans.values());
        assert!(plans().filter(|p| p.steps.iter().any(|(_, s)| matches!(s, Step::Captured { .. }))).count() >= 3);
        assert_eq!(plans().filter(|p| p.steps.iter().any(|(_, s)| matches!(s, Step::Branch(..)))).count(), 4);
        for request in requests {
            let compiled = request.compile(store.engine(), crate::units::script_module).unwrap();
            assert!(install_tier_up(&mut store, compiled).unwrap());
        }
        turn(&mut store, r#"
            print(choose(true, point, 2)); print(choose(false, point, 3));
            print(short(null)); print(short({left: 0, right: 1})); print(short({left: null, right: 5}));
            print(test(-0, point)); print(test(NaN, point)); print(test(2, point));
            print(lesser(point, 5)); print(lesser(point, 3));
        "#);
        assert_eq!(exits.get(&mut store).i32(), Some(0));
        turn(&mut store, r#"
            print(choose(0, {get x(){throw 0}, get y(){print('y');return 'b'}}, 1));
            print(short({get left(){print('left');return false}, get right(){throw 0}}));
            print(test(1, {get x(){print('x');return 9}}));
            cases.run();
        "#);
        assert!(exits.get(&mut store).i32().unwrap() >= 6);
        assert_eq!(String::from_utf8_lossy(&store.data().stdout),
            concat!("6\n7\nundefined\n0\n5\n5\n5\n6\n9\n7\ny\nb1\nleft\nfalse\nx\n9\n", include_str!("../../tests/js/spec-captured-bindings.stdout")));
        // The true arm always hits. The other arm must still retire the
        // region instead of resuming in the interpreter on every other call.
        let mixed = r#"
            for (let i = 0; i < 24; i++) {
                if (choose(true, point, 2) !== 6 || choose(false, {y: 'b'}, 1) !== 'b1')
                    throw new Error('wrong result after retirement');
            }
        "#;
        let initial = exits.get(&mut store).i32().unwrap();
        turn(&mut store, mixed);
        let after = exits.get(&mut store).i32().unwrap();
        assert!((1..=10).contains(&(after - initial)));
        turn(&mut store, mixed);
        assert_eq!(exits.get(&mut store).i32(), Some(after));
        assert_eq!(global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top).unwrap(), 0);
    }

    #[cfg(feature = "http")]
    #[test]
    fn speculative_module_reads_live_imports() {
        if !crate::dynamic::tiered_modules() || std::env::var("OFFSCRIPT_SPECULATE").as_deref() == Ok("0") { return; }
        const SOURCES: &[(&str, &str)] = &[
            ("state.mjs", "export let scale = 2; globalThis.setScale = n => scale = n;"),
            ("use.mjs", r#"
                import {scale} from 'state.mjs';
                function calc(n) { return n * scale + scale; }
                function select(flag, p) { return flag ? scale * p.x + scale : p.y - scale; }
                globalThis.calc = calc;
                globalThis.selectScale = select;
            "#)
        ];
        let mut store = super::http::tests::modules(64, SOURCES, false);
        let runtime = store.data().offscript().dynamic.as_ref().unwrap().runtime;
        turn(&mut store, "calc(2); calc(2); selectScale(true, {x:1}); selectScale(false, {y:2});");
        let requests = take_tier_up_requests(&mut store).unwrap();
        assert_eq!(requests.iter().map(|r| r.plans.len()).sum::<usize>(), 2);
        for request in requests {
            let compiled = request.compile(store.engine(), crate::units::script_module).unwrap();
            assert!(install_tier_up(&mut store, compiled).unwrap());
        }
        turn(&mut store, "print(calc(1)); setScale(5); print(calc(2));");
        let exits = runtime.get_global(&mut store, "global/fs_tier0_deopts").unwrap();
        assert_eq!(exits.get(&mut store).i32(), Some(0));
        // The multiplication uses the value read before the getter. The
        // addition must see the updated import, without replaying the getter.
        turn(&mut store, r#"
            print(selectScale(true, {get x() {print('read'); setScale(7); return 2}}));
            print(selectScale(false, {y: 10}));
            setScale('3'); print(calc(2));
        "#);
        assert_eq!(store.data().stdout, b"4\n15\nread\n17\n3\n63\n");
    }

    #[cfg(feature = "http")]
    #[test]
    fn speculative_module_cache_separates_live_resume_points() {
        use crate::units::tier_up_cache::TEST_STORE;
        if !crate::dynamic::tiered_modules() || !crate::units::module_cache::enabled()
            || !crate::units::tier_up_cache::enabled()
            || std::env::var("OFFSCRIPT_SPECULATE").as_deref() == Ok("0") { return; }
        let directory = cache_directory("speculative");
        const SOURCES: &[(&str, &str)] = &[("math.mjs", "
            export function plus(n) { return n + 1 + 2; }
            globalThis.plus = plus;
        ")];
        for (specialized, cached) in [(true, false), (false, false), (true, true), (false, true)] {
            let mut store = super::http::tests::modules(64, SOURCES, true);
            let runtime = store.data().offscript().dynamic.as_ref().unwrap().runtime;
            turn(&mut store, "plus(1); plus(2);");
            let mut request = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
            assert_eq!(request.plans.len(), 1);
            if !specialized { request.plans.clear(); }
            let engine = store.engine().clone();
            let compiled = crate::units::on_compiler_thread(|| {
                TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "esm".into())));
                request.prepare_worker_cache(&engine).unwrap();
                let result = request.compile_on_worker(&engine, None, crate::units::script_module);
                TEST_STORE.with(|slot| *slot.borrow_mut() = None);
                result
            }).unwrap();
            assert_eq!(compiled.cached, cached);
            assert!(install_tier_up(&mut store, compiled).unwrap());
            turn(&mut store, "print(plus('x'));");
            let exits = runtime.get_global(&mut store, "global/fs_tier0_deopts").unwrap();
            assert_eq!(exits.get(&mut store).i32(), Some(i32::from(specialized)));
            assert_eq!(store.data().stdout, b"x12\n");
        }
        let _ = std::fs::remove_dir_all(directory);
    }

    #[cfg(feature = "adaptive-codegen")]
    #[test]
    fn speculative_module_observed_reads_recheck_the_live_receiver() {
        use crate::tier0::read_feedback::{self, Hint};
        if !crate::dynamic::tiered_modules() || !read_feedback::enabled() { return; }
        const SOURCES: &[(&str, &str)] = &[("observed.mjs", concat!(
            "function prepareReadTest(train, verify) { globalThis.train = train; globalThis.verify = verify; }\n",
            include_str!("../../tests/js/observed-reads.js")
        ))];
        let mut store = super::http::tests::modules(64, SOURCES, false);
        turn(&mut store, "train();");
        let requests = take_tier_up_requests(&mut store).unwrap();
        for hint in [Hint::Own, Hint::Inherited, Hint::Missing, Hint::Accessor] {
            assert!(requests.iter().any(|r| r.reads.values().flatten().any(|s| s.1 == hint)),
                "missing observation for {hint:?}");
        }
        for request in requests {
            let compiled = request.compile(store.engine(), crate::units::script_module).unwrap();
            assert!(install_tier_up(&mut store, compiled).unwrap());
        }
        turn(&mut store, "verify();");
        assert_eq!(String::from_utf8_lossy(&store.data().stdout),
            include_str!("../../tests/js/observed-reads.stdout"));
    }

    #[cfg(feature = "http")]
    #[test]
    fn speculative_module_resumes_render_after_mutation() {
        if !crate::dynamic::tiered_modules() { return; }
        const SOURCES: &[(&str, &str)] = &[("render.mjs", concat!(
            "function prepareRenderTest(r) { globalThis.renderer = r; }\n",
            include_str!("../../tests/js/promoted-render.js")
        ))];
        let mut store = super::http::tests::modules(64, SOURCES, false);
        turn(&mut store, "renderer.warm();");
        let requests = take_tier_up_requests(&mut store).unwrap();
        assert!(!requests.is_empty());
        for request in requests {
            let compiled = request.compile(store.engine(), crate::units::script_module).unwrap();
            assert!(install_tier_up(&mut store, compiled).unwrap());
        }
        turn(&mut store, "renderer.verify();");
        assert_eq!(String::from_utf8_lossy(&store.data().stdout),
            include_str!("../../tests/js/promoted-render.stdout"));
    }

    #[cfg(feature = "http")]
    #[test]
    fn speculative_module_runs_side_exit_corpus_after_install() {
        if !crate::dynamic::tiered_modules() || std::env::var("OFFSCRIPT_SPECULATE").as_deref() == Ok("0") { return; }
        const SOURCES: &[(&str, &str)] = &[("exits.mjs", concat!(r#"
            function prepareSideExits(run) {
                globalThis.runCases = run;
                globalThis.preheat = function () {
                    const p = {x: 1, y: 2};
                    scaled(p, 3);
                    primitive({sideX: 1, sideY: 2}, 3);
                    product(p, 2);
                    sum(p);
                    repeated(p, 2);
                    leftFirst(p, p);
                    inherited({count: 1, rate: 2}, 3);
                    proxied({a: 1, b: 2}, 3);
                    four(p, 2, p, 3);
                    reentrant({x: 1, next: 1}, 2);
                    ({child: {value: 7}, read: readChild}).read(0);
                };
            }
        "#, include_str!("../../tests/js/optimized-side-exits.js")))];
        let mut store = super::http::tests::modules(64, SOURCES, false);
        let runtime = store.data().offscript().dynamic.as_ref().unwrap().runtime;
        let exits = runtime.get_global(&mut store, "global/fs_tier0_deopts").unwrap();
        turn(&mut store, "preheat(); preheat();");
        let requests = take_tier_up_requests(&mut store).unwrap();
        assert!(requests.iter().map(|r| r.plans.len()).sum::<usize>() >= 11);
        for request in requests {
            let compiled = request.compile(store.engine(), crate::units::script_module).unwrap();
            assert!(install_tier_up(&mut store, compiled).unwrap());
        }
        turn(&mut store, "runCases();");
        assert_eq!(String::from_utf8_lossy(&store.data().stdout),
            include_str!("../../tests/js/optimized-side-exits.stdout"));
        assert!(exits.get(&mut store).i32().unwrap() >= 10);
        assert_eq!(global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top).unwrap(), 0);
    }

    #[cfg(feature = "http")]
    #[test]
    fn speculative_module_guards_inlined_callee() {
        if !crate::dynamic::tiered_modules() || !crate::call_feedback::enabled()
            || std::env::var("OFFSCRIPT_SPECULATE").as_deref() == Ok("0") { return; }
        const SOURCES: &[(&str, &str)] = &[("math.mjs", "
            export function scale(x) { return x * 2; }
            export function apply(fn, x) { return fn(x + 1) + x; }
            globalThis.scale = scale;
            globalThis.apply = apply;
        ")];
        let mut store = super::http::tests::modules(64, SOURCES, false);
        let runtime = store.data().offscript().dynamic.as_ref().unwrap().runtime;
        let exits = runtime.get_global(&mut store, "global/fs_tier0_deopts").unwrap();
        for (inline, warmup) in [
            (false, "scale(1); scale(2);"),
            (true, "scale(3); apply(scale, 3); apply(scale, 4);"),
        ] {
            turn(&mut store, warmup);
            let mut requests = take_tier_up_requests(&mut store).unwrap();
            assert_eq!(requests.len(), 1);
            let request = requests.pop().unwrap();
            if inline {
                assert_eq!(request.plans.len(), 1, "{:?}", request.request.call_feedback);
                assert!(request.plans.values().next().unwrap().inline.is_some());
            } else {
                assert!(request.plans.is_empty(), "scale is too small to specialize alone");
            }
            let compiled = request.compile(store.engine(), crate::units::script_module).unwrap();
            assert!(install_tier_up(&mut store, compiled).unwrap());
        }
        turn(&mut store, "print(apply(scale, 7));");
        assert_eq!(exits.get(&mut store).i32(), Some(0));
        turn(&mut store, r#"
            print(apply(x => { print("other"); return x * 3; }, 7));
            try { apply(null, 0); } catch (e) { print(e.name); }
            print(apply(scale, 7));
        "#);
        assert_eq!(exits.get(&mut store).i32(), Some(2));
        assert_eq!(store.data().stdout, b"23\nother\n31\nTypeError\n23\n");
    }

    #[cfg(feature = "http")]
    #[test]
    fn speculative_module_exits_resume_and_recover() {
        if !crate::dynamic::tiered_modules() || std::env::var("OFFSCRIPT_SPECULATE").as_deref() == Ok("0") { return; }
        const SOURCES: &[(&str, &str)] = &[("calc.mjs", "
            export function calc(o, factor) { return (o.x + o.y) * factor; }
            globalThis.calc = calc;
            globalThis.point = {x: 4, y: 5};
        ")];
        let mut store = super::http::tests::modules(64, SOURCES, false);
        let runtime = store.data().offscript().dynamic.as_ref().unwrap().runtime;
        let exits = runtime.get_global(&mut store, "global/fs_tier0_deopts").unwrap();
        turn(&mut store, "calc(point, 1); calc(point, 2);");
        let mut requests = take_tier_up_requests(&mut store).unwrap();
        assert_eq!(requests.len(), 1);
        let request = requests.pop().unwrap();
        assert_eq!(request.plans.len(), 1);
        let compiled = request.compile(store.engine(), crate::units::script_module).unwrap();
        assert!(install_tier_up(&mut store, compiled).unwrap());
        turn(&mut store, "print(calc(point, 3));");
        assert_eq!(exits.get(&mut store).i32(), Some(0));
        // Exit at the final multiply with a live unboxed sum. No extra JS
        // conversions, including on exceptions and recursive resumption.
        turn(&mut store, r#"
            print(calc(point, { valueOf() { print("convert"); return 2; } }));
            try { calc(point, Symbol()); } catch (e) { print(e.name); }
            print(calc(point, { valueOf() { return calc(point, "2"); } }));
            print(calc(point, -1));
        "#);
        assert_eq!(exits.get(&mut store).i32(), Some(4));
        turn(&mut store, r#"
            print(calc({ get x() { print("read"); return 1; }, y: 3 }, 5));
            try { calc(null, 4); } catch (e) { print(e.name); }
            print(calc(point, 3));
        "#);
        assert_eq!(exits.get(&mut store).i32(), Some(6));
        // A stable spell should repay the six prior exits, at eight hits
        // per exit, and leave the full miss budget available again.
        turn(&mut store, "for (let i = 0; i < 48; i++) calc(point, 2);");
        assert_eq!(exits.get(&mut store).i32(), Some(6));
        // A lasting change of input types should stop allocating snapshots.
        turn(&mut store, "for (let i = 0; i < 24; i++) calc(point, '2'); print(calc(point, '2'));");
        assert_eq!(exits.get(&mut store).i32(), Some(14));
        assert_eq!(global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top).unwrap(), 0);
        assert_eq!(store.data().stdout, b"27\nconvert\n18\nTypeError\n162\n-9\nread\n20\nTypeError\n27\n18\n");
    }

    #[cfg(feature = "http")]
    #[test]
    fn http_module_cache_shares_exact_demand_batches_and_rejects_stale_names() {
        use crate::units::tier_up_cache::TEST_STORE;
        if !crate::dynamic::tiered_modules() || !crate::units::module_cache::enabled()
            || !crate::units::tier_up_cache::enabled() { return; }
        let directory = cache_directory("http-module");
        const SOURCES: &[(&str, &str)] = &[("counter.mjs", "
            let n = 0;
            export function next(v) { n += v; return n; }
            globalThis.cachedNext = next;
        ")];
        let compile = |store: &mut wasmtime::Store<crate::host::Host>, rejected: bool| {
            let mut requests = take_tier_up_requests(store).unwrap();
            assert_eq!(requests.len(), 1);
            let mut request = requests.pop().unwrap();
            assert!(request.is_module() && request.worker_cache && request.cache.is_none());
            let engine = store.engine().clone();
            crate::units::on_compiler_thread(|| {
                TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "esm".into())));
                let key = request.prepare_worker_cache(&engine);
                assert_eq!(key.is_none(), rejected);
                let result = request.compile_on_worker(&engine, None, crate::units::script_module)?;
                if let Some(key) = key {
                    // The same body set with another direct-call proof or
                    // feedback observation must be a separate record.
                    request.cache = None;
                    request.request.compiled_call_targets.insert(42);
                    let scalar = request.prepare_worker_cache(&engine).unwrap();
                    assert_ne!(key, scalar);
                    request.cache = None;
                    request.request.call_feedback.entry(0).or_default().push(
                        crate::call_feedback::Site { offset: 1, target: 42, construct: false },
                    );
                    assert_ne!(scalar, request.prepare_worker_cache(&engine).unwrap());
                }
                TEST_STORE.with(|slot| *slot.borrow_mut() = None);
                Ok(result)
            }).unwrap()
        };
        for run in 0..3 {
            let mut store = super::http::tests::modules(64, SOURCES, true);
            turn(&mut store, "print(cachedNext(1)); print(cachedNext(2));");
            if run == 0 {
                // Publish the HTTP batch, then probe it as ordinary demand.
                super::http::enqueue_program(&mut store).unwrap();
            }
            let mut compiled = compile(&mut store, false);
            assert_eq!(compiled.cached, run != 0);
            if run == 1 {
                Arc::get_mut(&mut compiled.unit).unwrap().dependencies.push((u32::MAX, vec![65, 0]));
                assert!(!install_tier_up(&mut store, compiled).unwrap());
                compiled = compile(&mut store, true);
                assert!(!compiled.cached);
            }
            assert!(install_tier_up(&mut store, compiled).unwrap());
            turn(&mut store, "print(cachedNext(3));");
            assert_eq!(store.data().stdout, b"1\n3\n6\n");
        }
        for allowed_at_link in [true, false] {
            let mut store = super::http::tests::modules(64, SOURCES, allowed_at_link);
            store.data_mut().module_cache = Some(!allowed_at_link);
            turn(&mut store, "cachedNext(1); cachedNext(2);");
            let request = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
            assert!(!request.worker_cache && request.cache.is_none());
        }
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn fragmenting_modules_wait_longer_within_a_bound() {
        assert_eq!([0, 3, 4, 5, 9, u8::MAX].map(unit_wait_shift), [0, 0, 1, 2, 6, 6]);
        assert_eq!(2u8 << unit_wait_shift(u8::MAX), 128, "reachable by the idle request count");
    }

    #[cfg(feature = "http")]
    #[test]
    fn node_module_cache_regroups_only_hot_siblings_across_launches() {
        use crate::units::tier_up_cache::TEST_STORE;
        if !crate::dynamic::tiered_modules() || !crate::units::module_cache::enabled()
            || !crate::units::tier_up_cache::enabled() || Window::get().functions < 2
            || Window::get().bytes < 128 { return; }
        let directory = cache_directory("node-groups");
        const SOURCES: &[(&str, &str)] = &[("groups.mjs", "
            export function seed(n) { return n + 1; }
            export function left(n) { return n + 2; }
            export function right(n) { return n + 3; }
            export function other(n) { return n + 4; }
            export function fresh(n) { return n + 5; }
            globalThis.fresh = fresh;
            globalThis.seed = seed; globalThis.left = left;
            globalThis.right = right; globalThis.other = other;
        ")];
        let compile = |store: &mut wasmtime::Store<crate::host::Host>, mut request: TierUpRequest| {
            assert!(request.groups.is_some() && request.cache.is_none());
            let engine = store.engine().clone();
            let result = crate::units::on_compiler_thread(|| {
                TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "esm".into())));
                request.prepare_worker_cache(&engine);
                let result = request.compile_on_worker(&engine, None, crate::units::script_module);
                TEST_STORE.with(|slot| *slot.borrow_mut() = None);
                result
            }).unwrap();
            let cached = result.cached;
            assert!(install_tier_up(store, result).unwrap());
            cached
        };
        for warm in [false, true] {
            let mut store = super::http::tests::modules(64, SOURCES, true);
            crate::dynamic::configure_node_tiering(&mut store);
            // Retain the fixture's dispatch barrier, without speculative HTTP expansion.
            store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap().http_promotions = None;
            turn(&mut store, "seed(1); seed(2);");
            let req = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
            assert_eq!(compile(&mut store, req), warm);
            if warm {
                // Reverse the order and interleave a function outside the prior group.
                turn(&mut store, "right(1); right(2); other(1); other(2);");
                let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
                assert_eq!(queue.pending.len(), 2);
                assert_eq!(queue.pending[0].batches.len(), 1);
                assert_eq!(queue.pending[0].group.unwrap().count, 2);
                assert!(!Window::get().ready(&queue.pending[0], queue));
                turn(&mut store, "left(1); left(2);");
            } else {
                turn(&mut store, "left(1); left(2); right(1); right(2);");
            }
            let mut requests = take_tier_up_requests(&mut store).unwrap();
            assert_eq!(requests.len(), if warm { 2 } else { 1 });
            let pair = requests.remove(0);
            assert_eq!(pair.batches.len(), 2);
            assert_eq!(compile(&mut store, pair), warm);
            for req in requests { assert!(!compile(&mut store, req)); }
            turn(&mut store, "print(seed(1) * 1000 + left(1) * 100 + right(1) * 10 + other(1));");
            assert_eq!(store.data().stdout, b"2345\n");
        }
        // This time the partner never gets hot. Retain the fixture's worker
        // barrier so we can inspect ordinary, non-forced dispatch precisely.
        let mut store = super::http::tests::modules(64, SOURCES, true);
        crate::dynamic::configure_node_tiering(&mut store);
        turn(&mut store, "seed(1); seed(2);");
        let seed = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
        assert!(compile(&mut store, seed));
        // `fresh` was never compiled, so only it is ordinary work.
        turn(&mut store, "fresh(1); fresh(2); right(1); right(2);");
        for _ in 0..2 { poll_node_tier_up(&mut store).unwrap(); }
        let queue = store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap();
        assert_eq!(queue.pending.len(), 2);
        // Model the first request racing an outstanding plan read.
        let p = &queue.pending[0];
        let slot = queue.groups.insert(p.base, ModuleGroups::default()).unwrap();
        let turns = queue.node_turns;
        let crossings = queue.crossings;
        queue.crossings = p.opened + 2;
        queue.node_turns = p.opened_turn.wrapping_add(2);
        assert!(!Window::get().ready(p, queue));
        assert!(dispatchable(queue, true)(p));
        queue.node_turns = p.opened_turn.wrapping_add(8);
        assert!(Window::get().ready(p, queue));
        queue.node_turns = turns;
        assert_eq!(p.batches.len(), 1);
        queue.crossings = p.opened + 15;
        assert!(!Window::get().ready(p, queue));
        queue.crossings = p.opened + 16;
        assert!(Window::get().ready(p, queue));
        queue.crossings = crossings;
        queue.groups.insert(p.base, slot);
        assert!(Window::get().ready(&queue.pending[0], queue));
        assert!(!Window::get().ready(&queue.pending[1], queue));
        let opened = queue.pending[1].opened_turn;
        queue.node_turns = opened.wrapping_add(768);
        assert!(Window::get().ready(&queue.pending[1], queue));
        queue.node_turns = opened;
        for _ in 2..128 { poll_node_tier_up(&mut store).unwrap(); }
        let requests = take_requests(&mut store, 64, false).unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].batches.len(), 2, "expired group rejoins ordinary work");
        assert_eq!(requests[0].functions(), 2, "no cold partner admitted");
        let _ = std::fs::remove_dir_all(directory);
    }

    /// B has only part of a unit that A claimed. B's ticket waits for the rest
    /// within `LIVE_WAIT`, counted from when it opened, and only once.
    #[cfg(feature = "http")]
    #[test]
    fn live_claim_with_a_cold_member_delays_a_ticket_only_once() {
        use crate::units::tier_up_cache::TEST_STORE;
        type Store = wasmtime::Store<crate::host::Host>;
        if !crate::dynamic::tiered_modules() || !crate::units::module_cache::enabled()
            || !crate::units::tier_up_cache::enabled() || Window::get().functions < 2
            || Window::get().bytes < 128 { return; }
        let directory = cache_directory("node-live-timeout");
        const SOURCES: &[(&str, &str)] = &[("live-timeout.mjs", "
            export function seed(n) { return n + 1; }
            export function left(n) { return n + 2; }
            export function right(n) { return n + 3; }
            export function other(n) { return n + 4; }
            export function last(n) { return n + 5; }
            globalThis.seed = seed; globalThis.left = left; globalThis.right = right;
            globalThis.other = other; globalThis.last = last;
        ")];
        fn queue(store: &mut Store) -> &mut Queue {
            store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap()
        }
        fn idle(store: &mut Store, turns: u8) {
            for _ in 0..turns { poll_node_tier_up(store).unwrap(); }
        }
        let compile = |store: &mut Store, mut request: TierUpRequest| {
            let engine = store.engine().clone();
            let result = crate::units::on_compiler_thread(|| {
                TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "esm".into())));
                request.prepare_worker_cache(&engine);
                let result = request.compile_on_worker(&engine, None, crate::units::script_module);
                TEST_STORE.with(|slot| *slot.borrow_mut() = None);
                result
            }).unwrap();
            assert!(install_tier_up(store, result).unwrap());
        };
        // A worker claims a unit before compiling it. These never finish.
        let claim = |store: &mut Store, source: &str| {
            turn(store, source);
            let mut requests = take_tier_up_requests(store).unwrap();
            assert_eq!(requests.len(), 1);
            let mut request = requests.pop().unwrap();
            assert_eq!(request.batches.len(), 2);
            let engine = store.engine().clone();
            crate::units::on_compiler_thread(|| {
                TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "esm".into())));
                request.prepare_worker_cache(&engine);
                TEST_STORE.with(|slot| *slot.borrow_mut() = None);
                Ok(())
            }).unwrap();
        };
        let shared = Arc::new(BatchPlans::default());
        let launch = || {
            let mut store = super::http::tests::modules(64, SOURCES, true);
            crate::dynamic::configure_node_tiering(&mut store);
            queue(&mut store).plans = Some(shared.clone());
            // Retain the fixture's dispatch barrier, without speculative HTTP expansion.
            queue(&mut store).http_promotions = None;
            turn(&mut store, "seed(1); seed(2);");
            let seed = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
            compile(&mut store, seed);
            store
        };
        let mut a = launch();
        let mut b = launch();

        // B's ticket is about to leave when it learns of A's claim.
        turn(&mut b, "left(1); left(2);");
        idle(&mut b, 2);
        let q = queue(&mut b);
        assert_eq!(q.pending.len(), 1);
        let p = &q.pending[0];
        assert!(p.group.is_none() && Window::get().ready(p, q));
        let (ticket, batches, heat) = (p.ticket, p.batches.clone(), p.heat);
        let opened = (p.opened, p.opened_turn);
        assert_eq!(batches.len(), 1);
        claim(&mut a, "left(1); left(2); right(1); right(2);");
        assert!(take_requests(&mut b, 64, false).unwrap().is_empty(), "wait for `right`");
        let q = queue(&mut b);
        assert_eq!(q.pending.len(), 1);
        let p = &q.pending[0];
        assert!(p.group.is_some_and(|group| group.live() && group.count == 2));
        assert!(p.ticket == ticket && p.batches == batches && p.heat == heat);
        assert_eq!((p.opened, p.opened_turn), opened, "the wait does not start over");

        // Each limit alone ends the wait, and nothing below all three does.
        let (crossings, turns, quiet) = LIVE_WAIT;
        let saved = (q.crossings, q.node_turns, q.node_idle_turns);
        for (age, waited, still, ready) in [
            (crossings - 1, turns - 1, quiet - 1, false),
            (crossings, 0, 0, true),
            (0, turns, 0, true),
            (0, 0, quiet, true),
        ] {
            q.crossings = opened.0 + age;
            q.node_turns = opened.1.wrapping_add(waited);
            q.node_idle_turns = still;
            assert_eq!(Window::get().ready(&q.pending[0], q), ready, "{age} {waited} {still}");
        }
        (q.crossings, q.node_turns, q.node_idle_turns) = saved;

        // A fragmented module ordinarily waits longer. Once the group
        // expires it must not pick up that second delay.
        q.units.insert(q.pending[0].base, u8::MAX);
        // The two turns before the claim count too.
        idle(&mut b, quiet - 3);
        assert!(take_requests(&mut b, 64, false).unwrap().is_empty());
        idle(&mut b, 1);
        // The wait ends while no compiler slot is free.
        assert!(take_requests(&mut b, 0, false).unwrap().is_empty());
        let p = &queue(&mut b).pending[0];
        assert!(p.expired && !p.dispatched && p.group.is_none());
        assert!(p.ticket == ticket && p.batches == batches && p.heat == heat);

        // Another claim changes the plan, and new demand ends the quiet period.
        // Under its old group the ticket would now wait again.
        claim(&mut a, "other(1); other(2); last(1); last(2);");
        turn(&mut b, "other(1); other(2);");
        assert_eq!(queue(&mut b).node_idle_turns, 0);
        idle(&mut b, 2);
        let mut requests = take_requests(&mut b, 64, false).unwrap();
        assert_eq!(requests.len(), 1, "only the expired ticket leaves");
        let request = requests.pop().unwrap();
        assert!(request.ticket() == ticket && request.batches == batches && request.heat == heat);
        assert_eq!(request.functions(), 1, "no cold partner admitted");
        let q = queue(&mut b);
        assert_eq!(q.pending.len(), 2);
        assert_eq!((q.pending[0].opened, q.pending[0].opened_turn), opened);
        assert!(q.pending[0].dispatched && !q.pending[1].dispatched);
        assert!(q.pending[1].group.is_some_and(|group| group.live() && group.count == 2), "B saw the second claim");

        // Both requested functions get code, and nothing stays queued.
        compile(&mut b, request);
        let mut requests = take_tier_up_requests(&mut b).unwrap();
        assert_eq!(requests.len(), 1);
        let request = requests.pop().unwrap();
        assert_eq!(request.functions(), 1);
        compile(&mut b, request);
        assert!(queue(&mut b).pending.is_empty());
        turn(&mut b, "print([seed, left, right, other, last].map(f => f(1)).join());");
        assert_eq!(b.data().stdout, b"2,3,4,5,6\n");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[cfg(feature = "http")]
    #[test]
    fn node_module_cache_unavailable_resolves_outstanding_plan() {
        use crate::units::tier_up_cache::TEST_STORE;
        if !crate::dynamic::tiered_modules() || !crate::units::module_cache::enabled()
            || !crate::units::tier_up_cache::enabled() { return; }
        let mut store = super::http::tests::modules(64, &[("entry.mjs",
            "export function seed(n) { return n + 1; } globalThis.seed = seed;")], true);
        crate::dynamic::configure_node_tiering(&mut store);
        turn(&mut store, "seed(1); seed(2);");
        let mut request = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
        let groups = request.groups.clone().expect("outstanding group lookup");
        let engine = store.engine().clone();
        TEST_STORE.with(|slot| {
            // The store requires an absolute root and refuses a relative one.
            let old = slot.replace(Some(("invalid-relative".into(), "esm".into())));
            request.prepare_worker_cache(&engine);
            slot.replace(old);
        });
        assert!(request.cache.is_none());
        assert!(groups.get().is_some_and(|live| live.current().is_empty()));
    }

    /// A batch that opened before the plan was read mixes two stored units
    /// and a function without code. It splits when the plan arrives.
    #[cfg(feature = "http")]
    #[test]
    fn node_module_cache_splits_a_batch_that_opened_before_its_plan() {
        use crate::units::tier_up_cache::TEST_STORE;
        if !crate::dynamic::tiered_modules() || !crate::units::module_cache::enabled()
            || !crate::units::tier_up_cache::enabled() || Window::get().functions < 5
            || Window::get().bytes < 512 { return; }
        let directory = cache_directory("node-late-plan");
        const SOURCES: &[(&str, &str)] = &[("late.mjs", "
            export function seed(n) { return n + 1; }
            export function left(n) { return n + 2; }
            export function right(n) { return n + 3; }
            export function first(n) { return n + 4; }
            export function second(n) { return n + 5; }
            export function fresh(n) { return n + 6; }
            globalThis.seed = seed; globalThis.left = left; globalThis.right = right;
            globalThis.first = first; globalThis.second = second; globalThis.fresh = fresh;
        ")];
        let compile = |store: &mut wasmtime::Store<crate::host::Host>, mut request: TierUpRequest| {
            let engine = store.engine().clone();
            let result = crate::units::on_compiler_thread(|| {
                TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "esm".into())));
                request.prepare_worker_cache(&engine);
                let result = request.compile_on_worker(&engine, None, crate::units::script_module);
                TEST_STORE.with(|slot| *slot.borrow_mut() = None);
                result
            }).unwrap();
            let cached = result.cached;
            assert!(install_tier_up(store, result).unwrap());
            cached
        };
        // The first dispatch of a launch reads the plan.
        let launch = || {
            let mut store = super::http::tests::modules(64, SOURCES, true);
            crate::dynamic::configure_node_tiering(&mut store);
            // Retain the fixture's dispatch barrier, without speculative HTTP expansion.
            store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap().http_promotions = None;
            turn(&mut store, "seed(1); seed(2);");
            let seed = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
            compile(&mut store, seed);
            store
        };
        let mut store = launch();
        for pair in ["left(1); left(2); right(1); right(2);", "first(1); first(2); second(1); second(2);"] {
            turn(&mut store, pair);
            let mut requests = take_tier_up_requests(&mut store).unwrap();
            assert_eq!(requests.len(), 1);
            assert!(!compile(&mut store, requests.remove(0)));
        }

        let mut store = launch();
        // Hide the plan, as if its lookup were still running.
        let queue = store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap();
        assert_eq!(queue.unplanned.len(), 1);
        let base = queue.unplanned[0];
        let plan = queue.groups.insert(base, ModuleGroups::default()).unwrap();
        assert!(plan.get().is_some());
        turn(&mut store, "left(1); left(2); fresh(1); fresh(2); first(1); first(2); right(1); right(2);");
        let queue = store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap();
        queue.apply_late_plans();
        assert_eq!(queue.unplanned, [base], "still waiting for the plan");
        assert_eq!(queue.pending.len(), 1);
        assert_eq!(queue.pending[0].batches.len(), 4);
        let (ticket, opened) = (queue.pending[0].ticket, queue.pending[0].opened);
        let crossings = queue.crossings;
        queue.crossings = opened + PLAN_CROSSINGS - 1;
        assert!(!Window::get().ready(&queue.pending[0], queue));
        queue.crossings += 1;
        assert!(Window::get().ready(&queue.pending[0], queue));
        queue.crossings = crossings;
        queue.groups.insert(base, plan);
        // A partner that gets hot before the next dispatch opens its group.
        turn(&mut store, "second(1); second(2);");
        let queue = store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap();
        assert_eq!(queue.pending.len(), 2);
        let total = |queue: &Queue| queue.pending.iter().fold((0, 0), |(heat, bytes), p| (heat + p.heat, bytes + p.bytes));
        let before = total(queue);
        queue.apply_late_plans();
        assert!(queue.unplanned.is_empty(), "applied once");
        assert!(total(queue) == before);
        assert_eq!(queue.pending.iter().map(|p| p.batches.len()).collect::<Vec<_>>(), [2, 2, 1]);
        assert_eq!(queue.pending.iter().map(|p| p.group.map(|g| g.count)).collect::<Vec<_>>(), [Some(2), Some(2), None]);
        assert!(queue.pending.iter().all(|p| p.opened == opened), "no wait starts over");
        assert_eq!(queue.pending[0].ticket, ticket);
        assert!(queue.pending[1].ticket != queue.pending[2].ticket);

        let requests = take_tier_up_requests(&mut store).unwrap();
        assert_eq!(requests.len(), 3);
        for request in requests {
            let planned = request.functions() == 2;
            assert_eq!(compile(&mut store, request), planned, "only the new function compiles");
        }
        turn(&mut store, "print([seed, left, right, first, second, fresh].map(f => f(1)).join());");
        assert_eq!(store.data().stdout, b"2,3,4,5,6,7\n");
        let _ = std::fs::remove_dir_all(directory);
    }

    /// Only part of a stored unit's functions got hot. Load it for them, but
    /// never compile the others, and only while this Store satisfies it.
    #[cfg(feature = "http")]
    #[test]
    fn node_module_cache_loads_a_whole_unit_for_its_hot_part() {
        use crate::units::tier_up_cache::TEST_STORE;
        if !crate::dynamic::tiered_modules() || !crate::units::module_cache::enabled()
            || !crate::units::tier_up_cache::enabled() || Window::get().functions < 2
            || Window::get().bytes < 128 { return; }
        let directory = cache_directory("node-part-of-group");
        // `left` calls a built-in that the frontend does not specialize.
        const SOURCES: &[(&str, &str)] = &[("part.mjs", "
            export function seed(n) { return n + 1; }
            export function left(n) { String(n); return n + 2; }
            export function right(n) { return n + 3; }
            globalThis.seed = seed; globalThis.left = left; globalThis.right = right;
        ")];
        // As a worker does, except for joining another Store's compile.
        let work = |store: &mut wasmtime::Store<crate::host::Host>, request: &mut TierUpRequest| {
            let engine = store.engine().clone();
            crate::units::on_compiler_thread(|| {
                TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "esm".into())));
                let hit = request.prepare_worker_cache(&engine)
                    .and_then(|record| request.load_group(&engine, &record));
                let result = hit.map_or_else(|| request.compile_on_worker(&engine, None, crate::units::script_module), Ok);
                TEST_STORE.with(|slot| *slot.borrow_mut() = None);
                result
            }).unwrap()
        };
        // The first dispatch of a launch reads the plan.
        let launch = || {
            let mut store = super::http::tests::modules(64, SOURCES, true);
            crate::dynamic::configure_node_tiering(&mut store);
            // Retain the fixture's dispatch barrier, without speculative HTTP expansion.
            store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap().http_promotions = None;
            turn(&mut store, "seed(1); seed(2);");
            let mut seed = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
            let seed = work(&mut store, &mut seed);
            assert!(install_tier_up(&mut store, seed).unwrap());
            store
        };

        #[derive(Clone, Copy, PartialEq, Debug)]
        enum Case { Cold, HotSince, OtherSince, SeenSame, Seen, Taken, Unproven, OtherParameters }
        use Case::*;
        for case in [Cold, HotSince, OtherSince, SeenSame, Seen, Taken, Unproven, OtherParameters] {
            // Some cases store the part's own code, which would win.
            let _ = std::fs::remove_dir_all(&directory);
            let mut store = launch();
            turn(&mut store, "left(1); left(2); right(1); right(2);");
            let mut pair = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
            assert!(pair.whole.is_none() && pair.batches.len() == 2);
            assert!(!crate::call_feedback::collecting() || pair.request.call_feedback.values().flatten()
                .any(|site| crate::call_feedback::native_code(site.target).is_some()), "the fixture must record a built-in");
            let compiled = work(&mut store, &mut pair);
            assert!(!compiled.cached && install_tier_up(&mut store, compiled).unwrap());

            let mut store = launch();
            turn(&mut store, if case == OtherParameters { "right('a'); right('b');" } else { "right(1); right(2);" });
            let mut part = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
            assert_eq!(part.functions(), 1, "no cold partner requested");
            assert_eq!(part.whole.as_ref().unwrap().ids.len(), 2);
            let mut result = work(&mut store, &mut part);
            // Whether this process records parameters at all.
            let typed = crate::param_feedback::collecting();
            if case == OtherParameters {
                assert_eq!(!part.request.param_feedback.is_empty(), typed);
                assert_eq!(result.whole.is_none(), typed, "compiled for its own facts");
                assert_eq!(result.cached, !typed);
            } else {
                assert!(result.cached);
                assert_eq!(result.whole.as_ref().unwrap().others.len(), 1);
            }
            match case {
                HotSince | Taken => turn(&mut store, "left(1); left(2);"),
                OtherSince => turn(&mut store, "left('a'); left('b');"),
                // Not hot yet, and its one call agrees with the code.
                SeenSame => turn(&mut store, "left(1);"),
                // Not hot yet, but its one call already rules the code out.
                Seen => turn(&mut store, "left('a');"),
                Unproven => {
                    // `left` stands for a callee without published native code.
                    let whole = result.whole.as_mut().unwrap();
                    let left = whole.others[0];
                    Arc::make_mut(&mut whole.profile).calls.push(left);
                }
                Cold | OtherParameters => {}
            }
            let waiting = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().pending.len() - 1;
            assert_eq!(waiting, usize::from(matches!(case, HotSince | OtherSince | Taken)), "the partner is not held back");
            let taken = (case == Taken).then(|| {
                let left = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
                assert!(left.whole.is_none(), "its partner is already dispatched");
                left
            });
            let rejected = matches!(case, Taken | Unproven) || typed && matches!(case, OtherSince | Seen);
            assert_eq!(install_tier_up(&mut store, result).unwrap(), !rejected, "{case:?}");
            if let Some(mut left) = taken {
                let left = work(&mut store, &mut left);
                assert!(!left.cached && install_tier_up(&mut store, left).unwrap());
            }
            if rejected {
                // Only hot functions compile, without another probe.
                let again = take_tier_up_requests(&mut store).unwrap();
                assert_eq!(again.len(), 1 + usize::from(case == OtherSince));
                for mut request in again {
                    assert!(request.functions() == 1 && request.whole.is_none(), "{case:?}");
                    if case == Unproven {
                        assert!(request.groups.is_none(), "the fallback must not split the saved group");
                    }
                    let compiled = work(&mut store, &mut request);
                    assert!(!compiled.cached && install_tier_up(&mut store, compiled).unwrap());
                }
            }
            turn(&mut store, "print(seed(1) * 100 + left(1) * 10 + right(1));");
            assert_eq!(store.data().stdout, b"234\n", "{case:?}");
            let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
            assert!(queue.pending.iter().all(|p| !p.dispatched), "{case:?}");
        }
        let _ = std::fs::remove_dir_all(directory);
    }

    /// A stored unit installs sooner than one that must be compiled, so more
    /// of the graph loads after it and the names it introduces move.
    #[cfg(feature = "http")]
    #[test]
    fn node_module_cache_ignores_when_the_first_unit_installed() {
        use crate::embedding::{self, ModuleAnswer, ModuleEntry};
        use crate::units::tier_up_cache::TEST_STORE;
        if !crate::dynamic::tiered_modules() || !crate::units::module_cache::enabled()
            || !crate::units::tier_up_cache::enabled() { return; }
        let directory = cache_directory("node-name-addresses");
        const SOURCES: &[(&str, &str)] = &[("early.mjs", "
            export function seed(n) { return n + 1; }
            globalThis.seed = seed;
        ")];
        let compile = |store: &mut wasmtime::Store<crate::host::Host>, mut request: TierUpRequest| {
            let engine = store.engine().clone();
            crate::units::on_compiler_thread(|| {
                TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "esm".into())));
                request.prepare_worker_cache(&engine);
                let result = request.compile_on_worker(&engine, None, crate::units::script_module);
                TEST_STORE.with(|slot| *slot.borrow_mut() = None);
                result
            }).unwrap()
        };
        let mut addresses = Vec::new();
        for warm in [false, true] {
            let mut store = super::http::tests::modules(64, SOURCES, true);
            crate::dynamic::configure_node_tiering(&mut store);
            store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap().http_promotions = None;
            turn(&mut store, "seed(1); seed(2);");
            let request = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
            let mut seed = Some(compile(&mut store, request));
            if warm {
                assert!(install_tier_up(&mut store, seed.take().unwrap()).unwrap());
                // Stands for the data of the units a warm launch has installed.
                turn(&mut store, "var placedByWarm = 'text that only the warm launch has placed by now';");
            }
            store.data_mut().module_loader = Some(Box::new(|_, _, key, _| ModuleAnswer::Ready {
                key: key.into(), url: key.into(), source: "
                    let namedOnlyByTheLateModule = 0;
                    globalThis.late = function (n) { namedOnlyByTheLateModule += n; return namedOnlyByTheLateModule; };
                ".into(),
            }));
            let runtime = store.data().embedded.dynamic.as_ref().unwrap().runtime();
            assert_eq!(embedding::import_module(&mut store, runtime, "late.mjs").unwrap(), ModuleEntry::Evaluated);
            if let Some(seed) = seed { assert!(install_tier_up(&mut store, seed).unwrap()); }
            turn(&mut store, "late(1); late(2);");
            let request = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
            addresses.push(request.ids.iter().flat_map(|&id| request.request.program.free(id).iter()
                .map(|(key, _)| key).collect::<Vec<_>>()).collect::<Vec<_>>());
            let late = compile(&mut store, request);
            assert_eq!(late.cached, warm);
            assert!(install_tier_up(&mut store, late).unwrap(), "no stale name");
            turn(&mut store, "print(late(4));");
            assert_eq!(store.data().stdout, b"7\n");
        }
        assert_ne!(addresses[0], addresses[1], "the fixture must move the captured name");
        let _ = std::fs::remove_dir_all(directory);
    }

    /// The first dispatch keeps one host name list. A module linked later adds
    /// only to the guest table. `new Function` then reads that table in full,
    /// and later tier-ups still compile against the first list.
    #[cfg(feature = "http")]
    #[test]
    fn node_name_snapshot_is_the_only_list_until_dynamic_code_needs_one() {
        use crate::embedding::{self, ModuleAnswer, ModuleEntry};
        if !crate::dynamic::tiered_modules() { return; }
        const SOURCES: &[(&str, &str)] = &[("early.mjs", "globalThis.seed = function (n) { return n + 1; };")];
        let mut store = super::http::tests::modules(64, SOURCES, false);
        crate::dynamic::configure_node_tiering(&mut store);
        store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap().http_promotions = None;
        let install = |store: &mut wasmtime::Store<crate::host::Host>, requests: Vec<TierUpRequest>| {
            for request in requests {
                let compiled = request.compile(store.engine(), crate::units::script_module).unwrap();
                assert!(install_tier_up(store, compiled).unwrap());
            }
        };

        turn(&mut store, "seed(1); seed(2);");
        let requests = take_tier_up_requests(&mut store).unwrap();
        assert!(!requests.is_empty());
        let (first, key) = (requests[0].request.names.clone(), requests[0].request.names_key);
        let state = store.data().offscript().dynamic.as_ref().unwrap();
        assert!(state.names.is_none(), "the snapshot must be the only holder");
        assert!(Arc::ptr_eq(&first, &state.background.as_ref().unwrap().stable_names.as_ref().unwrap().0));
        install(&mut store, requests);
        let state = store.data().offscript().dynamic.as_ref().unwrap();
        assert!(state.names.is_none(), "linking must not copy the names again");

        // No `turn` before `new Function`: compiling a script reads the names.
        store.data_mut().module_loader = Some(Box::new(|_, _, key, _| ModuleAnswer::Ready {
            key: key.into(), url: key.into(), source: "
                let laterBinding = 0;
                globalThis.laterOnlyProperty = 5;
                globalThis.late = function (n) { laterBinding += n; return laterBinding; };
                globalThis.made = new Function('n', 'return laterOnlyProperty + n;');
            ".into(),
        }));
        let runtime = store.data().embedded.dynamic.as_ref().unwrap().runtime();
        assert_eq!(embedding::import_module(&mut store, runtime, "late.mjs").unwrap(), ModuleEntry::Evaluated);
        let state = store.data().offscript().dynamic.as_ref().unwrap();
        let current = &state.names.as_ref().unwrap().2;
        assert!(current.len() > first.len() && current[..first.len()] == first[..]);
        assert_eq!((state.id, state.names_generation), (key.0, key.1 + 1), "a fresh list needs its own compiler layer");

        turn(&mut store, "late(1); late(2);");
        let requests = take_tier_up_requests(&mut store).unwrap();
        assert!(!requests.is_empty());
        assert!(requests.iter().all(|r| Arc::ptr_eq(&r.request.names, &first) && r.request.names_key == key));
        install(&mut store, requests);
        turn(&mut store, "print(late(4)); print(made(4)); print(new Function('return laterOnlyProperty * 2;')());");
        assert_eq!(store.data().stdout, b"7\n9\n10\n");
    }

    /// `Program::digest_against_names` leaves the address of a later name out
    /// of a module's identity, so nothing compiled may depend on it.
    #[cfg(feature = "http")]
    #[test]
    fn node_module_code_never_embeds_a_later_name_address() {
        use crate::embedding::{self, ModuleAnswer, ModuleEntry};
        use crate::units::tier_up_cache::{TEST_STORE, names_end};
        if !crate::dynamic::tiered_modules() || !crate::units::module_cache::enabled()
            || !crate::units::tier_up_cache::enabled() { return; }
        let directory = cache_directory("node-later-names");
        const SOURCES: &[(&str, &str)] = &[("early.mjs", "globalThis.seed = function (n) { return n + 1; };")];
        let mut store = super::http::tests::modules(64, SOURCES, true);
        crate::dynamic::configure_node_tiering(&mut store);
        store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap().http_promotions = None;
        turn(&mut store, "seed(1); seed(2);");
        // The first dispatch takes the snapshot, before `late.mjs` is linked.
        assert_eq!(take_tier_up_requests(&mut store).unwrap().len(), 1);
        // Read, written, captured again, under typeof, and as a property key.
        store.data_mut().module_loader = Some(Box::new(|_, _, key, _| ModuleAnswer::Ready {
            key: key.into(), url: key.into(), source: "
                let laterBinding = 0;
                globalThis.late = function (n) {
                    const inner = () => laterBinding + n;
                    laterBinding += n;
                    return { laterBinding: inner() }.laterBinding + typeof laterBinding;
                };
            ".into(),
        }));
        let runtime = store.data().embedded.dynamic.as_ref().unwrap().runtime();
        assert_eq!(embedding::import_module(&mut store, runtime, "late.mjs").unwrap(), ModuleEntry::Evaluated);
        turn(&mut store, "late(1); late(2);");
        let mut request = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
        let end = names_end(&request.request.names);
        let is_later = |key: i32| u32::try_from(key).is_ok_and(|key| key >= end);
        let program = request.request.program.clone();
        let later: Vec<i32> = request.ids.iter().flat_map(|&id| program.free(id).iter()
            .map(|(key, _)| key).filter(|&key| is_later(key)).collect::<Vec<_>>()).collect();
        assert!(!later.is_empty(), "the fixture must capture a name linked after the snapshot");
        assert!(later.iter().all(|&key| key as u32 + 8 < request.request.data_start));
        // Dependencies are recorded only for a batch with a cache identity.
        let engine = store.engine().clone();
        crate::units::on_compiler_thread(|| {
            TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "esm".into())));
            request.prepare_worker_cache(&engine);
            TEST_STORE.with(|slot| *slot.borrow_mut() = None);
            Ok(())
        }).unwrap();
        assert!(request.cache.is_some());
        let compile = |request: &TierUpRequest| crate::units::on_compiler_thread(||
            request.frontend(&*crate::units::runtime_metadata(request.variant, request.options)?)).unwrap();
        let (unit, dependencies) = compile(&request);
        // The same module, had other data been placed before its new names.
        let moved = program.bind(request.request.id_base, |key| Ok(if is_later(key) { key + 8 } else { key })).unwrap();
        assert_eq!(moved.digest_against_names(end), program.digest_against_names(end));
        assert_ne!(moved.native_digest(), program.native_digest());
        request.request.program = moved;
        assert!(later.iter().all(|key| request.request.late_names.contains_key(key)));
        request.request.late_names = std::mem::take(&mut request.request.late_names).into_iter()
            .map(|(key, name)| (key + 8, name)).collect();
        let (other, other_dependencies) = compile(&request);
        assert!(unit.wasm == other.wasm && unit.data == other.data, "code or data depends on a later name's address");
        assert_eq!(unit.names, other.names);
        assert_eq!(dependencies, other_dependencies);
        assert!(dependencies.iter().all(|(at, _)| *at < end));
        // Linking can only bind the name through the unit's own copy.
        let text: Vec<u8> = "laterBinding".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(unit.names.iter().any(|(_, name)| *name == text));
        let _ = std::fs::remove_dir_all(directory);
    }

    /// Captures of a module linked after the names snapshot use the slots its
    /// factories' plans recorded, and behave as in every other tier.
    #[cfg(feature = "http")]
    #[test]
    fn node_late_module_captures_use_slots() {
        use crate::embedding::{self, ModuleAnswer, ModuleEntry};
        if !crate::dynamic::tiered_modules() { return; }
        const SOURCES: &[(&str, &str)] = &[("early.mjs", "globalThis.seed = function (n) { return n + 1; };")];
        let store_after_snapshot = |source: &'static str| {
            let mut store = super::http::tests::modules(64, SOURCES, false);
            crate::dynamic::configure_node_tiering(&mut store);
            store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap().http_promotions = None;
            turn(&mut store, "seed(1); seed(2);");
            // The first dispatch takes the snapshot, before `late.mjs` is linked.
            assert_eq!(take_tier_up_requests(&mut store).unwrap().len(), 1);
            store.data_mut().module_loader = Some(Box::new(move |_, _, key, _| ModuleAnswer::Ready {
                key: key.into(), url: key.into(), source: source.into(),
            }));
            let runtime = store.data().embedded.dynamic.as_ref().unwrap().runtime();
            assert_eq!(embedding::import_module(&mut store, runtime, "late.mjs").unwrap(), ModuleEntry::Evaluated);
            store
        };

        let mut store = store_after_snapshot("
            function lateFactory(lateStep) {
                var lateTotal = 0;
                const lateScale = 2;
                function lateAdd(n) { lateTotal += n * lateScale + lateStep; return lateTotal; }
                return lateAdd;
            }
            globalThis.late = lateFactory(1);
        ");
        turn(&mut store, "late(1); late(2);");
        let mut request = take_tier_up_requests(&mut store).unwrap().pop().unwrap();
        let program = &request.request.program;
        let late = &request.request.late_names;
        for name in ["lateStep", "lateTotal", "lateScale"] {
            assert!(request.ids.iter().flat_map(|&id| program.free(id).iter()).any(|(key, placed)|
                late.get(&key).is_some_and(|late| late == name) && placed.get(key).is_some()), "{name} has no slot");
        }
        // Calls of the unit's cached by-name lookups (src/module_sites.rs).
        let by_name = |request: &TierUpRequest| {
            let (unit, _) = crate::units::on_compiler_thread(||
                request.frontend(&*crate::units::runtime_metadata(request.variant, request.options)?)).unwrap();
            wasmprinter::print_bytes(&unit.wasm).unwrap().lines()
                .filter(|line| line.trim_start().starts_with("call $fs_local_module_")).count()
        };
        assert_eq!(by_name(&request), 0);
        request.request.late_names.clear();
        assert_ne!(by_name(&request), 0, "the snapshot alone spells none of them");

        let expected = include_str!("../../tests/js/late-capture-slots.stdout");
        let mut store = store_after_snapshot(include_str!("../../tests/js/late-capture-slots.js"));
        let mut promoted = 0;
        for round in 0..4 {
            store.data_mut().stdout.clear();
            turn(&mut store, "runLateCaptures();");
            assert_eq!(std::str::from_utf8(&store.data().stdout).unwrap(), expected, "round {round}");
            promoted += finish_tier_up(&mut store).unwrap();
        }
        assert_ne!(promoted, 0);
    }

    #[cfg(feature = "http")]
    #[test]
    fn node_demand_preserves_hot_batches_while_workers_are_busy() {
        use std::sync::LazyLock;

        if !crate::dynamic::tiered_modules() { return; }
        static SOURCE: LazyLock<String> = LazyLock::new(|| {
            (0..100)
                .map(|i| format!("globalThis.warm{i} = function (n) {{ return n + {i}; }};\n"))
                .collect()
        });
        static SOURCES: LazyLock<[(&str, &str); 1]> =
            LazyLock::new(|| [("many.mjs", SOURCE.as_str())]);
        let mut store = super::http::tests::modules(64, &*SOURCES, true);
        crate::dynamic::configure_node_tiering(&mut store);
        // Retain the fixture's dispatch barrier, without speculative HTTP expansion.
        store.data_mut().embedded.dynamic.as_mut().unwrap().background.as_mut().unwrap().http_promotions = None;
        let calls: String = (0..100).map(|i| format!("warm{i}(1); warm{i}(2);")).collect();
        turn(&mut store, &calls);
        let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
        assert_eq!(queue.pending.iter().map(|p| p.batches.len()).sum::<usize>(), 100);
        assert!(queue.pending.iter().all(|p| p.batches.len() <= Window::get().effective_functions(&p.program)));
    }

    #[cfg(feature = "http")]
    #[test]
    fn http_oversized_program_keeps_heat_policy_and_flushes_at_turn_end() {
        let (mut store, _) = setup_base(Default::default());
        // Never exceed a host's batch allowance to prewarm cold code.
        enable_background_tier_up_workers(&mut store, 1, 1, false, crate::units::script_module).unwrap();
        assert_eq!(promote_http_program(&mut store).unwrap(), 0);
        let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
        assert!(queue.pending.is_empty());
        assert!(!queue.workers.as_ref().unwrap().started());
        turn(&mut store, "print(bgPendingOnly(3)); print(bgPendingOnly(7));");
        promote_http_program(&mut store).unwrap();
        let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
        assert!(queue.workers.as_ref().unwrap().started());
        finish_tier_up(&mut store).unwrap();
        assert_eq!(store.data().stdout, b"6\n14\n");
    }

    #[cfg(feature = "http")]
    #[test]
    fn http_large_program_promotes_request_bodies_and_preserves_init_heat() {
        let (mut store, _) = setup_base(Default::default());
        enable_background_tier_up_workers(&mut store, 64, 1, false, crate::units::script_module).unwrap();
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
        let source: String = (0..70).map(|n| format!("function httpF{n}(x) {{ return x + {n}; }}\n")).collect();
        let unit = crate::embedding::compile_lazy_script_unit(&mut store, &source, 1, &policy).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
        let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();

        turn(&mut store, "print(httpF0(7));");
        prepare_http_program(&mut store).unwrap();
        turn(&mut store, "print(httpF1(7));");
        assert_eq!(promote_http_program(&mut store).unwrap(), 0);
        let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
        assert!(queue.workers.as_ref().unwrap().http_heat.is_none());
        assert_eq!(queue.pending.len(), 1);
        assert!(queue.pending[0].origin != Origin::Demand);
        assert_eq!(queue.pending[0].batches.len(), 1);
        assert_eq!(finish_tier_up(&mut store).unwrap(), 1);

        // The untouched function is still cold. The second call to the init
        // helper must still trigger the ordinary two-entry threshold.
        turn(&mut store, "print(httpF2(7)); print(httpF1(8));");
        assert_eq!(finish_tier_up(&mut store).unwrap(), 0);
        turn(&mut store, "print(httpF0(8));");
        assert_eq!(finish_tier_up(&mut store).unwrap(), 1);
        assert_eq!(store.data().stdout, b"7\n8\n9\n9\n8\n");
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
            store.data_mut().offscript_mut().dynamic.as_mut().unwrap()
                .background.as_mut().unwrap().workers.as_mut().unwrap().reclaim = Some(|| {
                    assert!(std::thread::current().name().unwrap().starts_with("offscript-tier-"));
                    RECLAIMS.fetch_add(1, Ordering::Relaxed);
                    true
                });
            turn(&mut store, "print('cold');");
            assert_eq!(compiles.load(Ordering::Relaxed), 0, "tiny scripts start no worker/compiler");
            assert_eq!(RECLAIMS.load(Ordering::Relaxed), mode, "cold entries do not reclaim");
            assert!(!store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().workers.as_ref().unwrap().started());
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
            assert!(store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().pending.is_empty());
            assert_eq!(global_i32(&mut store, runtime, RuntimeGlobal::Tier0Top).unwrap(), 0);
            assert_eq!(store.data().stdout, b"cold\nmid-turn tier-up ok\n");
        }
    }

    /// Settling mid-run discards finished compiles. Their queue entries must
    /// leave with them: an orphaned "dispatched" entry has no job behind it,
    /// is never installed or dispatched again, keeps its program alive and
    /// holds its share of the batch limit for the Store's lifetime.
    #[test]
    fn settle_mid_run_releases_discarded_batches() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let (mut store, _) = setup_base(Default::default());
        store.data_mut().embedded.enable_lazy_profiling(true);
        // Compiles wait at this gate, so none installs during a round and
        // every settle discards finished results deterministically.
        let open = Arc::new(AtomicBool::new(false));
        let compiles = Arc::new(AtomicUsize::new(0));
        let (gate, count) = (open.clone(), compiles.clone());
        enable_background_tier_up_workers(&mut store, 64, 2, false, move |engine, wasm, full| {
            while !gate.load(Ordering::Acquire) { std::thread::sleep(std::time::Duration::from_millis(1)); }
            count.fetch_add(1, Ordering::Relaxed);
            crate::units::script_module(engine, wasm, full)
        }).unwrap();
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
        let run = |store: &mut wasmtime::Store<crate::host::Host>, source: &str| {
            let unit = crate::embedding::compile_lazy_script_unit(store, source, 1, &policy).unwrap();
            let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
            let entry = crate::embedding::link_lazy_script_unit(store, &unit, &module).unwrap();
            entry.call(&mut *store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        };
        let hot = |name: &str| {
            let mut source = String::new();
            for i in 0..16 { source += &format!("function {name}{i}(x) {{ var y = x * {i}; return y + {i}; }}\n"); }
            source += &format!("var {name}Sum = 0;\nfor (var r = 0; r < 40; r++) {{\n");
            for i in 0..16 { source += &format!("  {name}Sum += {name}{i}(r);\n"); }
            source += "}\n";
            source
        };
        let queued = |store: &wasmtime::Store<crate::host::Host>| {
            let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
            (queue.pending.len(), queue.pending.iter().map(|p| p.batches.len()).sum::<usize>())
        };
        let mut settled = 0;
        for round in 0..4 {
            open.store(false, Ordering::Release);
            run(&mut store, &hot(&format!("round{round}_")));
            open.store(true, Ordering::Release);
            settled += settle_tier_up_compiles(&mut store, std::time::Duration::from_secs(120));
            let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
            assert!(queue.pending.iter().all(|p| !p.dispatched), "round {round}: a settled batch stayed dispatched");
        }
        assert!(settled > 0, "the rounds must leave compiles for settling");
        take_tier_up_totals(&mut store);
        // A fresh hot script, and a settled script's functions run again,
        // both still tier up.
        open.store(true, Ordering::Release);
        let mut again = hot("fresh_");
        again += "for (var k = 0; k < 600; k++) { round0_0(k); round0_1(k); }\n";
        run(&mut store, &again);
        finish_tier_up(&mut store).unwrap();
        let totals = take_tier_up_totals(&mut store);
        assert!(totals.installations > 0, "tier-up stopped after mid-run settles: {totals:?}");
        assert_eq!(queued(&store), (0, 0), "queue entries leaked");
        // The installed functions keep working.
        turn(&mut store, "print(fresh_Sum + ' ' + round0_Sum + ' ' + round0_1(2));");
        let expected = (0..40).map(|r| (0..16).map(|i| r * i + i).sum::<i64>()).sum::<i64>();
        assert_eq!(String::from_utf8_lossy(&store.data().stdout), format!("{expected} {expected} 3\n"));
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
            let base = store.data().offscript().dynamic.as_ref().unwrap().lazy_scripts.last().unwrap().base;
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
        let state = store.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        state.eval_threshold = std::num::NonZeroU32::new(3);
        let history = TierUpHistory::default();
        let offers = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = offers.clone();
        enable_tier_up_checkpoints(&mut store, history, move |mut store| {
            for result in take_cached_tier_ups(&mut store, 64) {
                let state = store.data().offscript().dynamic.as_ref().unwrap();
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
        let state = store.data_mut().offscript_mut().dynamic.as_mut().unwrap();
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

    pub(super) fn cache_directory(name: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!("offscript-tier-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        directory
    }

    const CACHED: &str = "function twice(x) { return x * 2; }
        function sum(list) { var total = 0; for (var i = 0; i < list.length; i++) total += twice(list[i]); return total; }
        var result = 0;
        for (var round = 0; round < 50; round++) result += sum([1, 2, 3]);
        print('sum ' + result);";

    #[test]
    fn tier_up_cache_replays_before_a_sibling_runs_and_guards_new_values() {
        let directory = cache_directory("partial-profile");
        let cache = Some((directory.as_path(), "build-a"));
        // On a cold run these two bodies coalesce. On replay the first
        // request dispatches immediately, before the second body has run.
        let source = "function early(x) { return x + 1; }
            function late(x) { return x + 2; }
            print(early(firstInput) + ' ' + early(2));
            print(late(nextInput) + ' ' + late(nextInput));";
        let run = |inputs| run_cached_profile(source, cache, Some(inputs));
        let (first, cold) = run("var firstInput = 1, nextInput = 3;");
        assert_eq!(first, "2 3\n5 5\n");
        assert_eq!(cold, 1);
        let (second, warm) = run("var firstInput = 1, nextInput = 'a';");
        assert_eq!(second, "2 3\na2 a2\n");
        assert_eq!(warm, 0, "replay before seeing the later function's input");
        // The threshold crossing happens before the second call records
        // its argument, so place the conflicting input on the first call.
        let (third, changed) = run("var firstInput = 'b', nextInput = 3;");
        assert_eq!(third, "b1 3\n5 5\n");
        assert_eq!(changed, 1, "conflicting feedback on the early function requires fresh code");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn tier_up_cache_reuses_broader_guards_after_both_functions_run() {
        let directory = cache_directory("broader-profile");
        let cache = Some((directory.as_path(), "build-a"));
        // Cold compilation sees mixed values for y. Both functions have
        // already run by the first hot crossing on the second launch, but
        // that prefix only includes a number for y.
        let source = "function add(x, y) { return x + y; }
            function twice(x) { return x * 2; }
            print(twice(1) + ' ' + add(first, arg));
            print(add(2, 3) + ' ' + twice(2));
            print(add(4, 'z') + ' ' + twice('5'));";
        let run = |inputs| run_cached_profile(source, cache, Some(inputs));
        let (cold, compiles) = run("var first = 1, arg = 'a';");
        assert_eq!(cold, "2 1a\n5 4\n4z 10\n");
        assert_eq!(compiles, 1);
        let (warm, compiles) = run("var first = 1, arg = 2;");
        assert_eq!(warm, "2 3\n5 4\n4z 10\n");
        assert_eq!(compiles, 0, "a generic parameter covers a numeric prefix");
        let (changed, compiles) = run("var first = 's', arg = 2;");
        assert_eq!(changed, "2 s2\n5 4\n4z 10\n");
        assert_eq!(compiles, 1, "the numeric guard on x still matters");
        let _ = std::fs::remove_dir_all(directory);
    }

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
    fn async_blocks_use_their_source_functions_call_feedback() {
        let (mut store, _) = setup(Default::default(), 64);
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(4), batch_bytes: 4096, ..Default::default() };
        let source = r#"
            function observed(x) { return x + 1; }
            async function relay_block(f, x) { return await f(x); }
            for (var i = 0; i < 30; i++) relay_block(observed, i);
        "#;
        let unit = crate::embedding::compile_lazy_script_unit(&mut store, source, 1, &policy).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
        let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        let mut guarded = false;
        for request in take_tier_up_requests(&mut store).unwrap() {
            let compiled = request.compile(testing::engine(), |engine, wasm, full| {
                let wat = wasmprinter::print_bytes(wasm)?;
                guarded |= wat.split("\n  (func ").any(|body|
                    body.lines().next().is_some_and(|name| name.contains("fs_async_relay_block"))
                        && (body.contains("call $fs_local_direct_target")
                            || body.contains("call $fs_local_direct_agnostic_target")
                            // An inlined guard calls the observed body on
                            // a speculative arithmetic bailout.
                            || body.contains("call $fs_scalar_body_observed")));
                crate::units::script_module(engine, wasm, full)
            }).unwrap();
            assert!(install_tier_up(&mut store, compiled).unwrap());
        }
        assert!(guarded, "a call in a continuation should use the original site's observed target");
        turn(&mut store, r#"
            relay_block(observed, 5).then(x => print(x));
            relay_block(x => x - 1, 5).then(x => print(x));
            __fsDrain();
        "#);
        assert_eq!(store.data().stdout, b"6\n4\n");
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
                            || body.contains("call $fs_local_direct_agnostic_target")
                            || body.contains("call $fs_scalar_body_feedbackTarget")));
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
        assert!(store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().pending.is_empty());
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
        let queue = store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap();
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
                .offscript()
                .dynamic
                .as_ref()
                .unwrap()
                .lazy_translation_attempts;
            turn(&mut store, "bgBefore(); __fsDrain();");
            assert_eq!(
                store
                    .data()
                    .offscript()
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
                .offscript()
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
                    .offscript()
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
            .offscript()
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
    fn script_call_feedback_crosses_stores_and_keeps_conflicting_sites_polymorphic() {
        use crate::call_feedback::script;
        use crate::dynamic::ScriptSnapshot;
        use crate::param_feedback::source_hash;

        let source = include_str!("../../tests/js/script-call-feedback.js");
        let options = crate::JavascriptOptions::default();
        let history = TierUpHistory::default();
        let train = |mode: u32| {
            let (mut store, _) = setup(options, 64);
            enable_tier_up_checkpoints(&mut store, history.clone(), |_| Ok(())).unwrap();
            turn(&mut store, &format!("globalThis.callFeedbackMode = {mode};"));
            let policy = crate::lazy::LazyOptions {
                tier_threshold: Some(2), batch_bytes: 1, ..Default::default()
            };
            let unit = crate::embedding::compile_lazy_script_unit(&mut store, source, 1, &policy).unwrap();
            let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
            let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
            entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            assert!(!take_tier_up_requests(&mut store).unwrap().is_empty());
        };
        let snapshot = || ScriptSnapshot::independent(Variant::Script, options, source.to_owned());
        let caller = source.find("function callFeedbackCallback").unwrap() as u32;
        let callee = source.find("function callFeedbackAdd").unwrap() as u32;
        let hash = source_hash(source);
        let callback_record = || history.script_calls(hash).into_iter().find(|entry| entry.site.0 == caller);

        train(0);
        let recorded = callback_record().expect("callback site recorded in the source-keyed history");
        assert_eq!(recorded.site.2, source.find("fn(x, 1)").unwrap() as u32 - caller);
        assert_eq!(recorded.target.0, callee);
        let trained = snapshot().with_history(&history);
        let empty = snapshot().with_history(&TierUpHistory::default());
        assert!(empty.request.script_call_feedback.is_empty());
        assert_eq!(empty.encode().unwrap(), snapshot().encode().unwrap());
        assert_ne!(trained.cache_key_material().unwrap(), empty.cache_key_material().unwrap());
        assert_ne!(trained.cache_bucket_material().unwrap(), empty.cache_bucket_material().unwrap());
        let encoded = trained.encode().unwrap();
        let transferred = ScriptSnapshot::decode(&encoded).unwrap();
        let mut param_only = ScriptSnapshot::decode(&encoded).unwrap();
        Arc::make_mut(&mut param_only.request).script_call_feedback.clear();
        assert_ne!(param_only.cache_key_material().unwrap(), transferred.cache_key_material().unwrap());
        assert_ne!(param_only.cache_bucket_material().unwrap(), transferred.cache_bucket_material().unwrap());
        assert_eq!(transferred.request.script_call_feedback, trained.request.script_call_feedback);
        assert_eq!(transferred.request.param_feedback, trained.request.param_feedback);
        let unit = crate::dynamic::compile_script_snapshot(&transferred).unwrap();
        let wat = wasmprinter::print_bytes(&unit.wasm).unwrap();
        for (caller, callee) in [
            ("callFeedbackCallback", "callFeedbackAdd"),
            ("callFeedbackMethod", "callFeedbackAdd"),
            ("callFeedbackStored", "callFeedbackAdd"),
            ("callFeedbackDirect", "callFeedbackThrow"),
        ] {
            assert!(wat.split("\n  (func ").any(|body|
                body.lines().next().is_some_and(|name| name.contains(&format!("fs_scalar_body_{caller}")))
                    && (body.contains(&format!("call $fs_scalar_body_{callee}"))
                        || body.contains("call_indirect")
                        || body.contains("ref.test (ref $Function)")
                        || body.contains("br_on_cast_fail"))),
                "{caller} did not emit a direct or inline guard for {callee}");
        }
        // Stale feedback nominates Add, but most calls here pass Subtract.
        // The actual Add is called once with a coercion that throws.
        let (mut fresh, _) = setup(options, 64);
        turn(&mut fresh, "globalThis.callFeedbackMode = 2;");
        let module = crate::units::script_module(testing::engine(), &unit.wasm, true).unwrap();
        let entry = link_script_unit(&mut fresh, &unit, &module).unwrap();
        entry.call(&mut fresh, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();

        train(1);
        assert!(callback_record().is_none(), "a new target invalidates the old one");
        train(0);
        assert!(callback_record().is_none(), "a conflicting site stays polymorphic");

        let mut malformed = empty.encode().unwrap();
        malformed.extend_from_slice(script::EXTENSION);
        malformed.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(ScriptSnapshot::decode(&malformed).is_err());
        // Equal source positions in a trailer are malformed, even when
        // both nominated spans are individually valid.
        let mut duplicate = empty.encode().unwrap();
        script::append_extension(&mut duplicate, &vec![recorded, recorded]).unwrap();
        assert!(ScriptSnapshot::decode(&duplicate).is_err());
    }

    #[test]
    fn linked_namespace_can_decline_origin_feedback() {
        let source = "function leaf(x) { return x + 1; } function call(f, x) { return f(x); }
for (var i = 0; i < 40; i++) call(leaf, i);";
        let policy = crate::lazy::LazyOptions {
            tier_threshold: Some(2), batch_bytes: 1, ..Default::default()
        };
        let hash = crate::param_feedback::source_hash(source);
        for (at_link, at_capture) in [(true, true), (false, true), (true, false)] {
            let (mut store, _) = setup(Default::default(), 64);
            let history = TierUpHistory::default();
            enable_tier_up_checkpoints(&mut store, history.clone(), |_| Ok(())).unwrap();
            let unit = crate::embedding::compile_lazy_script_unit(&mut store, source, 1, &policy).unwrap();
            let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
            store.data_mut().deny_tier_up_history = !at_link;
            let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
            entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            store.data_mut().deny_tier_up_history = !at_capture;
            assert!(!take_tier_up_requests(&mut store).unwrap().is_empty());
            let permitted = at_link && at_capture;
            assert_eq!(!history.script_calls(hash).is_empty(), permitted);
            assert_eq!(!history.param_feedback(hash).is_empty(), permitted);
        }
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
            "offscript-poly-replay-{}-{}",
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
                    // Its plain body reads the loop's elements into lazy pairs
                    // (src/numeric_locals.rs), so a speculative copy adds no
                    // unboxed reads and is declined; the plain body keeps its
                    // direct calls. A copy that is accepted must keep its
                    // in-loop fast paths.
                    assert!(
                        spec_fn == gen_fn || spec_fn > gen_fn * 2,
                        "findOptimalSegmentationInternal: a speculative copy must keep its in-loop fast paths (got {gen_fn} -> {spec_fn})",
                    );
                    saw_pd_specialized = true;
                }
            }
        }
        assert!(saw_pd_specialized, "perf_dashboard_segmentation must tier up");
        eprintln!(
            "MAX PER-FUNCTION WASM GROWTH: {:.2}x ({}: {} -> {} B)",
            max_fn_ratio.0, max_fn_ratio.1, max_fn_ratio.2, max_fn_ratio.3
        );
        eprintln!(
            "MAX PER-UNIT WASM GROWTH:     {:.2}x ({}: {} -> {} B)",
            max_unit_ratio.0, max_unit_ratio.1, max_unit_ratio.2, max_unit_ratio.3
        );
    }

    // ---- Reviewer (revcallfb) differential harness and reproducers ----

    fn revcallfb_train(history: &TierUpHistory, source: &str, prelude: &str) {
        let options = crate::JavascriptOptions::default();
        let (mut store, _) = setup(options, 64);
        enable_tier_up_checkpoints(&mut store, history.clone(), |_| Ok(())).unwrap();
        turn(&mut store, prelude);
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() };
        let unit = crate::embedding::compile_lazy_script_unit(&mut store, source, 1, &policy).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
        let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        for _ in 0..64 { if take_tier_up_requests(&mut store).unwrap().is_empty() { break; } }
    }

    /// Compile the snapshot after a wire round trip and run it in a fresh
    /// Store. Returns the output (plus any error) and the Wasm size.
    fn revcallfb_run(snapshot: &crate::dynamic::ScriptSnapshot, prelude: &str) -> (String, usize) {
        let options = crate::JavascriptOptions::default();
        let encoded = snapshot.encode().unwrap();
        let decoded = match crate::dynamic::ScriptSnapshot::decode(&encoded) {
            Ok(decoded) => decoded,
            Err(error) => return (format!("DECODE ERROR {error:#}"), 0),
        };
        let unit = match crate::dynamic::compile_script_snapshot(&decoded) {
            Ok(unit) => unit,
            Err(error) => return (format!("COMPILE ERROR {error:#}"), 0),
        };
        let (mut fresh, _) = setup(options, 64);
        turn(&mut fresh, prelude);
        let module = match crate::units::script_module(testing::engine(), &unit.wasm, true) {
            Ok(module) => module,
            Err(error) => return (format!("MODULE ERROR {error:#}"), unit.wasm.len()),
        };
        let entry = link_script_unit(&mut fresh, &unit, &module).unwrap();
        let result = entry.call(&mut fresh, &[], &mut [wasmtime::Val::AnyRef(None)]);
        let mut output = String::from_utf8_lossy(&fresh.data().stdout).into_owned();
        if let Err(error) = result { output.push_str(&format!("\nRUN ERROR {error:#}")); }
        (output, unit.wasm.len())
    }

    fn revcallfb_diff(label: &str, expected: &str, actual: &str) -> usize {
        if expected == actual { return 0; }
        let mut count = 0;
        let (a, b): (Vec<_>, Vec<_>) = (expected.lines().collect(), actual.lines().collect());
        for i in 0..a.len().max(b.len()) {
            let (x, y) = (a.get(i).copied().unwrap_or("<none>"), b.get(i).copied().unwrap_or("<none>"));
            if x == y { continue; }
            let (xs, ys): (Vec<_>, Vec<_>) = (x.split(" | ").collect(), y.split(" | ").collect());
            if xs.len() == ys.len() && xs.len() > 1 {
                for (p, q) in xs.iter().zip(&ys) {
                    if p != q { count += 1; if count <= 12 { eprintln!("REVDIFF {label} line {i} [{}]: plain `{p}` fed `{q}`", xs[0].split(' ').next().unwrap_or("")); } }
                }
            } else {
                count += 1;
                if count <= 12 { eprintln!("REVDIFF {label} line {i}: plain `{}` fed `{}`", &x[..x.len().min(300)], &y[..y.len().min(300)]); }
            }
        }
        count
    }

    fn revcallfb_with_table(source: &str, table: crate::call_feedback::script::ScriptTable) -> crate::dynamic::ScriptSnapshot {
        let mut snapshot = crate::dynamic::ScriptSnapshot::independent(Variant::Script, crate::JavascriptOptions::default(), source.to_owned());
        Arc::make_mut(&mut snapshot.request).script_call_feedback = table;
        snapshot
    }

    /// Trained and injected tables against a plain compile of the same source.
    /// Each training mode runs with the history (parameter and call feedback)
    /// and with the call table alone; then every recorded site is nominated
    /// to every known span in turn.
    fn revcallfb_matrix(source: &str, modes: u32) -> usize {
        use crate::call_feedback::script::Site;
        use crate::dynamic::ScriptSnapshot;
        let options = crate::JavascriptOptions::default();
        let plain = || ScriptSnapshot::independent(Variant::Script, options, source.to_owned());
        let hash = crate::param_feedback::source_hash(source);
        let run_modes: Vec<u32> = std::env::var("REVCALLFB_RUN_MODES").ok()
            .map(|v| v.split(',').filter_map(|m| m.parse().ok()).collect()).unwrap_or_else(|| vec![0, 6]);
        let train_modes: Vec<u32> = std::env::var("REVCALLFB_TRAIN_MODES").ok()
            .map(|v| v.split(',').filter_map(|m| m.parse().ok()).collect()).unwrap_or_else(|| (0..modes).collect());
        let stacks = std::env::var_os("REVCALLFB_NO_STACK").is_none();
        let prelude = |mode: u32| format!("globalThis.revMode = {mode}; globalThis.revDepth = true; globalThis.revStack = {stacks};");
        let mut baseline = std::collections::BTreeMap::new();
        for &mode in &run_modes { baseline.insert(mode, revcallfb_run(&plain(), &prelude(mode))); }
        let mut differences = 0;
        let mut spans = std::collections::BTreeSet::new();
        let mut sites = std::collections::BTreeSet::new();
        for &train in &train_modes {
            let history = TierUpHistory::default();
            revcallfb_train(&history, source, &prelude(train));
            let table = history.script_calls(hash);
            for site in &table { spans.insert((site.site.0, site.site.1)); spans.insert(site.target); sites.insert(site.site); }
            if std::env::var_os("REVCALLFB_VERBOSE").is_some() { eprintln!("REVTRAIN mode {train}: {} sites: {}", table.len(), revcallfb_describe(source, &table)); }
            for (kind, fed) in [("history", plain().with_history(&history)), ("table", revcallfb_with_table(source, table.clone()))] {
                for &mode in &run_modes {
                    let (output, size) = revcallfb_run(&fed, &prelude(mode));
                    let (expected, plain_size) = &baseline[&mode];
                    eprintln!("REVRUN trained {train} ({} sites, {kind}) run {mode}: wasm {plain_size} -> {size}", table.len());
                    differences += revcallfb_diff(&format!("trained {train} {kind} run {mode}"), expected, &output);
                }
            }
        }
        let spans: Vec<_> = spans.into_iter().collect();
        let sites: Vec<_> = sites.into_iter().collect();
        eprintln!("REVINJECT {} sites, {} spans", sites.len(), spans.len());
        if std::env::var_os("REVCALLFB_NO_INJECT").is_none() {
            let only: Option<Vec<usize>> = std::env::var("REVCALLFB_ROTATIONS").ok().map(|v| v.split(',').filter_map(|m| m.parse().ok()).collect());
            for rotation in 0..spans.len() {
                if only.as_ref().is_some_and(|only| !only.contains(&rotation)) { continue; }
                let table: Vec<Site> = sites.iter().enumerate().map(|(i, &site)| Site { site, target: spans[(i + rotation) % spans.len()] }).collect();
                if only.is_some() { eprintln!("REVROT {rotation}: {}", revcallfb_describe(source, &table)); }
                let fed = revcallfb_with_table(source, table);
                let mode = run_modes[rotation % run_modes.len()];
                let (output, size) = revcallfb_run(&fed, &prelude(mode));
                let (expected, plain_size) = &baseline[&mode];
                eprintln!("REVRUN rotation {rotation} run {mode}: wasm {plain_size} -> {size}");
                differences += revcallfb_diff(&format!("rotation {rotation} run {mode}"), expected, &output);
            }
        }
        differences
    }

    #[test]
    fn revcallfb_differential() {
        assert_eq!(revcallfb_matrix(include_str!("../../tests/js/revcallfb-kinds.js"), 22), 0, "feedback changed observable output");
    }

    /// Direct eval and `with` around trained sites (the regression runner
    /// cannot compile direct eval, so this source lives here).
    #[test]
    fn revcallfb_eval_differential() {
        let source = "var revMode = globalThis.revMode || 0;\n\
function evTarget(a, b) { return evId(a) + b; }\n\
function evOther(a, b) { return evId(a) - b; }\n\
function evId(x) { return x; }\n\
function evCall(f, a) { eval(\"var evShadow = 1\"); return f(a, 1); }\n\
function evLocal(f, a) { eval(revMode ? \"var f = evOther\" : \"0\"); return f(a, 1); }\n\
function evName(a) { eval(revMode ? \"var evTarget = evOther\" : \"0\"); return evTarget(a, 1); }\n\
function evWith(o, a) { with (o) { return evTarget(a, 1); } }\n\
function evWithLocal(o, f, a) { with (o) { return f(a, 1); } }\n\
var out = [];\n\
for (var i = 0; i < 40; i++) { evCall(evTarget, i); evLocal(evTarget, i); evName(i); evWith({}, i); evWithLocal({}, evTarget, i); }\n\
out.push(evCall(evTarget, 7), evCall(evOther, 7), evLocal(evTarget, 7), evName(7), evWith({}, 7), evWith({ evTarget: evOther }, 7),\n\
  evWithLocal({}, evTarget, 7), evWithLocal({ f: evOther }, evTarget, 7));\n\
print(out.join());\n";
        assert_eq!(revcallfb_matrix(source, 2), 0, "feedback changed observable output");
    }

    #[test]
    fn revcallfb_misc_differential() {
        assert_eq!(revcallfb_matrix(include_str!("../../tests/js/revcallfb-misc.js"), 5), 0, "feedback changed observable output");
    }

    /// Arrows as observed targets: direct when the body ignores its receiver,
    /// the ordinary call when it reads `this`, `arguments`, `new.target` or
    /// `super` lexically.
    #[test]
    fn revcallfb_arrows_differential() {
        assert_eq!(revcallfb_matrix(include_str!("../../tests/js/revcallfb-arrows.js"), 13), 0, "feedback changed observable output");
    }

    #[test]
    fn revcallfb_leaves_differential() {
        assert_eq!(revcallfb_matrix(include_str!("../../tests/js/revcallfb-leaves.js"), 43), 0, "feedback changed observable output");
    }

    fn revcallfb_plain(source: &str) -> crate::dynamic::ScriptSnapshot {
        crate::dynamic::ScriptSnapshot::independent(Variant::Script, crate::JavascriptOptions::default(), source.to_owned())
    }

    fn revcallfb_describe(source: &str, table: &crate::call_feedback::script::ScriptTable) -> String {
        let name = |span: (u32, u32)| source.get(span.0 as usize..span.1 as usize).unwrap_or("<bad span>").chars().take(24).collect::<String>().replace(['\n', '\r'], " ");
        table.iter().map(|s| format!("[{}+{} -> {}]", name((s.site.0, s.site.1)), s.site.2, name(s.target))).collect::<Vec<_>>().join(" ")
    }

    /// A strict tail call through a trained site must stay a tail call.
    #[test]
    fn revcallfb_tail_calls() {
        let source = "function tailId(x) { return x; }\n\
function tailLoop(self, n, acc) { \"use strict\"; if (n === 0) return acc; return self(self, n - 1, acc + 1); }\n\
function tailVia(f, n) { \"use strict\"; return f(n); }\n\
var total = 0;\n\
for (var i = 0; i < 40; i++) total += tailVia(tailId, i);\n\
var depth = globalThis.revDeep ? 300000 : 50;\n\
try { print(tailLoop(tailLoop, depth, 0), total); } catch (e) { print(e.name); }\n";
        let history = TierUpHistory::default();
        revcallfb_train(&history, source, "globalThis.revDeep = false;");
        let table = history.script_calls(crate::param_feedback::source_hash(source));
        eprintln!("REVTAIL table: {}", revcallfb_describe(source, &table));
        let (expected, plain_size) = revcallfb_run(&revcallfb_plain(source), "globalThis.revDeep = true;");
        let (actual, size) = revcallfb_run(&revcallfb_plain(source).with_history(&history), "globalThis.revDeep = true;");
        eprintln!("REVTAIL plain `{}` fed `{}` wasm {plain_size} -> {size}", expected.trim(), actual.trim());
        assert_eq!(expected, actual);
    }

    /// Byte positions with a BOM, a hashbang, CRLF and non-ASCII text.
    #[test]
    fn revcallfb_positions() {
        let body = "/* é😀 */ function posAdd(a, b) { return posId(a) + b; }\n\
function posId(x) { return x; }\n\
function posCall(f, x) { var s = \"ééé😀\"; return f(x, 1) + s.length; }\n\
var o = { \"ключ\": function (f, x) { return f(x, 2) /* é */ + f(x, 3); } };\n\
var t = 0; for (var i = 0; i < 40; i++) t += posCall(posAdd, i) + o[\"ключ\"](posAdd, i); print(t);\n";
        let variants = [
            ("plain", body.to_owned()),
            ("bom", format!("\u{feff}{body}")),
            ("hashbang", format!("#!/usr/bin/env é\n{body}")),
            ("crlf", body.replace('\n', "\r\n")),
            ("ls", body.replace('\n', "\u{2028}")),
            ("bom+crlf", format!("\u{feff}{body}").replace('\n', "\r\n")),
            ("hashbang+crlf", format!("#!x é\n{body}").replace('\n', "\r\n")),
        ];
        let mut failures = 0;
        for (name, source) in &variants {
            let history = TierUpHistory::default();
            revcallfb_train(&history, source, "0;");
            let table = history.script_calls(crate::param_feedback::source_hash(source));
            let (expected, plain_size) = revcallfb_run(&revcallfb_plain(source), "0;");
            let (actual, size) = revcallfb_run(&revcallfb_with_table(source, table.clone()), "0;");
            eprintln!("REVPOS {name}: {} sites {} | plain `{}` fed `{}` wasm {plain_size} -> {size}", table.len(),
                revcallfb_describe(source, &table), expected.trim(), actual.trim());
            if expected != actual || table.len() != 4 || size <= plain_size { failures += 1; eprintln!("REVPOS {name}: UNEXPECTED"); }
        }
        assert_eq!(failures, 0);
    }

    fn revcallfb_guards(wat: &str, function: Option<&str>) -> usize {
        wat.split("\n  (func ").filter(|body| function.is_none_or(|name|
            body.lines().next().is_some_and(|line| line.split_whitespace().next().is_some_and(|n| n.trim_start_matches('$').trim_start_matches("fs_scalar_body_") == name))))
            .map(|body| body.matches("call $fs_local_method").count() + body.matches("call $fs_direct_target").count() + body.matches("call $fs_local_direct").count()).sum()
    }

    /// Four per caller and 256 per unit.
    #[test]
    fn revcallfb_caps() {
        for singles in [20usize, 300] {
        let mut source = String::from("function capId(x) { return x; }\nfunction capTarget(a, b) { return capId(a) + b; }\n");
        source.push_str("function capMany(f, x) {");
        for i in 0..10 { source.push_str(&format!(" var r{i} = f(x, 1);")); }
        source.push_str(" return r0 + r1 + r2 + r3 + r4 + r5 + r6 + r7 + r8 + r9; }\n");
        source.push_str("function capSum(f, x) { var r = 0;");
        for _ in 0..3 { source.push_str(" r += f(x, 1);"); }
        source.push_str(" return r; }\n");
        for i in 0..singles { source.push_str(&format!("function cap{i}(f, x) {{ return f(x, 1); }}\n")); }
        source.push_str("var sum = 0;\nfor (var i = 0; i < 6; i++) { sum += capMany(capTarget, i); sum += capSum(capTarget, i);");
        for i in 0..singles { source.push_str(&format!(" sum += cap{i}(capTarget, i);")); }
        source.push_str(" }\nprint(sum);\n");
        // Every caller's sites, nominated to capTarget, as training would
        // (the test queue only promotes 64 functions per Store).
        let line = |needle: &str| { let start = source.find(needle).unwrap(); (start as u32, (start + source[start..].find('\n').unwrap()) as u32) };
        let target = line("function capTarget(");
        let mut table = Vec::new();
        let many = line("function capMany(");
        for (at, _) in source[many.0 as usize..many.1 as usize].match_indices("f(x, 1)") {
            table.push(crate::call_feedback::script::Site { site: (many.0, many.1, at as u32), target });
        }
        let sum = line("function capSum(");
        for (at, _) in source[sum.0 as usize..sum.1 as usize].match_indices("f(x, 1)") {
            table.push(crate::call_feedback::script::Site { site: (sum.0, sum.1, at as u32), target });
        }
        for i in 0..singles {
            let caller = line(&format!("function cap{i}("));
            let at = source[caller.0 as usize..caller.1 as usize].find("f(x, 1)").unwrap() as u32;
            table.push(crate::call_feedback::script::Site { site: (caller.0, caller.1, at), target });
        }
        table.sort_by_key(|site| site.site);
        let history = TierUpHistory::default();
        revcallfb_train(&history, &source, "0;");
        let trained = history.script_calls(crate::param_feedback::source_hash(&source));
        assert!(trained.iter().filter(|site| site.target == target).count() > 20 && trained.iter().filter(|site| site.target == target).all(|site| table.contains(site)), "hand-made sites differ from recorded ones");
        eprintln!("REVCAPS {} trained sites all appear in the {} hand-made ones", trained.len(), table.len());
        let fed = revcallfb_with_table(&source, table.clone());
        let plain_unit = crate::dynamic::compile_script_snapshot(&revcallfb_plain(&source)).unwrap();
        let fed_unit = crate::dynamic::compile_script_snapshot(&fed).unwrap();
        let plain_wat = wasmprinter::print_bytes(&plain_unit.wasm).unwrap();
        let fed_wat = wasmprinter::print_bytes(&fed_unit.wasm).unwrap();
        let unit = revcallfb_guards(&fed_wat, None) as isize - revcallfb_guards(&plain_wat, None) as isize;
        let count = |wat: &str| wat.split("\n  (func ").filter(|body| body.lines().next().is_some_and(|l| l.contains("capMany")))
            .map(|body| body.matches("call $fs_local_method").count() + body.matches("call $fs_direct_target").count() + body.matches("call $fs_local_direct").count()).sum::<usize>() as isize;
        let many = count(&fed_wat) - count(&plain_wat);
        eprintln!("REVCAPS {singles} single callers: table {} sites, extra guards: unit {unit}, capMany {many}, wasm {} -> {}", table.len(), plain_unit.wasm.len(), fed_unit.wasm.len());
        let (expected, _) = revcallfb_run(&revcallfb_plain(&source), "0;");
        let (actual, _) = revcallfb_run(&fed, "0;");
        assert_eq!(expected, actual);
        let many_body = fed_wat.split("\n  (func ").find(|body| body.lines().next().is_some_and(|l| l.contains("capMany"))).map(|body| body.lines().next().unwrap().to_owned());
        let _ = many_body;
        let sum_count = |wat: &str| wat.split("\n  (func ").filter(|body| body.lines().next().is_some_and(|l| l.contains("capSum")))
            .map(|body| body.matches("call $fs_local_method").count() + body.matches("call $fs_direct_target").count() + body.matches("call $fs_local_direct").count()).sum::<usize>() as isize;
        eprintln!("REVCAPS capSum (r += f(x, 1), three nominated sites) extra guards {}", sum_count(&fed_wat) - sum_count(&plain_wat));
        assert_eq!(many, 4, "priority protects the caller with more recorded sites");
        if singles == 300 { assert_eq!(unit, 256, "unit guards"); }
        }
    }

    /// Sites that can never be used (native or arrow targets) take the
    /// 1,024 slots in drain order; a later hot same-script site is not kept.
    #[test]
    fn revcallfb_table_fills_with_unusable_sites() {
        let mut missing = Vec::new();
        for (name, callee, setup) in [("native", "Math.abs", ""), ("polymorphic", "(x & 1 ? polyA : polyB)", "function polyA(x) { return x; }\nfunction polyB(x) { return x; }\n")] {
            let mut source = String::from(setup);
            for f in 0..11 {
                source.push_str(&format!("function noisy{f}(x) {{ var r = 0;"));
                for _ in 0..100 { source.push_str(&format!(" r += {callee}(x);")); }
                source.push_str(" return r; }\n");
            }
            source.push_str("function hotTarget(a, b) { return a + b; }\nfunction hot(f, x) { return f(x, 1); }\nvar t = 0;\n");
            source.push_str("for (var i = 0; i < 4; i++) {");
            for f in 0..11 { source.push_str(&format!(" t += noisy{f}(i);")); }
            source.push_str(" }\nfor (var j = 0; j < 100000; j++) t += hot(hotTarget, j);\nprint(t);\n");
            let history = TierUpHistory::default();
            revcallfb_train(&history, &source, "0;");
            let hash = crate::param_feedback::source_hash(&source);
            let table = history.script_calls(hash);
            let total = history.record_script_calls(hash, |observations| observations.len());
            let (_, plain_size) = revcallfb_run(&revcallfb_plain(&source), "0;");
            let (_, size) = revcallfb_run(&revcallfb_with_table(&source, table.clone()), "0;");
            eprintln!("REVFULL {name}: {total} retained observations, {} usable: {} | wasm {plain_size} -> {size}", table.len(), revcallfb_describe(&source, &table));
            if !table.iter().any(|site| source[site.site.0 as usize..].starts_with("function hot(")) {
                missing.push(format!("{name}: the hot monomorphic site was not recorded: {total} retained observations, {} usable", table.len()));
            }
        }
        assert!(missing.is_empty(), "{missing:?}");
    }

    /// 64 scripts and 512 KiB: what a full table costs its neighbours.
    #[test]
    fn revcallfb_history_budget_evicts_other_scripts() {
        let history = TierUpHistory::default();
        let fill = |seed: u8, sites: u32| history.record_script_calls([seed; 32], |observations| {
            for i in 0..sites { observations.insert((i * 10, i * 10 + 5, 1), Some((0, 1))); }
        });
        // One small script with a conflict the design says is remembered.
        history.record_script_calls([100; 32], |observations| {
            crate::call_feedback::script::observe(observations, (0, 9, 1), Some((20, 30)));
            crate::call_feedback::script::observe(observations, (0, 9, 1), Some((40, 50)));
            crate::call_feedback::script::observe(observations, (10, 19, 1), Some((20, 30)));
        });
        assert_eq!(history.script_calls([100; 32]).len(), 1);
        let mut kept = Vec::new();
        for seed in 1..=6u8 {
            fill(seed, 1024);
            kept.push((1..=seed).filter(|s| !history.script_calls([*s; 32]).is_empty()).count());
        }
        let small = history.script_calls([100; 32]).len();
        // The block is forgotten with the entry: the same site is admitted again.
        history.record_script_calls([100; 32], |observations| {
            crate::call_feedback::script::observe(observations, (0, 9, 1), Some((20, 30)));
        });
        let readmitted = history.script_calls([100; 32]).iter().any(|site| site.site == (0, 9, 1));
        eprintln!("REVBUDGET full scripts retained after each of six: {kept:?}; small script's usable sites after: {small}; blocked site readmitted: {readmitted}");
        assert_eq!(kept, vec![1, 2, 3, 4, 5, 6], "a full table evicts other scripts' tables well below 64 scripts");
    }

    /// The cache identity follows the table, not the code it produces.
    #[test]
    fn revcallfb_cache_key_changes_without_code_change() {
        use crate::call_feedback::script::Site;
        let source = include_str!("../../tests/js/revcallfb-kinds.js");
        let line = |needle: &str| { let start = source.find(needle).unwrap(); (start as u32, (start + source[start..].find('\n').unwrap()) as u32) };
        let c6 = line("function c6(");
        let decl = line("function decl(");
        let offset = source[c6.0 as usize..].find("f(a, 1, 2").unwrap() as u32;
        let table = vec![Site { site: (c6.0, c6.1, offset), target: decl }];
        let plain = revcallfb_plain(source);
        let fed = revcallfb_with_table(source, table);
        let plain_unit = crate::dynamic::compile_script_snapshot(&plain).unwrap();
        let fed_unit = crate::dynamic::compile_script_snapshot(&crate::dynamic::ScriptSnapshot::decode(&fed.encode().unwrap()).unwrap()).unwrap();
        let same_code = plain_unit.wasm == fed_unit.wasm;
        let same_key = plain.cache_key_material().unwrap() == fed.cache_key_material().unwrap();
        let same_bucket = plain.cache_bucket_material().unwrap() == fed.cache_bucket_material().unwrap();
        eprintln!("REVKEY same code {same_code}, same key {same_key}, same bucket {same_bucket}");
        assert!(same_code, "the six-argument site is expected to be left alone");
        assert!(same_key && same_bucket, "identical code is filed under a different cache identity");
    }

    /// Truncations and byte flips of the trailers never panic.
    #[test]
    fn revcallfb_decoder_fuzz() {
        use crate::dynamic::ScriptSnapshot;
        let source = include_str!("../../tests/js/revcallfb-kinds.js");
        let history = TierUpHistory::default();
        revcallfb_train(&history, source, "0;");
        let fed = revcallfb_plain(source).with_history(&history);
        let encoded = fed.encode().unwrap();
        let start = revcallfb_plain(source).encode().unwrap().len();
        assert_eq!(&encoded[start..start + 4], b"CFB\x01");
        let calls = fed.request.script_call_feedback.len();
        let params_at = start + 8 + calls * 20;
        eprintln!("REVFUZZ {calls} call sites, trailer {} bytes, params trailer {} bytes", encoded.len() - start, encoded.len() - params_at);
        let (mut ok, mut err, mut panics) = (0, 0, Vec::<String>::new());
        let decode = |bytes: &[u8]| -> u8 {
            match std::panic::catch_unwind(|| ScriptSnapshot::decode(bytes).map(|snapshot| {
                let table = &snapshot.request.script_call_feedback;
                assert!(table.len() <= 1024);
                snapshot.encode().unwrap().len()
            })) {
                Ok(Ok(_)) => 0,
                Ok(Err(_)) => 1,
                Err(_) => 2,
            }
        };
        macro_rules! check {
            ($label:expr, $bytes:expr) => {{
                let outcome = decode($bytes);
                match outcome { 0 => ok += 1, 1 => err += 1, _ => panics.push($label) }
                outcome
            }};
        }
        for length in start..encoded.len() { check!(format!("truncate {length}"), &encoded[..length]); }
        for at in (start..(start + 8 + 60).min(encoded.len())).chain(params_at..(params_at + 24).min(encoded.len())) {
            for value in [0u8, 1, 0x7f, 0x80, 0xff] {
                let mut bytes = encoded.clone();
                if bytes[at] == value { continue; }
                bytes[at] = value;
                check!(format!("flip {at}={value}"), &bytes);
            }
        }
        // Hand-made tables: spans past the end, zero length, unsorted, mid-character, count overflow.
        let plain = encoded[..start].to_vec();
        let end = source.len() as u32;
        let mid = source.find('é').unwrap() as u32 + 1;
        let record = |words: [u32; 5]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        for (label, records) in [
            ("past end", vec![record([0, end + 1, 0, 0, 1])]),
            ("target past end", vec![record([0, 1, 0, 0, end + 1])]),
            ("zero caller", vec![record([5, 5, 0, 0, 1])]),
            ("zero target", vec![record([0, 5, 0, 7, 7])]),
            ("offset at end", vec![record([0, 5, 5, 0, 1])]),
            ("offset overflow", vec![record([u32::MAX - 1, u32::MAX, u32::MAX, 0, 1])]),
            ("mid character", vec![record([0, mid, 0, 0, 1])]),
            ("unsorted", vec![record([10, 20, 1, 0, 1]), record([0, 5, 1, 0, 1])]),
            ("duplicate", vec![record([0, 5, 1, 0, 1]), record([0, 5, 1, 0, 2])]),
            ("empty", vec![]),
            ("whole source", vec![record([0, end, end - 1, 0, end])]),
        ] {
            let mut bytes = plain.clone();
            bytes.extend_from_slice(b"CFB\x01");
            bytes.extend_from_slice(&((records.len() * 20) as u32).to_le_bytes());
            for r in &records { bytes.extend_from_slice(r); }
            let outcome = check!(label.to_owned(), &bytes);
            eprintln!("REVFUZZ {label}: {}", ["accepted", "rejected", "PANIC"][outcome as usize]);
        }
        // 1,025 records and a huge declared length.
        let mut bytes = plain.clone();
        bytes.extend_from_slice(b"CFB\x01");
        bytes.extend_from_slice(&(1025u32 * 20).to_le_bytes());
        for i in 0..1025u32 { bytes.extend_from_slice(&record([0, 5, i % 5, 0, 1])); }
        check!("1025 records".to_owned(), &bytes);
        eprintln!("REVFUZZ ok {ok}, rejected {err}, panics {panics:?}");
        assert!(panics.is_empty());
    }

    /// Error.stack must not depend on call feedback. Fails on the branch:
    /// (A) a leaf inlined at a trained site whose result is used as a number
    /// loses its own frame when it throws; (B) a function that is a trained
    /// site's target reports its own call sites at the function's start.
    #[test]
    fn revcallfb_stack_through_feedback_sites() {
        let source = include_str!("../../tests/js/revcallfb-stack.js");
        let history = TierUpHistory::default();
        revcallfb_train(&history, source, "0;");
        let table = history.script_calls(crate::param_feedback::source_hash(source));
        eprintln!("REVSTACK table: {}", revcallfb_describe(source, &table));
        let (expected, _) = revcallfb_run(&revcallfb_plain(source), "0;");
        let (table_only, _) = revcallfb_run(&revcallfb_with_table(source, table.clone()), "0;");
        let (with_history, _) = revcallfb_run(&revcallfb_plain(source).with_history(&history), "0;");
        for (plain, fed) in expected.lines().zip(table_only.lines()) {
            if plain != fed { eprintln!("REVSTACK plain: {plain}\nREVSTACK fed:   {fed}"); }
        }
        assert_eq!(expected, with_history, "plain against trained history");
        assert_eq!(expected, table_only, "plain against the call table alone");
    }

    /// Reproduces the author's callback kernel: user instructions of one
    /// million calls through a trained site, plain against the call table.
    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "measurement; needs the PMU"]
    fn revcallfb_kernel_instructions() {
        use std::io::Read;
        use std::os::fd::FromRawFd;
        let kernels = [
            ("callback", "function kAdd(a, b) { return a + b; }\nfunction kCall(fn, x) { var result = fn(x, 1); return result; }\nvar t = 0;\nfor (var i = 0; i < (globalThis.revN || 100); i++) t += kCall(kAdd, i);\nprint(t);\n"),
            ("method", "function kAdd(a, b) { return a + b; }\nfunction kCall(obj, x) { var result = obj.run(x, 1); return result; }\nvar o = {}; o.run = kAdd;\nvar t = 0;\nfor (var i = 0; i < (globalThis.revN || 100); i++) t += kCall(o, i);\nprint(t);\n"),
            ("stored", "function kAdd(a, b) { return a + b; }\nfunction kCall(obj, x) { var fn = obj.fn; var result = fn(x, 1); return result; }\nvar o = { fn: kAdd };\nvar t = 0;\nfor (var i = 0; i < (globalThis.revN || 100); i++) t += kCall(o, i);\nprint(t);\n"),
            // Arrows: a closure passed as a callback, and one stored as a method.
            ("arrow callback", "function kMake(k) { return (a, b) => a + b + k; }\nvar kAdd = kMake(0);\nfunction kCall(fn, x) { var result = fn(x, 1); return result; }\nvar t = 0;\nfor (var i = 0; i < (globalThis.revN || 100); i++) t += kCall(kAdd, i);\nprint(t);\n"),
            ("arrow method", "var o = { run: (a, b) => a + b };\nfunction kCall(obj, x) { var result = obj.run(x, 1); return result; }\nvar t = 0;\nfor (var i = 0; i < (globalThis.revN || 100); i++) t += kCall(o, i);\nprint(t);\n"),
        ];
        let count = |snapshot: &crate::dynamic::ScriptSnapshot, n: u32| -> (u64, String, usize) {
            let options = crate::JavascriptOptions::default();
            let unit = crate::dynamic::compile_script_snapshot(snapshot).unwrap();
            let (mut fresh, _) = setup(options, 64);
            turn(&mut fresh, &format!("globalThis.revN = {n};"));
            let module = crate::units::script_module(testing::engine(), &unit.wasm, true).unwrap();
            let entry = link_script_unit(&mut fresh, &unit, &module).unwrap();
            let mut attr = [0u64; 8];
            attr[0] = 64u64 << 32;
            attr[1] = 1;
            attr[5] = (1 << 5) | (1 << 6);
            let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 8) };
            assert!(fd >= 0, "perf_event_open: {}", std::io::Error::last_os_error());
            let mut counter = unsafe { std::fs::File::from_raw_fd(fd as i32) };
            let mut read = || { let mut bytes = [0; 8]; counter.read_exact(&mut bytes).unwrap(); u64::from_ne_bytes(bytes) };
            let before = read();
            entry.call(&mut fresh, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            let after = read();
            (after - before, String::from_utf8_lossy(&fresh.data().stdout).trim().to_owned(), unit.wasm.len())
        };
        for (name, source) in kernels {
            let history = TierUpHistory::default();
            revcallfb_train(&history, source, "0;");
            let table = history.script_calls(crate::param_feedback::source_hash(source));
            let plain = revcallfb_plain(source);
            let fed = revcallfb_with_table(source, table.clone());
            let both = revcallfb_plain(source).with_history(&history);
            let per_million = |snapshot: &crate::dynamic::ScriptSnapshot| {
                let (zero, _, size) = count(snapshot, 0);
                let mut samples: Vec<u64> = (0..5).map(|_| count(snapshot, 1_000_000).0.saturating_sub(zero)).collect();
                samples.sort();
                (samples[2], size)
            };
            let (p, p_size) = per_million(&plain);
            let (f, f_size) = per_million(&fed);
            let (b, b_size) = per_million(&both);
            eprintln!("REVKERNEL {name}: {} sites; plain {p} ({p_size} B), call table {f} ({f_size} B, {:+.1}%), table and parameters {b} ({b_size} B, {:+.1}%)",
                table.len(), 100.0 * (f as f64 / p as f64 - 1.0), 100.0 * (b as f64 / p as f64 - 1.0));
        }
    }

    /// The automatic precompile slot survives changes to both feedback tables.
    #[test]
    fn revcallfb_key_follows_every_observation() {
        let source = include_str!("../../tests/js/revcallfb-kinds.js");
        let history = TierUpHistory::default();
        let hash = crate::param_feedback::source_hash(source);
        let digest = |bytes: Vec<u8>| { use sha2::{Digest, Sha256}; format!("{:x}", Sha256::digest(&bytes))[..8].to_owned() };
        let mut keys = Vec::new();
        let mut base_keys = Vec::new();
        for (load, mode) in [0u32, 0, 1, 1, 0, 2, 2].into_iter().enumerate() {
            let snapshot = revcallfb_plain(source).with_history(&history);
            let mut without = revcallfb_plain(source).with_history(&history);
            Arc::make_mut(&mut without.request).script_call_feedback.clear();
            keys.push(digest(snapshot.cache_reuse_material().unwrap()));
            base_keys.push(digest(without.cache_bucket_material().unwrap()));
            eprintln!("REVLOAD {load} (mode {mode}): key {} with {} call sites; key without the call table {}", keys[load],
                history.script_calls(hash).len(), base_keys[load]);
            revcallfb_train(&history, source, &format!("globalThis.revMode = {mode};"));
        }
        let changes = |keys: &[String]| keys.windows(2).filter(|pair| pair[0] != pair[1]).count();
        eprintln!("REVLOAD key changes over seven loads: {} with the call table, {} without", changes(&keys), changes(&base_keys));
        assert_eq!(changes(&keys), 0, "automatic precompile loses its slot");
    }

    /// Wasm bytes and compile time with a full 1,024-entry table.
    #[test]
    #[ignore = "measurement"]
    fn revcallfb_full_table_cost() {
        let mut source = String::from("function fullId(x) { return x; }\nfunction fullTarget(a, b) { return fullId(a) + b; }\n");
        for i in 0..1024 { source.push_str(&format!("function full{i}(f, x) {{ return f(x, 1); }}\n")); }
        source.push_str("var sum = 0;\n");
        for i in 0..1024 { source.push_str(&format!("sum += full{i}(fullTarget, {i});\n")); }
        source.push_str("print(sum);\n");
        let line = |needle: &str| { let start = source.find(needle).unwrap(); (start as u32, (start + source[start..].find('\n').unwrap()) as u32) };
        let target = line("function fullTarget(");
        let mut table: Vec<_> = (0..1024).map(|i| {
            let caller = line(&format!("function full{i}("));
            crate::call_feedback::script::Site { site: (caller.0, caller.1, source[caller.0 as usize..caller.1 as usize].find("f(x, 1)").unwrap() as u32), target }
        }).collect();
        table.sort_by_key(|site| site.site);
        let time = |snapshot: &crate::dynamic::ScriptSnapshot| {
            let mut best = std::time::Duration::MAX;
            let mut size = 0;
            for _ in 0..3 {
                let start = std::time::Instant::now();
                size = crate::dynamic::compile_script_snapshot(snapshot).unwrap().wasm.len();
                best = best.min(start.elapsed());
            }
            (best, size)
        };
        let plain = revcallfb_plain(&source);
        let fed = revcallfb_with_table(&source, table);
        let encoded = fed.encode().unwrap().len() - plain.encode().unwrap().len();
        let (plain_time, plain_size) = time(&plain);
        let (fed_time, fed_size) = time(&fed);
        eprintln!("REVCOST 1,024 sites: trailer {encoded} B; wasm {plain_size} -> {fed_size} B ({:+.2}%); frontend compile best of three {:.1} ms -> {:.1} ms ({:+.1}%)",
            100.0 * (fed_size as f64 / plain_size as f64 - 1.0), plain_time.as_secs_f64() * 1e3, fed_time.as_secs_f64() * 1e3,
            100.0 * (fed_time.as_secs_f64() / plain_time.as_secs_f64() - 1.0));
        let (expected, _) = revcallfb_run(&plain, "0;");
        let (actual, _) = revcallfb_run(&fed, "0;");
        assert_eq!(expected, actual);
    }

    /// A compile given one table must not leave anything behind for a
    /// compile given another table or none, in the same process.
    #[test]
    fn revcallfb_tables_do_not_leak_between_compiles() {
        let source = "function isoAdd(a, b) { return isoId(a) + b; }\nfunction isoSub(a, b) { return isoId(a) - b; }\nfunction isoId(x) { return x; }\n\
function isoCall(fn, x) { var result = fn(x, 1); return result; }\nvar t = 0;\nfor (var i = 0; i < 50; i++) t += isoCall(globalThis.isoMode ? isoSub : isoAdd, i);\nprint(t);\n";
        let hash = crate::param_feedback::source_hash(source);
        let (a, b) = (TierUpHistory::default(), TierUpHistory::default());
        revcallfb_train(&a, source, "globalThis.isoMode = 0;");
        revcallfb_train(&b, source, "globalThis.isoMode = 1;");
        let (table_a, table_b) = (a.script_calls(hash), b.script_calls(hash));
        assert!(table_a != table_b && !table_a.is_empty() && !table_b.is_empty());
        let compile = |table: Option<&crate::call_feedback::script::ScriptTable>| {
            let snapshot = table.map_or_else(|| revcallfb_plain(source), |table| revcallfb_with_table(source, table.clone()));
            crate::dynamic::compile_script_snapshot(&snapshot).unwrap().wasm
        };
        // Fed first, in a process (test binary invocation) that may not have compiled the plain form.
        let fed_a = compile(Some(&table_a));
        let plain_after = compile(None);
        let fed_b = compile(Some(&table_b));
        let plain_again = compile(None);
        let fed_a_again = compile(Some(&table_a));
        let none = TierUpHistory::default();
        let empty = crate::dynamic::compile_script_snapshot(&revcallfb_plain(source).with_history(&none)).unwrap().wasm;
        eprintln!("REVISO sizes: fed A {}, plain {}, fed B {}, plain again {}, empty history {}", fed_a.len(), plain_after.len(), fed_b.len(), plain_again.len(), empty.len());
        assert!(plain_after == plain_again && plain_after == empty, "plain compile changed");
        assert!(fed_a == fed_a_again && fed_a != fed_b && fed_a != plain_after && fed_b != plain_after);
        let guards = |wasm: &[u8]| revcallfb_guards(&wasmprinter::print_bytes(wasm).unwrap(), None);
        assert!(guards(&plain_after) < guards(&fed_a), "plain {} fed {}", guards(&plain_after), guards(&fed_a));
    }

    // ---- Second reviewer (revcallfb2) reproducers ----

    #[test]
    fn revcallfb2_slot_distinguishes_param_feedback_policy() {
        const CHILD: &str = "CALLFB_SLOT_KEY_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let snapshot = revcallfb_plain("function probe(x) { return x + 1; }");
            println!("SLOT_KEY={:x?}", snapshot.cache_reuse_material().unwrap());
            return;
        }
        let key = |setting| {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "dynamic::background::tests::revcallfb2_slot_distinguishes_param_feedback_policy", "--nocapture"])
                .env(CHILD, "1").env("OFFSCRIPT_PARAM_FEEDBACK", setting).output().unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap().lines().find(|line| line.starts_with("SLOT_KEY=")).unwrap().to_owned()
        };
        assert_ne!(key("0"), key("1"));
    }

    /// Error.stack with line and column of every frame: getters, captured
    /// stacks, numeric sites, more sites than guards, methods, misses,
    /// generators, try/finally and recursion ending in a RangeError. Trained
    /// with only the warm-up loop observed.
    #[test]
    fn revcallfb2_stack_matrix() {
        let source = include_str!("../../tests/js/revcallfb2-stack.js");
        let history = TierUpHistory::default();
        revcallfb_train(&history, source, "globalThis.revTrain = true;");
        let table = history.script_calls(crate::param_feedback::source_hash(source));
        eprintln!("REV2STACK table ({} sites): {}", table.len(), revcallfb_describe(source, &table));
        let (expected, plain_size) = revcallfb_run(&revcallfb_plain(source), "0;");
        let (table_only, table_size) = revcallfb_run(&revcallfb_with_table(source, table.clone()), "0;");
        let (with_history, history_size) = revcallfb_run(&revcallfb_plain(source).with_history(&history), "0;");
        eprintln!("REV2STACK wasm plain {plain_size}, table {table_size}, history {history_size}");
        for line in expected.lines() { eprintln!("REV2STACK plain: {line}"); }
        assert!(expected.contains("R ping RangeError depth") && table.len() >= 12, "fixture did not run or was not trained");
        let a = revcallfb_diff("table", &expected, &table_only);
        let b = revcallfb_diff("history", &expected, &with_history);
        assert_eq!((a, b), (0, 0), "Error.stack differs with call feedback");
    }

    /// A frame must appear once. Plain compiles only: no feedback anywhere.
    #[test]
    fn revcallfb2_no_duplicate_frames_without_feedback() {
        let source = include_str!("../../tests/js/revcallfb2-stack.js");
        let (output, _) = revcallfb_run(&revcallfb_plain(source), "0;");
        let mut doubled = Vec::new();
        for line in output.lines().filter(|line| !line.starts_with("R ")) {
            let frames: Vec<&str> = line.split(" < ").collect();
            for pair in frames.windows(2) {
                if pair[0].trim_start_matches(|c| c != 'a') == pair[1] && pair[1].starts_with("at ") { doubled.push(line.to_owned()); break; }
            }
        }
        for line in &doubled { eprintln!("REV2DUP {line}"); }
        assert!(doubled.is_empty(), "{} lines repeat a frame", doubled.len());
    }

    /// Two Stores of one origin drain the same script. What the table keeps
    /// for one site must not depend on how the drains interleave.
    #[test]
    fn revcallfb2_capture_conflict_depends_on_interleaving() {
        use crate::call_feedback::script::Capture;
        let hash = [7u8; 32];
        let site = (0u32, 9u32, 1u32);
        let usable = |history: &TierUpHistory| history.script_calls(hash).iter().any(|entry| entry.site == site);
        // Sequential: the Store that saw a same-script target drains first,
        // then the Store that saw a native (unusable) target at the site.
        let sequential = TierUpHistory::default();
        let mut b = Capture::new(sequential.tracked_script_calls(hash));
        b.observe(site, Some((20, 30)));
        sequential.merge_script_calls(hash, b.finish());
        let mut a = Capture::new(sequential.tracked_script_calls(hash));
        a.observe(site, None);
        sequential.merge_script_calls(hash, a.finish());
        // Overlapping: the second Store borrowed the tracked sites before the
        // first one merged (the capture runs outside the lock).
        let overlapping = TierUpHistory::default();
        let mut a = Capture::new(overlapping.tracked_script_calls(hash));
        let mut b = Capture::new(overlapping.tracked_script_calls(hash));
        b.observe(site, Some((20, 30)));
        overlapping.merge_script_calls(hash, b.finish());
        a.observe(site, None);
        overlapping.merge_script_calls(hash, a.finish());
        // Reversed sequential order: the unusable observation comes first.
        let reversed = TierUpHistory::default();
        let mut a = Capture::new(reversed.tracked_script_calls(hash));
        a.observe(site, None);
        reversed.merge_script_calls(hash, a.finish());
        let mut b = Capture::new(reversed.tracked_script_calls(hash));
        b.observe(site, Some((20, 30)));
        reversed.merge_script_calls(hash, b.finish());
        eprintln!("REV2CAPTURE site nominated: sequential {}, overlapping {}, unusable first {}",
            usable(&sequential), usable(&overlapping), usable(&reversed));
        // The bound: two overlapping captures of 1,024 new sites each.
        let bound = TierUpHistory::default();
        let mut x = Capture::new(bound.tracked_script_calls([8; 32]));
        let mut y = Capture::new(bound.tracked_script_calls([8; 32]));
        for i in 0..1100u32 { x.observe((i * 10, i * 10 + 5, 1), Some((0, 1))); y.observe((100_000 + i * 10, 100_005 + i * 10, 1), Some((0, 1))); }
        bound.merge_script_calls([8; 32], x.finish());
        bound.merge_script_calls([8; 32], y.finish());
        let retained = bound.record_script_calls([8; 32], |observations| observations.len());
        eprintln!("REV2CAPTURE retained after two overlapping 1,100-site captures: {retained}");
        assert_eq!(retained, 1024);
        assert!(!usable(&sequential), "a conflict seen after the site was tracked must block it");
        assert_eq!(usable(&overlapping), usable(&sequential), "an overlapping drain lost the conflict");
    }

    /// What the indexed scalar entry costs: a target that may throw (it reads
    /// a property) against one that cannot, plain against the call table.
    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "measurement; needs the PMU"]
    fn revcallfb2_indexed_entry_cost() {
        use std::io::Read;
        use std::os::fd::FromRawFd;
        let kernels = [
            ("cannot throw, value", "function kAdd(a, b) { return a + b; }\nfunction kCall(fn, x) { var result = fn(x, 1); return result; }\nvar t = 0;\nfor (var i = 0; i < (globalThis.revN || 100); i++) t += kCall(kAdd, i);\nprint(t);\n"),
            ("may throw, value", "function kGet(o, b) { return o.x + b; }\nfunction kCall(fn, o, x) { var result = fn(o, x); return result; }\nvar o = { x: 1 };\nvar t = 0;\nfor (var i = 0; i < (globalThis.revN || 100); i++) t += kCall(kGet, o, i);\nprint(t);\n"),
            ("may throw, number site", "function kGet(o, b) { return o.x + b; }\nfunction kCall(fn, o, x) { return fn(o, x) * 2; }\nvar o = { x: 1 };\nvar t = 0;\nfor (var i = 0; i < (globalThis.revN || 100); i++) t += kCall(kGet, o, i);\nprint(t);\n"),
            ("may throw, loop in caller", "function kGet(o, b) { return o.x + b; }\nfunction kCall(fn, o, n) { var s = 0; for (var i = 0; i < n; i++) s += fn(o, i); return s; }\nvar o = { x: 1 };\nvar t = 0;\nfor (var i = 0; i < 40; i++) t += kCall(kGet, o, 3);\nt += kCall(kGet, o, globalThis.revN || 100);\nprint(t);\n"),
            ("static call, may throw", "function kGet(o, b) { return o.x + b; }\nfunction kCall(o, n) { var s = 0; for (var i = 0; i < n; i++) s += kGet(o, i); return s; }\nvar o = { x: 1 };\nvar t = 0;\nfor (var i = 0; i < 40; i++) t += kCall(o, 3);\nt += kCall(o, globalThis.revN || 100);\nprint(t);\n"),
        ];
        let count = |snapshot: &crate::dynamic::ScriptSnapshot, n: u32| -> (u64, usize) {
            let options = crate::JavascriptOptions::default();
            let unit = crate::dynamic::compile_script_snapshot(snapshot).unwrap();
            let (mut fresh, _) = setup(options, 64);
            turn(&mut fresh, &format!("globalThis.revN = {n};"));
            let module = crate::units::script_module(testing::engine(), &unit.wasm, true).unwrap();
            let entry = link_script_unit(&mut fresh, &unit, &module).unwrap();
            let mut attr = [0u64; 8];
            attr[0] = 64u64 << 32;
            attr[1] = 1;
            attr[5] = (1 << 5) | (1 << 6);
            let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 8) };
            assert!(fd >= 0, "perf_event_open: {}", std::io::Error::last_os_error());
            let mut counter = unsafe { std::fs::File::from_raw_fd(fd as i32) };
            let mut read = || { let mut bytes = [0; 8]; counter.read_exact(&mut bytes).unwrap(); u64::from_ne_bytes(bytes) };
            let before = read();
            entry.call(&mut fresh, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
            let after = read();
            (after - before, unit.wasm.len())
        };
        for (name, source) in kernels {
            let history = TierUpHistory::default();
            revcallfb_train(&history, source, "0;");
            let table = history.script_calls(crate::param_feedback::source_hash(source));
            let per_million = |snapshot: &crate::dynamic::ScriptSnapshot| {
                let (zero, size) = count(snapshot, 0);
                let mut samples: Vec<u64> = (0..5).map(|_| count(snapshot, 1_000_000).0.saturating_sub(zero)).collect();
                samples.sort();
                (samples[2], size)
            };
            let (p, p_size) = per_million(&revcallfb_plain(source));
            let (f, f_size) = per_million(&revcallfb_with_table(source, table.clone()));
            let fed_wat = wasmprinter::print_bytes(&crate::dynamic::compile_script_snapshot(&revcallfb_with_table(source, table.clone())).unwrap().wasm).unwrap();
            let indirect = fed_wat.split("\n  (func ").filter(|body| body.lines().next().is_some_and(|l| l.contains("kCall"))).map(|body| body.matches("call_indirect").count()).sum::<usize>();
            eprintln!("REV2KERNEL {name}: {} sites; plain {p} ({p_size} B), call table {f} ({f_size} B, {:+.1}%, {:+} per call), call_indirect in kCall {indirect}",
                table.len(), 100.0 * (f as f64 / p as f64 - 1.0), (f as i64 - p as i64) / 1_000_000);
        }
    }

    #[test]
    fn promoted_unit_localizes_uncaptured_block_lexicals_and_relocates_tdz() {
        let options = crate::JavascriptOptions::default();
        let (mut store, _) = setup(options, 64);
        let history = TierUpHistory::default();
        enable_tier_up_checkpoints(&mut store, history, |_| Ok(())).unwrap();
        let source = r#"
            function promotedNormalize(tag, input) {
                const isHtmlTag = tag.tag === "meta" || tag.tag === "script";
                for (const prop in input) {
                    const isData = prop.startsWith("data-");
                    const isConfig = prop === "key";
                    let key = prop;
                    if (isHtmlTag && !isConfig && !isData) {
                        key = prop.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
                    }
                    const value = input[prop];
                    if (value !== void 0) {
                        const str = String(value);
                        const preserveString = isData || (tag.tag === "meta" && key === "content");
                        tag.props[key] = str === "" ? (preserveString ? str : true) : value;
                    }
                }
                return tag;
            }
            function promotedTdz(trigger) {
                if (trigger) {
                    const early = uninitializedUnitBindingName;
                    const uninitializedUnitBindingName = 1;
                    return early;
                }
                return 1;
            }
            globalThis.runPromoted = function (trigger) {
                const t = promotedNormalize({ tag: "meta", props: {} }, { fetchPriority: "high", "data-x": "", content: "" });
                let err = "ok";
                if (trigger) {
                    try { promotedTdz(true); } catch (e) { err = e.name + ":" + e.message; }
                } else {
                    promotedTdz(false);
                }
                return t.props.fetchpriority + "|" + t.props["data-x"] + "|" + t.props.content + "|" + err;
            };
        "#;
        let policy = crate::lazy::LazyOptions {
            tier_threshold: Some(2),
            batch_bytes: 1,
            ..Default::default()
        };
        let unit = crate::embedding::compile_lazy_script_unit(&mut store, source, 1, &policy).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
        let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        turn(&mut store, "runPromoted(false); runPromoted(false); runPromoted(false);");
        let requests = take_tier_up_requests(&mut store).unwrap();
        assert!(!requests.is_empty(), "expected tier-up requests");
        let mut saw_normalize = false;
        let mut saw_tdz = false;
        for request in requests {
            let mut wasm = Vec::new();
            let compiled = request
                .compile(testing::engine(), |engine, bytes, full| {
                    wasm = bytes.to_vec();
                    crate::units::script_module(engine, bytes, full)
                })
                .unwrap();
            let wat = wasmprinter::print_bytes(&wasm).unwrap();
            for body in wat.split("\n  (func ") {
                let header = body.lines().next().unwrap_or("");
                if header.contains("promotedNormalize") {
                    saw_normalize = true;
                    assert!(
                        !body.contains("struct.new $Scope")
                            && !body.contains("array.new_fixed $EntriesArray")
                            && !body.contains("call $new_scope"),
                        "promotedNormalize still allocates heap Scope in promoted unit:\n{body}"
                    );
                }
                if header.contains("promotedTdz") {
                    saw_tdz = true;
                    assert!(
                        !body.contains("struct.new $Scope")
                            && !body.contains("array.new_fixed $EntriesArray")
                            && !body.contains("call $new_scope"),
                        "promotedTdz still allocates heap Scope in promoted unit:\n{body}"
                    );
                }
            }
            assert!(install_tier_up(&mut store, compiled).unwrap());
        }
        assert!(saw_normalize && saw_tdz, "expected both functions promoted: norm={saw_normalize} tdz={saw_tdz}");
        store.data_mut().stdout.clear();
        turn(&mut store, "print(runPromoted(true));");
        let output = std::str::from_utf8(&store.data().stdout).unwrap().to_owned();
        assert!(
            output.starts_with("high|||ReferenceError:") && output.contains("uninitializedUnitBindingName"),
            "unexpected promoted output: {output:?}"
        );
    }

    #[test]
    fn adaptive_window_scales_for_large_modules_and_consolidation_chunks_balance() {
        let small = Window {
            crossings: 16,
            idle_crossings: 2,
            functions: 32,
            bytes: 32 << 10,
            functions_override: false,
            bytes_override: false,
        };
        let make_program = |n: usize| {
            let source: String = (0..n).map(|i| format!("function f{i}(x) {{ return x + {i}; }}\n")).collect();
            let snapshot = crate::dynamic::LazyScriptSnapshot::independent(
                Variant::Script,
                Default::default(),
                source,
                0,
                crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() },
            );
            crate::dynamic::compile_lazy_script_snapshot(&snapshot).unwrap().program.clone()
        };
        let p30 = make_program(30);
        let p80 = make_program(80);
        let p300 = make_program(300);
        assert_eq!((small.effective_functions(&p30), small.effective_bytes(&p30)), (32, 32 << 10));
        assert_eq!((small.effective_functions(&p80), small.effective_bytes(&p80)), (96, 128 << 10));
        assert_eq!((small.effective_functions(&p300), small.effective_bytes(&p300)), (160, 192 << 10));
        // Explicit overrides take precedence over adaptive scaling.
        let overridden = Window { functions_override: true, bytes_override: true, ..small };
        assert_eq!((overridden.effective_functions(&p300), overridden.effective_bytes(&p300)), (32, 32 << 10));
        // 300 single-function batches split into 2 balanced super-units of ~150 each.
        let batches: Vec<u32> = (0..p300.batches() as u32).collect();
        let chunks = plan_consolidation_chunks(&p300, &batches);
        assert_eq!(chunks.len(), 2, "300 functions should consolidate into 2 super-units: {:?}", chunks.iter().map(Vec::len).collect::<Vec<_>>());
        assert_eq!(chunks[0].len() + chunks[1].len(), batches.len());
        assert!(chunks.iter().all(|c| c.len() <= CONSOLIDATE_CHUNK_FUNCTIONS && c.len() >= 100));
    }

    #[test]
    fn superseded_code_goes_to_the_last_unit_and_retired_units_wait_for_collections() {
        let mut waiting = CodeRemap::new();
        supersede(&mut waiting, [(1, (10, 0, 5)), (2, (11, 1, 6))].into());
        supersede(&mut waiting, [(10, (20, 5, 7)), (3, (21, 2, 8))].into());
        assert_eq!(waiting, [(1, (20, 0, 7)), (2, (11, 1, 6)), (3, (21, 2, 8)), (10, (20, 5, 7))].into());

        assert!(recheck_retired(None, (4, 1)));
        assert!(!recheck_retired(Some((4, 1)), (4, 1)));
        assert!(!recheck_retired(Some((4, 1)), (3 + RETIRED_RECHECK_MINORS, 1)));
        assert!(recheck_retired(Some((4, 1)), (4 + RETIRED_RECHECK_MINORS, 1)));
        assert!(recheck_retired(Some((4, 1)), (4, 2)));
        assert!(recheck_retired(Some((0, 0)), (0, 0)), "collections are not counted");
    }

    #[cfg(feature = "http")]
    #[test]
    fn post_warmup_tier2_consolidation_merges_fragments_remaps_closures_and_retires_old_units() {
        use crate::embedding::{self, ModuleAnswer, ModuleEntry};
        if !crate::dynamic::tiered_modules() || !consolidate_enabled() {
            return;
        }
        let (mut store, runtime) = setup_base(Default::default());
        let host = store.data_mut();
        host.module_cache = Some(false);
        host.module_lazy = Some(Arc::new(crate::lazy::LazyOptions {
            tier_threshold: Some(2),
            batch_bytes: 1,
            ..Default::default()
        }));
        let source = r#"
            let bias = 5;
            export function leaf(o) { return o.x * 2 + bias; }
            export function mid(o) { return leaf(o) + 3; }
            export function top(o) { return mid(o) + leaf(o); }
            export function makeCounter(start) {
                let n = start;
                return function next(step) { n += step; return n; };
            }
            export function* makeGen(base) {
                yield base + 1;
                yield base + 2;
                return base + 3;
            }
            export function boom(flag) {
                if (flag) throw new Error('consolidate-boom');
                return 9;
            }
            export function setBias(v) { bias = v; }
            Object.assign(globalThis, { leaf, mid, top, makeCounter, makeGen, boom, setBias });
        "#;
        host.module_loader = Some(Box::new(move |_, _, key, _| ModuleAnswer::Ready {
            key: key.into(),
            url: key.into(),
            source: source.to_owned(),
        }));
        let merged_super_units = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let flag = merged_super_units.clone();
        enable_background_tier_up_workers(&mut store, 64, 1, false, move |engine, wasm, full| {
            let wat = wasmprinter::print_bytes(wasm)?;
            // Once consolidated, `top`, `mid`, `leaf`, and `boom` are all published
            // in the same super-unit (`fs_lazy_install_code` count >= 4; clones are never installed).
            if wat.contains("fs_scalar_body_top")
                && wat.contains("fs_scalar_body_mid")
                && wat.contains("fs_scalar_body_leaf")
                && wat.contains("fs_scalar_body_boom")
                && wat.matches("call $fs_lazy_install_code").count() >= 4
            {
                flag.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            crate::units::script_module(engine, wasm, full)
        }).unwrap();
        crate::dynamic::configure_node_tiering(&mut store);
        assert_eq!(embedding::import_module(&mut store, runtime, "frag.mjs").unwrap(), ModuleEntry::Evaluated);

        // Create live closures and a suspended generator before promotion.
        turn(&mut store, "
            globalThis.c = makeCounter(10);
            globalThis.g = makeGen(100);
            print(c(1), g.next().value);
        ");
        // Fragment 1: promote `leaf` alone.
        turn(&mut store, "leaf({x: 1}); leaf({x: 2});");
        assert!(finish_tier_up(&mut store).unwrap() >= 1);
        // Fragment 2: promote `mid` alone.
        turn(&mut store, "mid({x: 1}); mid({x: 2});");
        assert!(finish_tier_up(&mut store).unwrap() >= 1);
        // Fragment 3: promote `top` and `boom` together.
        turn(&mut store, "top({x: 1}); top({x: 2}); boom(false); boom(false);");
        assert!(finish_tier_up(&mut store).unwrap() >= 1);

        let before_instances = store.data().offscript().dynamic.as_ref().unwrap().script_instances.len();
        assert!(before_instances >= 3, "expected >= 3 fragmented units before consolidation, got {before_instances}");
        assert_eq!(merged_super_units.load(std::sync::atomic::Ordering::Relaxed), 0);

        // Let the module go quiet across idle Node turns so consolidation fires.
        for _ in 0..CONSOLIDATE_IDLE_TURNS + 2 {
            poll_node_tier_up(&mut store).unwrap();
        }
        let consolidated = finish_tier_up(&mut store).unwrap();
        assert!(consolidated >= 1, "expected post-warmup consolidation to install");
        assert_eq!(merged_super_units.load(std::sync::atomic::Ordering::Relaxed), 1,
            "consolidated super-unit must merge top, mid, leaf, and boom into one Wasm module");

        let after_instances = store.data().offscript().dynamic.as_ref().unwrap().script_instances.len();
        assert!(after_instances < before_instances,
            "superseded fragmented instances should retire (before={before_instances}, after={after_instances})");

        // Verify live closures, suspended generator, live module bindings, and Error.stack!
        store.data_mut().stdout.clear();
        turn(&mut store, "
            print(top({x: 3}));
            setBias(20);
            print(top({x: 3}));
            print(c(4) + ' ' + g.next().value + ' ' + g.next().value);
            try { boom(true); } catch (e) { print(e.message + ' ' + e.stack.includes('boom')); }
        ");
        assert_eq!(
            String::from_utf8_lossy(&store.data().stdout),
            "25\n55\n15 102 103\nconsolidate-boom true\n"
        );
        super::super::assert_script_retirement_invariants(&mut store).unwrap();

        // The newly heated closure (`c`) is one late fragment, which stays as
        // it is. With a second one, a quiet window combines those two, and the
        // super-unit is not compiled again.
        assert!(finish_tier_up(&mut store).unwrap() >= 1);
        let quiet = |store: &mut wasmtime::Store<crate::host::Host>| {
            for _ in 0..CONSOLIDATE_IDLE_TURNS + 4 {
                poll_node_tier_up(store).unwrap();
            }
            finish_tier_up(store).unwrap()
        };
        assert_eq!(quiet(&mut store), 0);
        turn(&mut store, "setBias(20); setBias(20);");
        assert!(finish_tier_up(&mut store).unwrap() >= 1);
        assert_eq!(quiet(&mut store), 1);
        assert_eq!(merged_super_units.load(std::sync::atomic::Ordering::Relaxed), 1);
        // Once all promoted fragments are consolidated, further idle turns do not re-consolidate.
        assert_eq!(quiet(&mut store), 0);
        turn(&mut store, "print(c(1) + ' ' + top({x: 3}));");
        assert!(store.data().stdout.ends_with(b"16 55\n"));
    }

    #[cfg(feature = "http")]
    #[test]
    fn wave8b_cross_module_inline_live_ic_consolidation_and_waiting_promotion() {
        use crate::embedding::{self, ModuleAnswer, ModuleEntry};
        if !crate::dynamic::tiered_modules()
            || !consolidate_enabled()
            || !crate::spec_inline::xm_inline_enabled()
            || !crate::lookups::compact_ic::enabled()
        {
            return;
        }
        let (mut store, runtime) = setup_base(Default::default());
        let host = store.data_mut();
        host.module_cache = Some(false);
        // Use the realistic 1,000-call server threshold so `routeTarget` (called 1x/turn)
        // would never promote in 40 turns without `node_demand` waiting-target clamping!
        host.module_lazy = Some(Arc::new(crate::lazy::LazyOptions {
            tier_threshold: Some(1000),
            batch_bytes: 1,
            ..Default::default()
        }));
        let helpers_src = r#"
            const ROUTE_SALT = 100;
            export function isRef(r) { return !!(r && r.__v_isRef === true); }
            export const isObject = (val) => val !== null && typeof val === 'object';
            export function clampScore(x, lo, hi) { return x < lo ? lo : x > hi ? hi : x; }
            export function routeTarget(req) { return req.base + req.bonus + ROUTE_SALT; }
        "#;
        let app_src = r#"
            import { isRef, isObject, clampScore, routeTarget } from './helpers.mjs';
            export function renderBatch(items, req) {
                let acc = 0;
                for (let round = 0; round < 4; round++) {
                    for (let i = 0; i < items.length; i++) {
                        const it = items[i];
                        if (isObject(it)) {
                            const raw = isRef(it) ? it.value : it.v;
                            acc += clampScore(raw, 0, 50);
                        }
                    }
                }
                return acc + routeTarget(req);
            }
            export function inspectBimodal(nodes) {
                let total = 0;
                for (let i = 0; i < nodes.length; i++) {
                    const n = nodes[i];
                    if (n.kind >= 15) {
                        total += n.weight + 2;
                    } else {
                        total += n.weight;
                    }
                }
                return total;
            }
            Object.assign(globalThis, { renderBatch, inspectBimodal });
        "#;
        host.module_loader = Some(Box::new(move |_, _, key, _| {
            let src = if key.contains("helpers.mjs") { helpers_src } else { app_src };
            ModuleAnswer::Ready {
                key: key.into(),
                url: key.into(),
                source: src.to_owned(),
            }
        }));
        let saw_xm_inline = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let saw_const_ic = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let xm_flag = saw_xm_inline.clone();
        let ic_flag = saw_const_ic.clone();
        enable_background_tier_up_workers(&mut store, 64, 1, false, move |engine, wasm, full| {
            let wat = wasmprinter::print_bytes(wasm)?;
            if wat.contains("fs_scalar_body_renderBatch")
                && wat.contains("fs_unit_xm_read_miss")
                && wat.contains("f64.lt")
                && wat.contains("f64.gt")
            {
                xm_flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            // In the consolidated super-unit, `inspectBimodal` is compiled alongside
            // `renderBatch` with harvested 2-shape constant-shape ICs preceding the
            // adaptive `offset=24`/`offset=28` multi-route fallback on `n.kind` and
            // `n.weight` (eliminating Tier-1's dynamic `offset=4`/`offset=8` 2nd-shape
            // linear-memory loads while keeping zero memory loads on both primary hits).
            if wat.contains("fs_scalar_body_renderBatch") && wat.contains("fs_scalar_body_inspectBimodal") {
                for body in wat.split("\n  (func ") {
                    let header = body.lines().next().unwrap_or("");
                    if header.contains("fs_scalar_body_inspectBimodal")
                        && !body.contains("offset=4")
                        && !body.contains("offset=8")
                    {
                        let adaptive_pos = body.find("offset=24").unwrap_or(usize::MAX);
                        if body[..adaptive_pos].matches("i32.eq").count() >= 2 {
                            ic_flag.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                }
            }
            crate::units::script_module(engine, wasm, full)
        })
        .unwrap();
        crate::dynamic::configure_node_tiering(&mut store);
        assert_eq!(
            embedding::import_module(&mut store, runtime, "app.mjs").unwrap(),
            ModuleEntry::Evaluated
        );

        turn(
            &mut store,
            "
            const nullObj = Object.create(null);
            nullObj.v = 6;
            globalThis.items = [
                { __v_isRef: true, value: 12 },
                { kind: 1, v: 8 },
                { tag: 'p', v: 60 },
                nullObj,
                null,
                42
            ];
            globalThis.bimodal = [
                { kind: 10, weight: 5 },
                { extra: 99, kind: 20, weight: 7 }
            ];
        ",
        );

        // 45 turns heat `renderBatch` (~29 ticks/turn -> crosses 1,000 around turn 35
        // with the 64-event feedback window spanning turns 33..35 so `routeTarget` is
        // recorded too), while `routeTarget` itself has only been called 45 times (far below 1,000).
        for _ in 0..45 {
            turn(&mut store, "if (renderBatch(items, { base: 3, bonus: 4 }) !== 411) throw new Error('bad batch');");
            poll_node_tier_up(&mut store).unwrap();
        }
        let _ = finish_tier_up(&mut store).unwrap();
        assert!(
            saw_xm_inline.load(std::sync::atomic::Ordering::Relaxed),
            "renderBatch must inline cross-module helpers (isRef, isObject, clampScore)"
        );

        // Because `node_demand` clamped `routeTarget`'s remaining countdown to 24,
        // 40 more 1x/request turns promote and bind `routeTarget` (85 total calls << 1,000)!
        for _ in 0..40 {
            turn(&mut store, "if (renderBatch(items, { base: 3, bonus: 4 }) !== 411) throw new Error('bad batch2');");
            poll_node_tier_up(&mut store).unwrap();
        }
        let _ = finish_tier_up(&mut store).unwrap();
        let (accelerated, xm_late_bound, waiting_targets) = {
            let late = &store.data().offscript().dynamic.as_ref().unwrap().background.as_ref().unwrap().late;
            late.wave8_stats()
        };
        assert!(accelerated >= 1, "expected waiting target acceleration in node_demand mode");
        assert!(xm_late_bound >= 1, "expected accelerated cross-module routeTarget to bind");
        assert_eq!(waiting_targets, 0, "all active waiting targets should now be bound");

        // Promote `inspectBimodal` as a second fragment on `app.mjs`, populate its
        // bimodal 2-shape 32-byte IC cells in linear memory, then let consolidation fire!
        turn(
            &mut store,
            "for (let r = 0; r < 600; r++) { if (inspectBimodal(bimodal) !== 14) throw new Error('bad bi'); }",
        );
        assert!(finish_tier_up(&mut store).unwrap() >= 1);
        turn(
            &mut store,
            "for (let r = 0; r < 20; r++) { if (inspectBimodal(bimodal) !== 14) throw new Error('bad warm bi'); }",
        );
        for _ in 0..CONSOLIDATE_IDLE_TURNS + 4 {
            poll_node_tier_up(&mut store).unwrap();
        }
        let _ = finish_tier_up(&mut store).unwrap();
        assert!(
            saw_const_ic.load(std::sync::atomic::Ordering::Relaxed),
            "consolidated Tier-2 super-unit must bake harvested 2-shape constant ICs without linear-memory loads"
        );

        // Semantic soundness checks after Tier-2 consolidation & cross-module inlining:
        // 1. 3rd shape on `inspectBimodal` falls back cleanly to live IC.
        // 2. Getter & Proxy on `isRef` bail out cleanly via `$fs_inl_bail`.
        // 3. `Object.prototype.__v_isRef = true` bumps `$fs_watch_epoch` and invalidates
        //    `$fs_unit_xm_read_miss` negative-absence caching immediately!
        store.data_mut().stdout.clear();
        turn(
            &mut store,
            "
            const tri = [...bimodal, { a: 1, b: 2, kind: 30, weight: 8 }];
            print('tri: ' + inspectBimodal(tri));
            let getterHits = 0;
            const withGetter = [{ get __v_isRef() { getterHits++; return true; }, value: 15 }];
            print('getter: ' + renderBatch(withGetter, { base: 1, bonus: 2 }) + ' ' + getterHits);
            const proxied = [new Proxy({ __v_isRef: true, value: 10 }, {
                get(t, k, r) { return k === 'value' ? 25 : Reflect.get(t, k, r); }
            })];
            print('proxy: ' + renderBatch(proxied, { base: 1, bonus: 2 }));
            Object.prototype.__v_isRef = true;
            Object.prototype.value = 11;
            const plainInheriting = [{ kind: 1, v: 99 }];
            print('proto-mut: ' + renderBatch(plainInheriting, { base: 0, bonus: 5 }));
            delete Object.prototype.__v_isRef;
            delete Object.prototype.value;
        ",
        );
        assert_eq!(
            String::from_utf8_lossy(&store.data().stdout),
            "tri: 24\ngetter: 163 4\nproxy: 203\nproto-mut: 149\n"
        );
    }

    #[test]
    fn a_store_fills_only_the_shapes_it_has_seen_itself() {
        use crate::lookups::compact_ic::{FunctionIcLayout, HarvestedKind, HarvestedOwn, IcSiteKind, NO_SHAPE, RecordedIcSite};
        let own = |kind, shape1, slot1, shape2| HarvestedOwn { kind, shape1, slot1, shape2, key_offset: 4 };
        let data = own(HarvestedKind::OwnData, 40, 3, Some((41, 2)));
        let proto = own(HarvestedKind::ProtoData, 1, 5, Some((60, 5)));
        let site = |name: &[u8], at: u32, seen: Option<HarvestedOwn>| RecordedIcSite {
            rel_offset: 32 * at, kind: IcSiteKind::Read, name_bytes: name.to_vec(),
            constant: seen.map(|own| (64 + 8 * at, own.form())),
        };
        let layout = vec![FunctionIcLayout { local_id: 7, sites: vec![
            site(b"a\0", 0, Some(data)), site(b"a\0", 1, None), site(b"a\0", 2, Some(data)),
            site(b"b\0", 3, Some(proto)), site(b"c\0", 4, Some(data)),
        ] }];
        let mut dependencies = Vec::new();
        append_ic_layout_dependency(&layout, &mut dependencies);
        assert_eq!(decode_ic_layout_dependencies(&dependencies), layout);

        // Another worker's shapes: the first `a` in the same places, the third
        // in another one, `b` alike, and `c` not at all.
        let key = |name: &[u8], occurrence| (IcSiteKind::Read, name.to_vec(), occurrence);
        let shapes = [(7, [
            (key(b"a\0", 0), own(HarvestedKind::OwnData, 90, 3, Some((91, 2)))),
            (key(b"a\0", 1), own(HarvestedKind::OwnData, 92, 3, None)),
            (key(b"a\0", 2), own(HarvestedKind::OwnData, 93, 4, Some((94, 2)))),
            (key(b"b\0", 0), own(HarvestedKind::ProtoData, 1, 5, Some((95, 5)))),
        ].into())].into();
        let start = 16;
        let mut memory = vec![0; start + 64 + 5 * 8];
        for word in memory[start + 64..].chunks_exact_mut(4) { word.copy_from_slice(&NO_SHAPE.to_le_bytes()); }
        assert_eq!(fill_shape_words(&mut memory, start as u32, &layout, &shapes), 2);
        let words: Vec<i32> = memory[start + 64..].chunks_exact(4).map(|w| i32::from_le_bytes(w.try_into().unwrap())).collect();
        assert_eq!(words, [90, 91, NO_SHAPE, NO_SHAPE, NO_SHAPE, NO_SHAPE, 1, 95, NO_SHAPE, NO_SHAPE]);
        assert!(memory[..start + 64].iter().all(|&byte| byte == 0));
    }

    #[cfg(feature = "http")]
    #[test]
    fn workers_with_other_shapes_share_consolidated_units() {
        use crate::units::tier_up_cache::TEST_STORE;
        if !crate::dynamic::tiered_modules()
            || !consolidate_enabled()
            || !crate::lookups::compact_ic::enabled()
            || !crate::units::module_cache::enabled()
            || !crate::units::tier_up_cache::enabled()
        {
            return;
        }
        let directory = cache_directory("wave9b-consolidated-harvested-ic");
        let _ = std::fs::remove_dir_all(&directory);
        const SOURCES: &[(&str, &str)] = &[(
            "wave9b_app.mjs",
            r#"
            export function fragAccumulate(nodes, sink) {
                let total = 0;
                for (let i = 0; i < nodes.length; i++) {
                    const n = nodes[i];
                    if (n.kind >= 15) {
                        total += n.weight + 2;
                    } else {
                        total += n.weight;
                    }
                }
                sink.total = total;
                sink.count = sink.count + 1;
                return total;
            }
            export function fragBonus(sink, factor) {
                let v = sink.total * factor + sink.count;
                sink.last = v;
                return v;
            }
            Object.assign(globalThis, { fragAccumulate, fragBonus });
            "#,
        )];
        let compile_on_cache = |store: &mut wasmtime::Store<crate::host::Host>,
                                request: &mut TierUpRequest|
         -> (Option<String>, CompiledTierUp) {
            let engine = store.engine().clone();
            crate::units::on_compiler_thread(|| {
                TEST_STORE.with(|slot| *slot.borrow_mut() = Some((directory.clone(), "esm".into())));
                let key = request.prepare_worker_cache(&engine);
                let result = request.compile_on_worker(&engine, None, crate::units::script_module).unwrap();
                TEST_STORE.with(|slot| *slot.borrow_mut() = None);
                Ok((key, result))
            })
            .unwrap()
        };

        let launch_worker = |diverge_shapes: bool| -> wasmtime::Store<crate::host::Host> {
            let mut store = super::http::tests::modules_with_threshold(64, SOURCES, true, 20);
            crate::dynamic::configure_node_tiering(&mut store);
            store
                .data_mut()
                .embedded
                .dynamic
                .as_mut()
                .unwrap()
                .background
                .as_mut()
                .unwrap()
                .http_promotions = None;
            if diverge_shapes {
                turn(
                    &mut store,
                    "globalThis.__diverge = [{ d0: 1, d1: 2 }, { d2: 3, d3: 4 }, { d4: 5, d5: 6 }, { d6: 7, d7: 8 }];",
                );
            }
            turn(
                &mut store,
                "
                globalThis.bimodal = [
                    { kind: 10, weight: 5 },
                    { extra: 99, kind: 20, weight: 7 }
                ];
                globalThis.sink = { total: 0, count: 0, last: 0 };
                ",
            );
            store
        };

        // Worker 1: cold `.tier` cache. Promotes 2 fragments separately, warms Read + Store ICs,
        // and compiles consolidated Tier-2 super-unit with `worker_cache = true`, `link_runtime`,
        // and constant Read + Store paths.
        let mut store1 = launch_worker(false);
        turn(
            &mut store1,
            "for (let r = 0; r < 40; r++) { if (fragAccumulate(bimodal, sink) !== 14) throw new Error('w1 f1'); }",
        );
        let mut reqs1 = take_tier_up_requests(&mut store1).unwrap();
        assert_eq!(reqs1.len(), 1);
        let (_, frag1_w1) = compile_on_cache(&mut store1, &mut reqs1[0]);
        assert!(!frag1_w1.cached);
        assert!(install_tier_up(&mut store1, frag1_w1).unwrap());

        turn(
            &mut store1,
            "for (let r = 0; r < 40; r++) { fragAccumulate(bimodal, sink); if (fragBonus(sink, 3) !== 42 + sink.count) throw new Error('w1 f2'); }",
        );
        let mut reqs1b = take_tier_up_requests(&mut store1).unwrap();
        assert_eq!(reqs1b.len(), 1);
        let (_, frag2_w1) = compile_on_cache(&mut store1, &mut reqs1b[0]);
        assert!(!frag2_w1.cached);
        assert!(install_tier_up(&mut store1, frag2_w1).unwrap());

        let trigger_consolidate = |store: &mut wasmtime::Store<crate::host::Host>| {
            let state = store.data_mut().embedded.dynamic.as_mut().unwrap();
            let store_id = state.id;
            let queue = state.background.as_mut().unwrap();
            queue.crossings = queue.crossings.saturating_add(CONSOLIDATE_CROSSINGS * 2);
            queue.enqueue_quiet_crossing_consolidations(store_id);
            queue.node_idle_turns = CONSOLIDATE_IDLE_TURNS;
        };

        // Warm both Tier-1 fragments so their live 32-byte Read & Store IC cells are populated.
        turn(
            &mut store1,
            "for (let r = 0; r < 20; r++) { fragAccumulate(bimodal, sink); fragBonus(sink, 3); }",
        );
        trigger_consolidate(&mut store1);
        let mut cons1_reqs = take_tier_up_requests(&mut store1).unwrap();
        assert_eq!(cons1_reqs.len(), 1, "expected consolidated Tier-2 request on Worker 1");
        assert!(cons1_reqs[0].worker_cache, "Origin::Consolidate must keep worker_cache=true");
        assert!(cons1_reqs[0].link_runtime.is_some() || !store1.engine().offscript_links_imports());
        assert!(
            cons1_reqs[0].harvested_ics.values().any(|m| {
                m.keys().any(|(k, _, _)| *k == crate::lookups::compact_ic::IcSiteKind::Read)
                    && m.keys().any(|(k, _, _)| *k == crate::lookups::compact_ic::IcSiteKind::Store)
            }),
            "Origin::Consolidate must harvest both Read and Store constant-shape ICs"
        );
        let (cons1_key, cons1_compiled) = compile_on_cache(&mut store1, &mut cons1_reqs[0]);
        assert!(!cons1_compiled.cached);
        let layout = decode_ic_layout_dependencies(&cons1_compiled.unit.dependencies);
        let constant = layout.iter().flat_map(|f| &f.sites).filter(|site| site.constant.is_some()).count();
        assert!(constant >= 4, "{constant} sites with a constant path");
        assert!(cons1_reqs[0].harvested_ics.values().flat_map(|m| m.values()).any(|own| own.shape2.is_some()));
        assert!(install_tier_up(&mut store1, cons1_compiled).unwrap());
        let known = || TEST_KNOWN_SHAPES.with(std::cell::Cell::get);
        assert_eq!(known(), constant);
        turn(
            &mut store1,
            "
            sink.count = 0;
            if (fragAccumulate(bimodal, sink) !== 14 || fragBonus(sink, 3) !== 43 || sink.last !== 43) throw new Error('w1 post');
            const postRoute = [{ route2: true, kind: 18, weight: 9 }, { route2: true, kind: 4, weight: 6 }];
            for (let r = 0; r < 10; r++) {
                if (fragAccumulate(postRoute, sink) !== 17) throw new Error('w1 multi-route post');
            }
            ",
        );

        // Worker 2: shares `.tier` directory with deterministic identical shapes.
        // Both Tier-1 fragments load from `.tier` (`cached == true`), preserve `ic_layout`
        // via `IC_LAYOUT_DEP_TAG`, harvest the exact same constant shapes, and hit Worker 1's
        // consolidated Tier-2 `.tier` (`cached == true`) with zero recompilation!
        let mut store2 = launch_worker(false);
        turn(
            &mut store2,
            "for (let r = 0; r < 40; r++) { if (fragAccumulate(bimodal, sink) !== 14) throw new Error('w2 f1'); }",
        );
        let mut reqs2 = take_tier_up_requests(&mut store2).unwrap();
        let (_, frag1_w2) = compile_on_cache(&mut store2, &mut reqs2[0]);
        assert!(frag1_w2.cached, "Worker 2 Tier-1 fragment 1 must hit .tier cache");
        assert!(install_tier_up(&mut store2, frag1_w2).unwrap());

        turn(
            &mut store2,
            "for (let r = 0; r < 40; r++) { fragAccumulate(bimodal, sink); if (fragBonus(sink, 3) !== 42 + sink.count) throw new Error('w2 f2'); }",
        );
        let mut reqs2b = take_tier_up_requests(&mut store2).unwrap();
        let (_, frag2_w2) = compile_on_cache(&mut store2, &mut reqs2b[0]);
        assert!(frag2_w2.cached, "Worker 2 Tier-1 fragment 2 must hit .tier cache");
        assert!(install_tier_up(&mut store2, frag2_w2).unwrap());

        turn(
            &mut store2,
            "for (let r = 0; r < 20; r++) { fragAccumulate(bimodal, sink); fragBonus(sink, 3); }",
        );
        trigger_consolidate(&mut store2);
        let mut cons2_reqs = take_tier_up_requests(&mut store2).unwrap();
        assert_eq!(cons2_reqs.len(), 1);
        assert!(
            !cons2_reqs[0].harvested_ics.is_empty(),
            "Worker 2 must recover ic_layout from cached Tier-1 .tier units and harvest constant shapes"
        );
        let (cons2_key, cons2_compiled) = compile_on_cache(&mut store2, &mut cons2_reqs[0]);
        assert_eq!(cons1_key, cons2_key, "Workers 1 and 2 with deterministic shapes must produce identical .tier cache keys");
        assert!(cons2_compiled.cached, "Worker 2 consolidated Tier-2 super-unit must hit Worker 1's .tier cache");
        assert!(install_tier_up(&mut store2, cons2_compiled).unwrap());
        assert_eq!(known(), constant);
        turn(
            &mut store2,
            "sink.count = 0; if (fragAccumulate(bimodal, sink) !== 14 || fragBonus(sink, 3) !== 43 || sink.last !== 43) throw new Error('w2 post');",
        );

        // Worker 3: other shapes at startup (`__diverge` shifts the ids of those of `bimodal` & `sink`).
        // It still gets Worker 1's code, with its own shapes.
        let mut store3 = launch_worker(true);
        turn(
            &mut store3,
            "for (let r = 0; r < 40; r++) { fragAccumulate(bimodal, sink); }",
        );
        let mut reqs3 = take_tier_up_requests(&mut store3).unwrap();
        let (_, frag1_w3) = compile_on_cache(&mut store3, &mut reqs3[0]);
        assert!(install_tier_up(&mut store3, frag1_w3).unwrap());
        turn(
            &mut store3,
            "for (let r = 0; r < 40; r++) { fragAccumulate(bimodal, sink); fragBonus(sink, 3); }",
        );
        let mut reqs3b = take_tier_up_requests(&mut store3).unwrap();
        let (_, frag2_w3) = compile_on_cache(&mut store3, &mut reqs3b[0]);
        assert!(install_tier_up(&mut store3, frag2_w3).unwrap());
        turn(
            &mut store3,
            "for (let r = 0; r < 20; r++) { fragAccumulate(bimodal, sink); fragBonus(sink, 3); }",
        );
        trigger_consolidate(&mut store3);
        let mut cons3_reqs = take_tier_up_requests(&mut store3).unwrap();
        assert_eq!(cons3_reqs.len(), 1);
        let shapes = |request: &TierUpRequest| request.harvested_ics.values()
            .flat_map(|sites| sites.values().map(|own| own.shape1)).collect::<Vec<_>>();
        assert_eq!(shapes(&cons1_reqs[0]).len(), shapes(&cons3_reqs[0]).len());
        assert_ne!(shapes(&cons1_reqs[0]), shapes(&cons3_reqs[0]));
        let (cons3_key, cons3_compiled) = compile_on_cache(&mut store3, &mut cons3_reqs[0]);
        assert_eq!(cons1_key, cons3_key);
        assert!(cons3_compiled.cached);
        assert!(install_tier_up(&mut store3, cons3_compiled).unwrap());
        assert_eq!(known(), constant);
        turn(
            &mut store3,
            "sink.count = 0; if (fragAccumulate(bimodal, sink) !== 14 || fragBonus(sink, 3) !== 43 || sink.last !== 43) throw new Error('w3 post');",
        );

        let _ = std::fs::remove_dir_all(directory);
    }

    #[cfg(feature = "http")]
    #[test]
    fn wave10a_single_unit_hot_module_tier2_promotion_and_getter_proto_ic_harvesting() {
        use crate::embedding::{self, ModuleAnswer, ModuleEntry};
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                TEST_SINGLE_UNIT_TIER2.with(|c| c.set(false));
            }
        }
        TEST_SINGLE_UNIT_TIER2.with(|c| c.set(true));
        let _reset = Reset;
        if !crate::dynamic::tiered_modules()
            || !consolidate_enabled()
            || !single_unit_tier2_enabled()
            || !crate::lookups::compact_ic::enabled()
        {
            return;
        }
        let (mut store, runtime) = setup_base(Default::default());
        let host = store.data_mut();
        host.module_cache = Some(false);
        host.module_lazy = Some(Arc::new(crate::lazy::LazyOptions {
            tier_threshold: Some(40),
            batch_bytes: 4096,
            ..Default::default()
        }));
        let hot_src = r#"
            export function runSingleUnitHot(box, item, n) {
                let acc = 0;
                for (let i = 0; i < n; i++) {
                    acc += box.liveVal + item.compute(i & 3);
                }
                return acc;
            }
            Object.assign(globalThis, { runSingleUnitHot });
        "#;
        let cold_src = r#"
            export function runSingleUnitCold(obj, flag) {
                if (flag) {
                    return obj.alpha + obj.beta;
                }
                return 1;
            }
            Object.assign(globalThis, { runSingleUnitCold });
        "#;
        host.module_loader = Some(Box::new(move |_, _, key, _| {
            let src = if key.contains("cold.mjs") { cold_src } else { hot_src };
            ModuleAnswer::Ready {
                key: key.into(),
                url: key.into(),
                source: src.to_owned(),
            }
        }));
        let hot_compiles = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let cold_compiles = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let saw_tier2_getter_proto = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let hot_cnt = hot_compiles.clone();
        let cold_cnt = cold_compiles.clone();
        let tier2_flag = saw_tier2_getter_proto.clone();
        enable_background_tier_up_workers(&mut store, 64, 1, false, move |engine, wasm, full| {
            let wat = wasmprinter::print_bytes(wasm)?;
            if wat.contains("fs_scalar_body_runSingleUnitCold") {
                cold_cnt.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            if wat.contains("fs_scalar_body_runSingleUnitHot") {
                let c = hot_cnt.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                if c >= 2
                    && wat.contains("$AccessorMethod")
                    && wat.contains("fs_call_getter")
                    && wat.contains("$own_prototype")
                {
                    tier2_flag.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            crate::units::script_module(engine, wasm, full)
        })
        .unwrap();
        crate::dynamic::configure_node_tiering(&mut store);
        assert_eq!(
            embedding::import_module(&mut store, runtime, "hot.mjs").unwrap(),
            ModuleEntry::Evaluated
        );
        assert_eq!(
            embedding::import_module(&mut store, runtime, "cold.mjs").unwrap(),
            ModuleEntry::Evaluated
        );

        turn(
            &mut store,
            "
            let state = 10;
            const box = {};
            Object.defineProperty(box, 'liveVal', {
                enumerable: true,
                configurable: true,
                get() { return this === box ? state : -999; }
            });
            const proto = {
                base: 5,
                compute(x) { return this.offset + this.base + x; }
            };
            const item = Object.create(proto);
            item.offset = 20;
            globalThis.__w10 = { box, proto, item, setState(v) { state = v; } };
            ",
        );

        // Promote both single-unit modules to Tier-1, leaving `runSingleUnitCold`'s
        // property IC cells unwarmed (`flag = false`) while warming `runSingleUnitHot`'s
        // own-getter (`box.liveVal`) and depth-1 prototype method (`item.compute(...)`) ICs!
        turn(
            &mut store,
            "
            for (let r = 0; r < 50; r++) {
                if (runSingleUnitCold({ alpha: 1, beta: 2 }, false) !== 1) throw new Error('cold t0');
                if (runSingleUnitHot(__w10.box, __w10.item, 4) !== 146) throw new Error('hot t0');
            }
            ",
        );
        assert!(finish_tier_up(&mut store).unwrap() >= 2);
        assert_eq!(hot_compiles.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(cold_compiles.load(std::sync::atomic::Ordering::Relaxed), 1);

        // Warm `runSingleUnitHot`'s Tier-1 32B IC cells; never warm `runSingleUnitCold`'s IC cells.
        turn(
            &mut store,
            "
            for (let r = 0; r < 20; r++) {
                if (runSingleUnitHot(__w10.box, __w10.item, 4) !== 146) throw new Error('hot t1');
            }
            ",
        );

        // Advance past `SINGLE_UNIT_NODE_TURNS` + `CONSOLIDATE_IDLE_TURNS`.
        for _ in 0..(SINGLE_UNIT_NODE_TURNS + u32::from(CONSOLIDATE_IDLE_TURNS) + 4) {
            poll_node_tier_up(&mut store).unwrap();
        }
        let _ = finish_tier_up(&mut store).unwrap();

        assert_eq!(
            cold_compiles.load(std::sync::atomic::Ordering::Relaxed),
            1,
            "unwarmed 1-unit module must be retired without wasting a Tier-2 background compile"
        );
        assert_eq!(
            hot_compiles.load(std::sync::atomic::Ordering::Relaxed),
            2,
            "warmed 1-unit module must promote once to Tier-2"
        );
        assert!(
            saw_tier2_getter_proto.load(std::sync::atomic::Ordering::Relaxed),
            "Tier-2 promoted single-unit module must inline harvested OwnGetter + ProtoData method ICs"
        );
        let promotions = store
            .data()
            .offscript()
            .dynamic
            .as_ref()
            .unwrap()
            .background
            .as_ref()
            .unwrap()
            .single_unit_promotions;
        assert_eq!(promotions, 1);

        // Verify post-Tier-2 mutation soundness: changing getter closure state, redefining
        // the own getter, and mutating `proto.compute` mid-flight must observe exact semantics.
        turn(
            &mut store,
            "
            __w10.setState(30);
            if (runSingleUnitHot(__w10.box, __w10.item, 4) !== 226) throw new Error('post state');
            __w10.proto.compute = function(x) { return this.offset + 100 + x; };
            if (runSingleUnitHot(__w10.box, __w10.item, 4) !== 606) throw new Error('post proto mut');
            Object.defineProperty(__w10.box, 'liveVal', { value: 7, configurable: true, writable: true });
            if (runSingleUnitHot(__w10.box, __w10.item, 4) !== 514) throw new Error('post data redefine');
            ",
        );
    }
}
