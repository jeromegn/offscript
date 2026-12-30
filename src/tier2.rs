//! Automatic Live Host-Side Tier-2 Specialization on Real Traffic.
//!
//! Starts execution immediately in compiled Tier-1 native Wasm (zero Tier-0
//! interpreter cold penalty). Hot scalar function bodies cross a lightweight,
//! zero-allocation linear-memory heat counter threshold during live traffic and
//! enqueue their candidate descriptor into a bounded linear-memory ring.
//!
//! At an empty-stack turn boundary, the runtime harvests the candidate's live
//! 32-byte property IC cells (`src/lookups.rs`), 8-byte call ICs and branch pairs
//! from linear memory, compiles a Store-locked specialized Tier-2 `.wasm`/`.cwasm`
//! on a background host worker thread (zero guest compiler RSS, zero request-turn
//! stall, bounded `.cwasm` LRU cache shared across workers), and atomically swaps
//! the candidate's `$fs_scalar_code_table` slot.
//!
//! Every specialized site retains an exact inline guard (`br_on_cast` + compact
//! `shape_id`, `$fs_watch_epoch`, prototype identity, or `$Function` code index)
//! falling back to the original Tier-1 runtime helper on any shape transition,
//! property deletion, accessor redefinition, or prototype mutation.

mod branch_hints;
mod branch_profile;

use anyhow::{Context, Result, bail, ensure};
use branch_hints::GUARD_MISS;
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tarnik_ast::owned::CompactInstructions;
use tarnik_ast::{
    Global, Name, NameText, Nullable, Signature, WasmType as T, WatFunction, WatInstruction as W,
    WatModule,
};

/// Prefix of exports added to owner modules so Tier-2 instances link cleanly.
pub const EXPORT_PREFIX: &str = "offscript.tier2.";
pub const CTRL_EXPORT: &str = "offscript.tier2.ctrl";
pub const UID_EXPORT: &str = "offscript.tier2.uid";
pub const HOOK_EXPORT: &str = "offscript.tier2.hook";
pub const ENTRY_EXPORT: &str = "offscript.tier2.entry";
pub const CODE_EXPORT_PREFIX: &str = "offscript.tier2.code";
pub const OWNER_IMPORT_MODULE: &str = "offscript-tier2-owner";

/// Export name of candidate `cand_idx` inside a coalesced multi-function Tier-2 module.
pub fn entry_export_name(cand_idx: u32) -> String {
    format!("{ENTRY_EXPORT}.{cand_idx}")
}

/// Export name of code table index `code_idx` inside a coalesced / cross-unit Tier-2 module.
pub fn code_export_name(code_idx: u32) -> String {
    format!("{CODE_EXPORT_PREFIX}.{code_idx}")
}

/// Per-unit import module name for multi-unit Tier-2 Super-Modules.
pub fn owner_import_module_for(unit_uid: u64) -> String {
    format!("{OWNER_IMPORT_MODULE}-{unit_uid:016x}")
}

/// Maximum coalesced `.cwasm` batch installations per unit per prototype epoch.
/// Keeping this at `1` guarantees at most one Tier-2 `Instance` and one `W^X`
/// `DynamicCodeBuffer` per unit (zero superseded `.cwasm` retention and
/// deterministic cross-worker cache keys).
pub const MAX_UNIT_BATCH_REBUILDS: u8 = 1;

/// Default per-function call count before Tier-2 feedback harvest.
pub const DEFAULT_HEAT_THRESHOLD: u32 = 64;
/// Maximum Tier-2 candidates instrumented per unit/module.
pub const MAX_TIER2_CANDIDATES: usize = 64;
/// Ring capacity in entries (matches `MAX_TIER2_CANDIDATES` so it cannot overflow).
pub const RING_CAP: u32 = 64;
pub const RING_MASK: u32 = RING_CAP - 1;
/// Ring header bytes: `[ring_write: u32, ring_read: u32, in_flight: u32, cand_count: u32]`.
pub const CTRL_HEADER_BYTES: u32 = 16;
/// Bytes per ring entry: `[cand_idx: u32, prop_base: u32, prop_len_and_call_len: u32, call_base: u32]`.
pub const RING_ENTRY_BYTES: u32 = 16;
pub const CTRL_CANDS_OFFSET: u32 = CTRL_HEADER_BYTES + RING_CAP * RING_ENTRY_BYTES;
/// Maximum Tier-2 specializations per function across `$fs_watch_epoch` drift.
pub const MAX_TIER2_VERSIONS_PER_FUNC: u8 = 2;

/// Explicit process-wide template registry bounds (`AGENTS.md`).
pub const MAX_TIER2_REGISTERED_UNITS: usize = 256;
pub const MAX_TIER2_REGISTRY_BYTES: usize = 32 << 20;

/// Explicit host Tier-2 `.cwasm` / `.wasm` cache & background queue bounds (`AGENTS.md`).
pub const MAX_TIER2_CWASM_ENTRIES: usize = 256;
pub const MAX_TIER2_CWASM_BYTES: usize = 16 << 20;
pub const MAX_IN_FLIGHT_TIER2_JOBS: usize = 64;

/// Narrow compact shape word upper bound (`shape.id + 1 in 1..=61439`).
const NARROW_SHAPE_WORD_MAX: i32 = 61_439;
const CALL_PROPS_MASK: i32 = !(255 ^ crate::call_protocol::PLAIN);
const CALL_FLIP_BITS: i32 = 1 | crate::call_protocol::AGNOSTIC;

const SIDECAR_MAGIC: &[u8; 8] = b"FST2TPL2";

thread_local! {
    static COMPILE_SCOPE_DEPTH: Cell<u32> = const { Cell::new(0) };

    // Host tests dispatch on the current thread. Concurrent VM submissions
    // and other sessions must not satisfy their post-install assertions.
    #[cfg(test)]
    static HOST_TEST_INSTALLS: Cell<usize> = const { Cell::new(0) };
}

static LAST_WHOLE_UID: AtomicU64 = AtomicU64::new(0);

pub fn take_last_whole_unit_uid() -> Option<u64> {
    match LAST_WHOLE_UID.swap(0, Ordering::AcqRel) {
        0 => None,
        uid => Some(uid),
    }
}

/// RAII guard enabling Tier-1 heat/call-IC instrumentation for server & VM compiles
/// while keeping one-shot CLI `offscript compile`/`run` and Test262 byte-identical.
pub struct CompileScope {
    _priv: (),
}

impl CompileScope {
    pub fn enter() -> Self {
        COMPILE_SCOPE_DEPTH.with(|d| d.set(d.get().saturating_add(1)));
        Self { _priv: () }
    }
}

impl Drop for CompileScope {
    fn drop(&mut self) {
        COMPILE_SCOPE_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// Whether the calling thread is currently inside a `CompileScope`.
pub fn in_compile_scope() -> bool {
    COMPILE_SCOPE_DEPTH.with(|d| d.get() > 0)
}

/// Whether live Tier-2 instrumentation is active for the current compile.
pub fn enabled() -> bool {
    match env_override() {
        Some(v) => v,
        None => in_compile_scope(),
    }
}

/// Whether live Tier-2 instrumentation will be active inside a server `CompileScope`.
pub fn server_enabled() -> bool {
    env_override().unwrap_or(true)
}

/// Whether live Tier-2 instrumentation is enabled for `--whole-program` AOT images
/// (opt-in via `OFFSCRIPT_LIVE_TIER2=1` so monolithic whole-program builds keep
/// full intra-module direct-call Cranelift inlining by default).
pub fn whole_program_enabled() -> bool {
    env_override().unwrap_or(false)
}

fn env_override() -> Option<bool> {
    static OVERRIDE: OnceLock<Option<bool>> = OnceLock::new();
    *OVERRIDE.get_or_init(|| {
        let raw = std::env::var("OFFSCRIPT_LIVE_TIER2").ok()?;
        match raw.trim() {
            "0" | "false" | "off" | "no" => Some(false),
            "1" | "true" | "on" | "yes" => Some(true),
            _ => None,
        }
    })
}

pub fn heat_threshold() -> u32 {
    static THRESHOLD: OnceLock<u32> = OnceLock::new();
    *THRESHOLD.get_or_init(|| {
        std::env::var("OFFSCRIPT_TIER2_THRESHOLD")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&v| v >= 1)
            .unwrap_or(DEFAULT_HEAT_THRESHOLD)
    })
}

// ---------------------------------------------------------------------------
// Telemetry
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct Tier2Telemetry {
    pub instrumented_units: AtomicU64,
    pub instrumented_candidates: AtomicU64,
    pub feedback_submissions: AtomicU64,
    pub cache_hits: AtomicU64,
    pub background_compiles: AtomicU64,
    pub coalesced_batches: AtomicU64,
    pub super_modules: AtomicU64,
    pub specialized_installs: AtomicU64,
    pub specialized_prop_sites: AtomicU64,
    pub hoisted_receiver_reads: AtomicU64,
    pub folded_negative_reads: AtomicU64,
    pub specialized_call_sites: AtomicU64,
    pub branch_hints: AtomicU64,
    pub guard_hints: AtomicU64,
}

pub fn global_telemetry() -> &'static Tier2Telemetry {
    static TEL: Tier2Telemetry = Tier2Telemetry {
        instrumented_units: AtomicU64::new(0),
        instrumented_candidates: AtomicU64::new(0),
        feedback_submissions: AtomicU64::new(0),
        cache_hits: AtomicU64::new(0),
        background_compiles: AtomicU64::new(0),
        coalesced_batches: AtomicU64::new(0),
        super_modules: AtomicU64::new(0),
        specialized_installs: AtomicU64::new(0),
        specialized_prop_sites: AtomicU64::new(0),
        hoisted_receiver_reads: AtomicU64::new(0),
        folded_negative_reads: AtomicU64::new(0),
        specialized_call_sites: AtomicU64::new(0),
        branch_hints: AtomicU64::new(0),
        guard_hints: AtomicU64::new(0),
    };
    &TEL
}

#[cfg(any(feature = "http", feature = "unikernel-vm"))]
pub(crate) fn metrics() -> serde_json::Value {
    let t2 = global_telemetry();
    serde_json::json!({
        "instrumented_units": t2.instrumented_units.load(Ordering::Relaxed),
        "instrumented_candidates": t2.instrumented_candidates.load(Ordering::Relaxed),
        "submissions": t2.feedback_submissions.load(Ordering::Relaxed),
        "background_compiles": t2.background_compiles.load(Ordering::Relaxed),
        "coalesced_batches": t2.coalesced_batches.load(Ordering::Relaxed),
        "super_modules": t2.super_modules.load(Ordering::Relaxed),
        "specialized_installs": t2.specialized_installs.load(Ordering::Relaxed),
        "cache_hits": t2.cache_hits.load(Ordering::Relaxed),
        "prop_sites": t2.specialized_prop_sites.load(Ordering::Relaxed),
        "hoisted_reads": t2.hoisted_receiver_reads.load(Ordering::Relaxed),
        "negative_folds": t2.folded_negative_reads.load(Ordering::Relaxed),
        "call_sites": t2.specialized_call_sites.load(Ordering::Relaxed),
        "branch_hints": t2.branch_hints.load(Ordering::Relaxed),
        "guard_hints": t2.guard_hints.load(Ordering::Relaxed),
    })
}

// ---------------------------------------------------------------------------
// Portable Candidate & Unit Templates (`Send + Sync`, Bounded Registry)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropSiteKind {
    ReadNamed,
    ReadMethod,
    ReadSplit,
    StoreNamed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallSiteMeta {
    pub cell_addr: u32,
    pub arity: u8,
}

#[derive(Clone, Debug)]
pub struct SmallCalleeTemplate {
    pub code_idx: i32,
    pub is_wide: bool,
    pub name: String,
    pub params: Vec<(Option<Name>, T)>,
    pub results: Vec<T>,
    pub locals: Vec<(Name, T)>,
    pub body: CompactInstructions,
}

#[derive(Clone, Debug)]
pub struct Tier2CandidateTemplate {
    pub cand_idx: u32,
    pub code_idx: u32,
    pub is_wide: bool,
    pub func_name: String,
    pub params: Vec<(Option<Name>, T)>,
    pub results: Vec<T>,
    pub locals: Vec<(Name, T)>,
    pub body: CompactInstructions,
    pub prop_base: u32,
    pub prop_bytes: u16,
    pub prop_sites: Vec<(u32, PropSiteKind)>,
    pub call_base: u32,
    /// Call ICs followed by zero or more 8-byte branch counter pairs.
    pub call_bytes: u16,
    pub call_sites: Vec<CallSiteMeta>,
    pub frame_site: Option<(String, ((u64, u32), u32))>,
}

#[derive(Clone, Debug)]
pub enum OwnerLinkKind {
    /// Split/dynamic unit linked against `(rt_inst, owner_inst)`.
    SplitUnit {
        runtime_namespace: String,
        runtime_types_len: usize,
        runtime_functions: BTreeMap<String, String>,
        runtime_globals: BTreeMap<String, String>,
        runtime_tables: BTreeMap<String, (usize, String)>,
        runtime_tags: BTreeMap<String, String>,
        non_collecting: BTreeSet<String>,
        host_functions: BTreeSet<String>,
    },
    /// Standalone whole-program module linked against `owner_inst` alone.
    WholeModule {
        tables: BTreeMap<String, (usize, String)>,
        tags: BTreeMap<String, String>,
    },
}

#[derive(Clone, Debug)]
pub struct Tier2UnitTemplates {
    pub unit_uid: u64,
    pub ctrl_addr: u32,
    pub link: OwnerLinkKind,
    /// Full canonical type groups (`(defined_names, wat_text)`) in module order.
    pub types: Vec<(Vec<String>, String)>,
    /// Functions exported from the owner module as `"offscript.tier2.f.<bare>"` -> import WAT `(func $name ...)`.
    pub owner_functions: BTreeMap<String, String>,
    /// Globals exported from the owner module as `"offscript.tier2.g.<bare>"` -> import type WAT.
    pub owner_globals: BTreeMap<String, String>,
    /// Small `PLAIN` scalar/wide bodies in the same module eligible for direct cloning/inlining.
    pub small_callees: BTreeMap<i32, SmallCalleeTemplate>,
    /// Other Tier-2 candidates in the same module (`$fs_scalar_body_*` -> `(code_idx, is_wide)`),
    /// rewritten to indirect `$fs_scalar_code_table` / `$fs_wide_code_table` calls (or direct
    /// calls inside a coalesced / fused Super-Module).
    pub sibling_candidates: BTreeMap<String, (i32, bool)>,
    pub candidates: Vec<Tier2CandidateTemplate>,
    pub estimated_bytes: usize,
}

impl Tier2UnitTemplates {
    pub fn candidate(&self, cand_idx: u32) -> Option<&Tier2CandidateTemplate> {
        self.candidates.get(cand_idx as usize)
    }
}

#[derive(Default)]
struct BoundedTemplateRegistry {
    map: HashMap<u64, Arc<Tier2UnitTemplates>>,
    order: VecDeque<u64>,
    bytes: usize,
}

impl BoundedTemplateRegistry {
    fn insert(&mut self, tpl: Arc<Tier2UnitTemplates>) {
        let uid = tpl.unit_uid;
        if let Some(prev) = self.map.remove(&uid) {
            self.bytes = self.bytes.saturating_sub(prev.estimated_bytes);
            self.order.retain(|&k| k != uid);
        }
        if tpl.estimated_bytes > MAX_TIER2_REGISTRY_BYTES / 2 {
            return;
        }
        while (self.map.len() >= MAX_TIER2_REGISTERED_UNITS
            || self.bytes.saturating_add(tpl.estimated_bytes) > MAX_TIER2_REGISTRY_BYTES)
            && let Some(old_uid) = self.order.pop_front()
        {
            if let Some(old) = self.map.remove(&old_uid) {
                self.bytes = self.bytes.saturating_sub(old.estimated_bytes);
            }
        }
        self.bytes += tpl.estimated_bytes;
        self.map.insert(uid, tpl);
        self.order.push_back(uid);
    }

    fn get(&self, uid: u64) -> Option<Arc<Tier2UnitTemplates>> {
        self.map.get(&uid).cloned()
    }
}

fn template_registry() -> &'static Mutex<BoundedTemplateRegistry> {
    static REG: OnceLock<Mutex<BoundedTemplateRegistry>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(BoundedTemplateRegistry::default()))
}

pub fn lookup_unit_templates(unit_uid: u64) -> Option<Arc<Tier2UnitTemplates>> {
    template_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(unit_uid)
}

pub fn register_unit_templates(tpl: Arc<Tier2UnitTemplates>) {
    template_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(tpl);
}

#[cfg(test)]
pub fn registry_stats() -> (usize, usize) {
    let g = template_registry().lock().unwrap_or_else(|e| e.into_inner());
    (g.map.len(), g.bytes)
}

// ---------------------------------------------------------------------------
// Live Feedback Summary & Digest
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteFeedback {
    /// Narrow compact own data slot: primary `(shape_word, slot)` + up to 2 PIC secondaries.
    OwnData {
        primary: (i32, i32),
        secondaries: Vec<(i32, i32)>,
    },
    /// Watched prototype-chain negative absence (`undefined` -> `ref.null any`).
    NegativeAbsence {
        recv_shape_word: i32,
        watch_epoch: i32,
        first_proto_id: i32,
    },
    /// Watched prototype-chain data property (`1` or `2` links up).
    InheritedData {
        recv_shape_word: i32,
        anchor_id: i32,
        watch_epoch: i32,
        second_link: bool,
        holder_slot: i32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallFeedbackEntry {
    pub ordinal: u16,
    pub primary_code: i32,
    pub secondary_code: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tier2Feedback {
    pub watch_epoch: i32,
    pub prop_sites: BTreeMap<u32, SiteFeedback>,
    pub call_sites: Vec<CallFeedbackEntry>,
    pub depends_on_watch_epoch: bool,
    /// Only stable directions affect code generation and cache identity.
    pub branch_bias: [i8; branch_profile::MAX_SITES],
}

impl Tier2Feedback {
    pub fn is_empty(&self) -> bool {
        self.prop_sites.is_empty() && self.call_sites.is_empty()
    }

    /// Per-candidate specialization benefit score.
    ///
    /// Models net work saved relative to Tier-1 (which already executes
    /// 1-shape monomorphic reads/stores and monomorphic scalar calls inline via
    /// unit-local `$fs_unit_read_at` / `$fs_unit_store_at` / `$fs_t1_call_scalar`):
    /// - `+4` per 2–3-shape polymorphic own-data site, watched `NegativeAbsence`
    ///   fold, watched `InheritedData` fold, or cloned/bimorphic dynamic call.
    /// - Up to `+2` for `>= 3` monomorphic own-data sites eligible for
    ///   dominating `$PropertyValuesArray` hoisting (never reaches `>= 4` alone,
    ///   preventing purely monomorphic units like Zod/Hono from paying cross-`vmctx`
    ///   transitions without polymorphic or negative-absence wins).
    /// - `-2` per non-local `owner_functions` (`offscript-tier2-owner`) direct
    ///   callee in `SplitUnit` that would become a cross-`vmctx` import call.
    pub fn candidate_score(
        &self,
        unit: &Tier2UnitTemplates,
        cand: &Tier2CandidateTemplate,
    ) -> u32 {
        if self.is_empty() {
            return 0;
        }
        let is_split = matches!(unit.link, OwnerLinkKind::SplitUnit { .. });
        let mut score = 0u32;
        let mut mono_own_sites = 0u32;
        for fb in self.prop_sites.values() {
            match fb {
                SiteFeedback::OwnData { secondaries, .. } => {
                    if !secondaries.is_empty() {
                        score += 4;
                    } else {
                        mono_own_sites += 1;
                    }
                }
                SiteFeedback::NegativeAbsence { .. } | SiteFeedback::InheritedData { .. } => {
                    score += 4;
                }
            }
        }
        score += mono_hoist_score(mono_own_sites);
        for c in &self.call_sites {
            let primary_cloned = unit.small_callees.contains_key(&c.primary_code);
            let secondary_cloned = c
                .secondary_code
                .is_some_and(|s| unit.small_callees.contains_key(&s));
            if primary_cloned || secondary_cloned || c.secondary_code.is_some() {
                score += 4;
            } else if is_split
                && unit
                    .candidates
                    .iter()
                    .any(|sc| sc.code_idx as i32 == c.primary_code)
            {
                score += 1;
            }
        }
        if is_split && score > 0 && !unit.owner_functions.is_empty() {
            let body_list = cand.body.clone().into_list();
            let (mut out_calls, mut loop_calls) = (0u32, 0u32);
            let mut uniq_owners = HashSet::new();
            count_owner_calls_with(
                &body_list,
                &|s| unit.owner_functions.contains_key(s),
                false,
                &mut out_calls,
                &mut loop_calls,
                &mut uniq_owners,
            );
            let penalty = loop_calls
                .saturating_mul(6)
                .saturating_add((uniq_owners.len() as u32).saturating_mul(2));
            score = score.saturating_sub(penalty);
        }
        score
    }

    pub fn is_profitable(
        &self,
        unit: &Tier2UnitTemplates,
        cand: &Tier2CandidateTemplate,
    ) -> bool {
        let min_score = if matches!(unit.link, OwnerLinkKind::SplitUnit { .. }) {
            6
        } else {
            4
        };
        self.candidate_score(unit, cand) >= min_score
    }

    pub fn digest(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(b"offscript-live-tier2-feedback-v2\0");
        h.update(self.branch_bias.map(|v| v as u8));
        for (&site_addr, fb) in &self.prop_sites {
            h.update(site_addr.to_le_bytes());
            match fb {
                SiteFeedback::OwnData {
                    primary,
                    secondaries,
                } => {
                    h.update([1u8, secondaries.len() as u8]);
                    h.update(primary.0.to_le_bytes());
                    h.update(primary.1.to_le_bytes());
                    for &(sw, sl) in secondaries {
                        h.update(sw.to_le_bytes());
                        h.update(sl.to_le_bytes());
                    }
                }
                SiteFeedback::NegativeAbsence {
                    recv_shape_word,
                    watch_epoch,
                    first_proto_id,
                } => {
                    h.update([2u8]);
                    h.update(recv_shape_word.to_le_bytes());
                    h.update(watch_epoch.to_le_bytes());
                    h.update(first_proto_id.to_le_bytes());
                }
                SiteFeedback::InheritedData {
                    recv_shape_word,
                    anchor_id,
                    watch_epoch,
                    second_link,
                    holder_slot,
                } => {
                    h.update([3u8, u8::from(*second_link)]);
                    h.update(recv_shape_word.to_le_bytes());
                    h.update(anchor_id.to_le_bytes());
                    h.update(watch_epoch.to_le_bytes());
                    h.update(holder_slot.to_le_bytes());
                }
            }
        }
        h.update([0xff]);
        for c in &self.call_sites {
            h.update(c.ordinal.to_le_bytes());
            h.update(c.primary_code.to_le_bytes());
            h.update(c.secondary_code.unwrap_or(-1).to_le_bytes());
        }
        h.finalize().into()
    }
}

#[inline]
fn read_i32_le(bytes: &[u8], off: usize) -> Option<i32> {
    let s = bytes.get(off..off + 4)?;
    Some(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Harvest structured `Tier2Feedback` for `cand` from its raw linear-memory
/// property-site window (`prop_window` starting at `cand.prop_base`) and
/// call and branch feedback window (`call_window` starting at `cand.call_base`).
pub fn harvest_candidate_feedback(
    cand: &Tier2CandidateTemplate,
    watch_epoch: i32,
    prop_window: &[u8],
    call_window: &[u8],
) -> Tier2Feedback {
    let mut prop_sites = BTreeMap::new();
    let mut depends_on_watch_epoch = false;

    for &(site_addr, kind) in &cand.prop_sites {
        let Some(rel) = site_addr.checked_sub(cand.prop_base).map(|v| v as usize) else {
            continue;
        };
        let Some(cell) = prop_window.get(rel..rel + 32) else {
            continue;
        };
        let w4 = read_i32_le(cell, 4).unwrap_or(0);
        let w8 = read_i32_le(cell, 8).unwrap_or(0);
        let w12 = read_i32_le(cell, 12).unwrap_or(0);
        let w16 = read_i32_le(cell, 16).unwrap_or(0);
        let w20 = read_i32_le(cell, 20).unwrap_or(0);
        let w24 = read_i32_le(cell, 24).unwrap_or(0);
        let w28 = read_i32_le(cell, 28).unwrap_or(0);

        if (1..=NARROW_SHAPE_WORD_MAX).contains(&w24) && (0..64).contains(&w28) {
            // Narrow compact own data slot.
            let mut secondaries = Vec::new();
            if kind != PropSiteKind::StoreNamed && w8 == -16 {
                for raw in [w4, w12, w16] {
                    if raw > 0 {
                        let sec_shape = ((raw as u32) >> 6) as i32;
                        let sec_slot = raw & 63;
                        if (1..=NARROW_SHAPE_WORD_MAX).contains(&sec_shape)
                            && sec_shape != w24
                            && !secondaries.iter().any(|&(s, _)| s == sec_shape)
                            && secondaries.len() < 2
                        {
                            secondaries.push((sec_shape, sec_slot));
                        }
                    }
                }
            }
            prop_sites.insert(
                site_addr,
                SiteFeedback::OwnData {
                    primary: (w24, w28),
                    secondaries,
                },
            );
            continue;
        }

        if matches!(kind, PropSiteKind::ReadNamed | PropSiteKind::ReadSplit)
            && w24 == 0
            && (1..=NARROW_SHAPE_WORD_MAX).contains(&w8)
            && (512..1024).contains(&w20)
            && w16 > 0
            && w16 == watch_epoch
            && w12 > 0
        {
            depends_on_watch_epoch = true;
            prop_sites.insert(
                site_addr,
                SiteFeedback::NegativeAbsence {
                    recv_shape_word: w8,
                    watch_epoch: w16,
                    first_proto_id: w12,
                },
            );
            continue;
        }

        if matches!(kind, PropSiteKind::ReadNamed | PropSiteKind::ReadMethod) && w24 >= 65_536 {
            let recv_shape = w24 & 0xffff;
            let anchor_id = (w24 >> 16) & 0xffff;
            let cell_epoch = ((w28 as u32) >> 7) as i32;
            let second_link = (w28 & 64) != 0;
            let holder_slot = w28 & 63;
            if (1..=NARROW_SHAPE_WORD_MAX).contains(&recv_shape)
                && (1..32_768).contains(&anchor_id)
                && cell_epoch > 0
                && cell_epoch == watch_epoch
                && (0..64).contains(&holder_slot)
            {
                depends_on_watch_epoch = true;
                prop_sites.insert(
                    site_addr,
                    SiteFeedback::InheritedData {
                        recv_shape_word: recv_shape,
                        anchor_id,
                        watch_epoch: cell_epoch,
                        second_link,
                        holder_slot,
                    },
                );
            }
        }
    }

    let mut call_sites = Vec::new();
    for (ord, meta) in cand.call_sites.iter().enumerate() {
        let Some(rel) = meta.cell_addr.checked_sub(cand.call_base).map(|v| v as usize) else {
            continue;
        };
        let Some(cell) = call_window.get(rel..rel + 8) else {
            continue;
        };
        let c0 = read_i32_le(cell, 0).unwrap_or(0);
        let c1 = read_i32_le(cell, 4).unwrap_or(0);
        if c0 > 0 {
            let primary_code = c0 - 1;
            let secondary_code = (c1 > 0 && c1 != c0).then_some(c1 - 1);
            call_sites.push(CallFeedbackEntry {
                ordinal: ord as u16,
                primary_code,
                secondary_code,
            });
        }
    }

    let branch_bias = branch_directions(call_window, cand.call_bytes, cand.call_sites.len());
    Tier2Feedback {
        branch_bias,
        watch_epoch,
        prop_sites,
        call_sites,
        depends_on_watch_epoch,
    }
}

// ---------------------------------------------------------------------------
// Tier-1 Instrumentation (`instrument_split_unit` & `instrument_whole_module`)
// ---------------------------------------------------------------------------

struct ScannedCandidate {
    code_idx: u32,
    is_wide: bool,
    func_name: String,
    insn_count: usize,
    prop_sites: Vec<(u32, PropSiteKind)>,
    prop_base: u32,
    prop_bytes: u16,
    call_count: usize,
    branch_count: usize,
}

fn classify_prop_callee(callee: &str) -> Option<PropSiteKind> {
    match callee {
        "$fs_read_named_property_at" | "$fs_unit_read_at" => Some(PropSiteKind::ReadNamed),
        "$fs_read_method_at" | "$fs_unit_method_at" => Some(PropSiteKind::ReadMethod),
        "$fs_property_split_at" | "$fs_unit_split_at" => Some(PropSiteKind::ReadSplit),
        "$set_property_value_at" | "$fs_unit_store_at" => Some(PropSiteKind::StoreNamed),
        _ => None,
    }
}

fn classify_dynamic_call_arity(callee: &str) -> Option<u8> {
    match callee {
        "$fs_call_scalar0" | "$fs_unit_callback0" => Some(0),
        "$fs_call_scalar1" | "$fs_unit_callback1" => Some(1),
        "$fs_call_scalar2" | "$fs_unit_callback2" => Some(2),
        "$fs_call_scalar3" | "$fs_unit_callback3" => Some(3),
        "$fs_call_scalar" | "$fs_call_scalar4" => Some(4),
        "$fs_call_wide8" => Some(8),
        _ => None,
    }
}

// The compact four-argument entry produced by late_cleanup omits the
// argument count and metadata. Both tier helpers use the general scalar
// signature. Expand only at instrumented or specialized sites so a cold
// unmodified call still goes to its original entry.
fn restore_scalar_metadata(out: &mut Vec<W>, callee: &str) {
    if callee == "$fs_call_scalar4" {
        out.extend([W::I32Const(4), W::RefNull(T::Anyref)]);
    }
}

#[inline]
fn arity_slot(arity: u8) -> usize {
    match arity {
        0..=4 => arity as usize,
        8 => 5,
        _ => unreachable!("unsupported dynamic call arity {arity}"),
    }
}

#[inline]
fn tier1_call_helper_name(arity: u8) -> &'static str {
    match arity {
        0 => "$fs_t1_call_scalar0",
        1 => "$fs_t1_call_scalar1",
        2 => "$fs_t1_call_scalar2",
        3 => "$fs_t1_call_scalar3",
        4 => "$fs_t1_call_scalar4",
        8 => "$fs_t1_call_wide8",
        _ => unreachable!("unsupported dynamic call arity {arity}"),
    }
}

#[inline]
fn fallback_call_helper_name(arity: u8) -> &'static str {
    match arity {
        0 => "$fs_call_scalar0",
        1 => "$fs_call_scalar1",
        2 => "$fs_call_scalar2",
        3 => "$fs_call_scalar3",
        4 => "$fs_call_scalar",
        8 => "$fs_call_wide8",
        _ => unreachable!("unsupported dynamic call arity {arity}"),
    }
}

fn scan_body_sites(
    list: &[W],
    prop_sites: &mut Vec<(u32, PropSiteKind)>,
    call_count: &mut usize,
    has_unsupported_raw: &mut bool,
) {
    for (idx, insn) in list.iter().enumerate() {
        match insn {
            W::Block {
                label,
                instructions,
                ..
            } => {
                if label.as_str() == "$fs_split_done" || label.as_str() == "$fs_store_done" {
                    continue;
                }
                scan_body_sites(
                    &instructions.borrow(),
                    prop_sites,
                    call_count,
                    has_unsupported_raw,
                );
            }
            W::Loop { instructions, .. } => {
                scan_body_sites(
                    &instructions.borrow(),
                    prop_sites,
                    call_count,
                    has_unsupported_raw,
                );
            }
            W::If { then, r#else } => {
                scan_body_sites(&then.borrow(), prop_sites, call_count, has_unsupported_raw);
                if let Some(arm) = r#else {
                    scan_body_sites(&arm.borrow(), prop_sites, call_count, has_unsupported_raw);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                scan_body_sites(
                    &try_block.borrow(),
                    prop_sites,
                    call_count,
                    has_unsupported_raw,
                );
                for (_, arm) in catches {
                    scan_body_sites(&arm.borrow(), prop_sites, call_count, has_unsupported_raw);
                }
                if let Some(arm) = catch_all {
                    scan_body_sites(&arm.borrow(), prop_sites, call_count, has_unsupported_raw);
                }
            }
            W::Call(callee) => {
                if let Some(kind) = classify_prop_callee(callee) {
                    let valid_args = match kind {
                        PropSiteKind::StoreNamed => {
                            idx >= 1
                                && matches!(list.get(idx - 1), Some(W::I32Const(s)) if *s > 0)
                        }
                        _ => {
                            idx >= 2
                                && matches!(list.get(idx - 1), Some(W::I32Const(s)) if *s > 0)
                                && matches!(list.get(idx - 2), Some(W::I32Const(_)))
                        }
                    };
                    if valid_args && let Some(W::I32Const(site)) = list.get(idx - 1) {
                        prop_sites.push((*site as u32, kind));
                    }
                } else if classify_dynamic_call_arity(callee).is_some() && *call_count < 64 {
                    *call_count += 1;
                }
            }
            W::LocalGetSlot(_) | W::LocalSetSlot(_) | W::LocalTeeSlot(_) => {
                *has_unsupported_raw = true;
            }
            _ => {}
        }
    }
}

fn rewrite_tier1_dynamic_calls(
    list: &mut Vec<W>,
    next_cell_addr: &mut u32,
    recorded: &mut Vec<CallSiteMeta>,
    used_arities: &mut [bool; 6],
) {
    let mut out = Vec::with_capacity(list.len() + 8);
    for insn in std::mem::take(list) {
        match insn {
            W::Block {
                label,
                signature,
                instructions,
            } => {
                if label.as_str() != "$fs_split_done" && label.as_str() != "$fs_store_done" {
                    rewrite_tier1_dynamic_calls(
                        &mut instructions.borrow_mut(),
                        next_cell_addr,
                        recorded,
                        used_arities,
                    );
                }
                out.push(W::Block {
                    label,
                    signature,
                    instructions,
                });
            }
            W::Loop {
                label,
                instructions,
            } => {
                rewrite_tier1_dynamic_calls(
                    &mut instructions.borrow_mut(),
                    next_cell_addr,
                    recorded,
                    used_arities,
                );
                out.push(W::Loop {
                    label,
                    instructions,
                });
            }
            W::If { then, r#else } => {
                rewrite_tier1_dynamic_calls(
                    &mut then.borrow_mut(),
                    next_cell_addr,
                    recorded,
                    used_arities,
                );
                if let Some(ref arm) = r#else {
                    rewrite_tier1_dynamic_calls(
                        &mut arm.borrow_mut(),
                        next_cell_addr,
                        recorded,
                        used_arities,
                    );
                }
                out.push(W::If { then, r#else });
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                rewrite_tier1_dynamic_calls(
                    &mut try_block.borrow_mut(),
                    next_cell_addr,
                    recorded,
                    used_arities,
                );
                for (_, arm) in &catches {
                    rewrite_tier1_dynamic_calls(
                        &mut arm.borrow_mut(),
                        next_cell_addr,
                        recorded,
                        used_arities,
                    );
                }
                if let Some(ref arm) = catch_all {
                    rewrite_tier1_dynamic_calls(
                        &mut arm.borrow_mut(),
                        next_cell_addr,
                        recorded,
                        used_arities,
                    );
                }
                out.push(W::Try {
                    try_block,
                    catches,
                    catch_all,
                });
            }
            W::Call(ref callee)
                if recorded.len() < 64 && classify_dynamic_call_arity(callee).is_some() =>
            {
                let arity = classify_dynamic_call_arity(callee).unwrap();
                let addr = *next_cell_addr;
                *next_cell_addr += 8;
                recorded.push(CallSiteMeta {
                    cell_addr: addr,
                    arity,
                });
                used_arities[arity_slot(arity)] = true;
                restore_scalar_metadata(&mut out, callee);
                out.push(W::I32Const(addr as i32));
                out.push(W::call(tier1_call_helper_name(arity)));
            }
            other => out.push(other),
        }
    }
    *list = out;
}

fn rewrite_direct_calls_to_candidates(
    list: &mut Vec<W>,
    targets: &BTreeMap<String, (i32, bool)>,
    direct_renames: Option<&HashMap<String, String>>,
) {
    let mut i = 0;
    while i < list.len() {
        match &list[i] {
            W::Call(callee) => {
                let name = callee.as_str();
                if let Some(new_name) = direct_renames.and_then(|m| m.get(name)) {
                    list[i] = W::Call(new_name.as_str().into());
                    i += 1;
                    continue;
                }
                if let Some(&(code_idx, is_wide)) = targets.get(name) {
                    let (tbl, sig) = if is_wide {
                        ("$fs_wide_code_table", "$fs_wide_signature")
                    } else {
                        ("$fs_scalar_code_table", "$fs_scalar_signature")
                    };
                    list.splice(
                        i..=i,
                        [
                            W::I32Const(code_idx),
                            W::CallIndirect {
                                table: tbl.into(),
                                signature: sig.into(),
                            },
                        ],
                    );
                    i += 2;
                    continue;
                }
            }
            W::ReturnCall(callee) => {
                let name = callee.as_str();
                if let Some(new_name) = direct_renames.and_then(|m| m.get(name)) {
                    list[i] = W::ReturnCall(new_name.as_str().into());
                    i += 1;
                    continue;
                }
                if let Some(&(code_idx, is_wide)) = targets.get(name) {
                    let (tbl, sig) = if is_wide {
                        ("$fs_wide_code_table", "$fs_wide_signature")
                    } else {
                        ("$fs_scalar_code_table", "$fs_scalar_signature")
                    };
                    let raw = format!(
                        "i32.const {code_idx} return_call_indirect {tbl} (type {sig})"
                    );
                    list[i] = W::Identifier(raw);
                    i += 1;
                    continue;
                }
            }
            _ => {
                crate::late_cleanup::for_each_list(&list[i], |nested| {
                    rewrite_direct_calls_to_candidates(nested, targets, direct_renames);
                });
            }
        }
        i += 1;
    }
}

fn install_tier1_helpers(
    module: &mut WatModule,
    ctrl_addr: u32,
    threshold: u32,
    used_arities: [bool; 6],
) {
    // A watch-epoch rollback clears the heat cell. On the first call of
    // each sampling window, clear just the trailing branch counts so an old
    // direction cannot mask a reversal. Keep the dynamic call ICs intact.
    let cand_base = ctrl_addr + CTRL_CANDS_OFFSET;
    let ring_base = ctrl_addr + CTRL_HEADER_BYTES;
    crate::ecmascript::raw(
        module,
        "fs_tier2_bump",
        &[
            ("$cand", T::I32),
            ("$pbase", T::I32),
            ("$plens", T::I32),
            ("$cbase", T::I32),
            ("$branch_bytes", T::I32),
        ],
        None,
        &[
            ("$addr", T::I32),
            ("$next", T::I32),
            ("$w", T::I32),
            ("$slot", T::I32),
        ],
        &format!(
            "i32.const {cand_base} local.get $cand i32.const 3 i32.shl i32.add local.tee $addr
             local.get $addr i32.load i32.const 1 i32.add local.tee $next i32.store
             local.get $next i32.const 1 i32.eq
             if
               local.get $branch_bytes
               if
                 local.get $cbase local.get $plens i32.const 16 i32.shr_u i32.add
                 local.get $branch_bytes i32.sub i32.const 0 local.get $branch_bytes memory.fill
               end
             end
             local.get $next i32.const {threshold} i32.ge_u
             if
               local.get $addr i32.load offset=4 i32.eqz
               if
                 i32.const {ctrl_addr} i32.load local.tee $w
                 i32.const {ctrl_addr} i32.load offset=4 i32.sub
                 i32.const {RING_CAP} i32.lt_u
                 if
                   local.get $addr i32.const 1 i32.store offset=4
                   i32.const {ring_base}
                   local.get $w i32.const {RING_MASK} i32.and i32.const 4 i32.shl i32.add
                   local.tee $slot
                   local.get $cand i32.store
                   local.get $slot local.get $pbase i32.store offset=4
                   local.get $slot local.get $plens i32.store offset=8
                   local.get $slot local.get $cbase i32.store offset=12
                   i32.const {ctrl_addr} local.get $w i32.const 1 i32.add i32.store
                 end
               end
             end"
        ),
    );

    // 2. `$fs_t1_call_scalar{0..4}` and `$fs_t1_call_wide8` recording `[c0, c1]` linear-memory
    // call-IC cells while performing inline same-realm `PLAIN` scalar/wide table dispatch.
    let arg_names = ["$a0", "$a1", "$a2", "$a3", "$a4", "$a5", "$a6", "$a7"];
    let plain = crate::call_protocol::PLAIN;
    for (slot, used) in used_arities.into_iter().enumerate() {
        if !used {
            continue;
        }
        let arity: u8 = if slot == 5 { 8 } else { slot as u8 };
        let helper_bare = tier1_call_helper_name(arity).trim_start_matches('$');
        let fallback_fn = fallback_call_helper_name(arity);
        let mut params = vec![("$func", T::Anyref), ("$this", T::Anyref)];
        let arg_slots = arity as usize;
        params.extend(arg_names[..arg_slots].iter().map(|&n| (n, T::Anyref)));
        if arity >= 4 {
            params.push(("$count", T::I32));
            params.push(("$meta", T::Anyref));
        }
        params.push(("$cell", T::I32));

        let actuals: String = arg_names[..arg_slots]
            .iter()
            .map(|n| format!("local.get {n} "))
            .collect();
        let (table_args, table_name, sig_name, fallback_tail) = if arity <= 3 {
            let padding = "ref.null any ".repeat(4 - arg_slots);
            (
                format!("{actuals}{padding}i32.const {arity} ref.null any"),
                "$fs_scalar_code_table",
                "$fs_scalar_signature",
                format!("{actuals}return_call {fallback_fn}"),
            )
        } else if arity == 4 {
            (
                format!("{actuals}local.get $count local.get $meta"),
                "$fs_scalar_code_table",
                "$fs_scalar_signature",
                format!("{actuals}local.get $count local.get $meta return_call {fallback_fn}"),
            )
        } else {
            (
                format!("{actuals}local.get $count local.get $meta"),
                "$fs_wide_code_table",
                "$fs_wide_signature",
                format!("{actuals}local.get $count local.get $meta return_call {fallback_fn}"),
            )
        };

        let meta_guard = if arity >= 4 {
            "local.get $meta ref.is_null i32.eqz br_if $miss "
        } else {
            ""
        };

        let slow_bare = if arity >= 4 {
            let slow_name = if arity == 4 {
                "fs_t1_ic_scalar4"
            } else {
                "fs_t1_ic_wide8"
            };
            // Tiny 6-op Cranelift-inlinable fast-bypass frontend for stack-spilling
            // 4-arg (9-param) and 5..8-arg (13-param) calls: once `[$cell] == -1`
            // (non-`PLAIN` / builtin / `arguments` callee such as `Preact.h` or
            // `Array.prototype.map`), the caller branches directly to `{fallback_fn}`
            // without a second stack-frame spill/copy!
            crate::ecmascript::raw(
                module,
                helper_bare,
                &params,
                Some(T::Anyref),
                &[],
                &format!(
                    "local.get $cell i32.load i32.const 0 i32.lt_s
                     if
                       local.get $func local.get $this {fallback_tail}
                     end
                     local.get $func local.get $this {actuals}local.get $count local.get $meta local.get $cell
                     return_call ${slow_name}"
                ),
            );
            slow_name
        } else {
            helper_bare
        };

        crate::ecmascript::raw(
            module,
            slow_bare,
            &params,
            Some(T::Anyref),
            &[
                ("$f", T::r#ref("$Function")),
                ("$code", T::I32),
                ("$flags", T::I32),
                ("$tag", T::I32),
                ("$w0", T::I32),
                ("$w1", T::I32),
            ],
            &format!(
                "block $miss
                   {meta_guard}(block $typed (result (ref $Function))
                     local.get $func br_on_cast $typed anyref (ref $Function) drop br $miss)
                   local.tee $f struct.get $Function $strict global.get $fs_realm_tag i32.xor
                   local.tee $flags i32.const {CALL_PROPS_MASK} i32.and i32.const {plain} i32.ne br_if $miss
                   local.get $flags global.get $global_strict_mode i32.xor
                   i32.const {CALL_FLIP_BITS} i32.and i32.const 1 i32.eq br_if $miss
                   local.get $f struct.get $Function $func local.tee $code
                   i32.const 1 i32.add local.set $tag
                   local.get $cell i32.load local.tee $w0
                   local.get $tag i32.ne
                   if
                     local.get $w0 i32.eqz
                     if
                       local.get $cell local.get $tag i32.store
                     else
                       local.get $w0 i32.const 0 i32.gt_s
                       if
                         local.get $cell i32.load offset=4 local.tee $w1
                         local.get $tag i32.ne
                         if
                           local.get $w1 i32.eqz
                           if
                             local.get $cell local.get $tag i32.store offset=4
                           else
                             local.get $cell i32.const -1 i32.store
                           end
                         end
                       end
                     end
                   end
                   local.get $f struct.get $Function $scope
                   local.get $this ref.is_null local.get $f struct.get $Function $builtin i32.const 0 i32.lt_s i32.or
                   if (result anyref) local.get $f struct.get $Function $this else local.get $this end
                   {table_args}
                   local.get $code global.set $fs_scalar_code
                   local.get $code return_call_indirect {table_name} (type {sig_name})
                 end
                 local.get $cell i32.load i32.const 0 i32.ge_s
                 if
                   local.get $cell i32.const -1 i32.store
                 end
                 local.get $func local.get $this {fallback_tail}"
            ),
        );
    }
}

fn body_has_slot_ops(list: &[W]) -> bool {
    for insn in list {
        if matches!(
            insn,
            W::LocalGetSlot(_) | W::LocalSetSlot(_) | W::LocalTeeSlot(_)
        ) {
            return true;
        }
        let mut found = false;
        crate::late_cleanup::for_each_list(insn, |nested| {
            if !found && body_has_slot_ops(nested) {
                found = true;
            }
        });
        if found {
            return true;
        }
    }
    false
}

fn select_candidates(
    module: &WatModule,
    table_base: usize,
    allowed_base_names: Option<&BTreeSet<String>>,
) -> Vec<ScannedCandidate> {
    if module.unit_data_base.is_some() || module.unit_table_base.is_some() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut seen_codes = HashSet::new();

    for (table_key, expected_params, is_wide) in [
        ("$fs_scalar_code_table", 8usize, false),
        ("$fs_wide_code_table", 12usize, true),
    ] {
        let Some(tbl) = module.function_tables.get(NameText::new(table_key)) else {
            continue;
        };
        for (rel_idx, entry_name) in tbl.functions.iter().enumerate() {
            let Ok(code_idx) = u32::try_from(table_base + rel_idx) else {
                continue;
            };
            if seen_codes.contains(&code_idx) {
                continue;
            }
            let bare = entry_name.trim_start_matches('$');
            if bare.is_empty()
                || bare == "fs_scalar_fallback"
                || bare == "fs_wide_fallback"
                || bare == "fs_wide_narrow"
                || !bare.starts_with("fs_scalar_body_")
            {
                continue;
            }
            if module.is_frozen(bare) {
                continue;
            }
            if let Some(allowed) = allowed_base_names {
                let origin = bare.strip_prefix("fs_scalar_body_").unwrap_or(bare);
                if !allowed.contains(origin) && !allowed.contains(&format!("${origin}")) {
                    continue;
                }
            }
            let Some(func) = module.get_function_exact(bare) else {
                continue;
            };
            if func.params.len() != expected_params || func.results.len() != 1 {
                continue;
            }
            let body = func.body.borrow();
            let insn_count = tarnik_ast::instruction_count(&body);
            if !(16..=20_000).contains(&insn_count) {
                continue;
            }
            let mut prop_sites = Vec::new();
            let mut call_count = 0usize;
            let mut unsupported = false;
            scan_body_sites(&body, &mut prop_sites, &mut call_count, &mut unsupported);
            if unsupported || prop_sites.len() + call_count < 2 {
                continue;
            }
            prop_sites.sort_unstable_by_key(|&(addr, _)| addr);
            prop_sites.dedup_by_key(|(addr, _)| *addr);
            let (prop_base, prop_bytes) = if let (Some(&(first, _)), Some(&(last, _))) =
                (prop_sites.first(), prop_sites.last())
            {
                let span = last.saturating_sub(first).saturating_add(32);
                if span > 32_768 {
                    continue;
                }
                (first, span as u16)
            } else {
                (0, 0)
            };
            seen_codes.insert(code_idx);
            found.push(ScannedCandidate {
                code_idx,
                is_wide,
                func_name: bare.to_owned(),
                insn_count,
                prop_sites,
                prop_base,
                prop_bytes,
                call_count,
                branch_count: branch_profile::site_count(&body),
            });
        }
    }
    if found.len() > MAX_TIER2_CANDIDATES {
        found.sort_by_key(|c| std::cmp::Reverse(c.prop_sites.len() * 2 + c.call_count * 3));
        found.truncate(MAX_TIER2_CANDIDATES);
    }
    found.sort_by_key(|c| c.code_idx);
    found
}

fn collect_small_callees(
    module: &WatModule,
    table_base: usize,
    candidate_codes: &HashSet<u32>,
    is_plain_candidate: impl Fn(&WatFunction) -> bool,
) -> BTreeMap<i32, SmallCalleeTemplate> {
    let mut map = BTreeMap::new();
    for (table_key, expected_params, is_wide) in [
        ("$fs_scalar_code_table", 8usize, false),
        ("$fs_wide_code_table", 12usize, true),
    ] {
        let Some(tbl) = module.function_tables.get(NameText::new(table_key)) else {
            continue;
        };
        for (rel_idx, entry_name) in tbl.functions.iter().enumerate() {
            if map.len() >= 64 {
                return map;
            }
            let Ok(code_u32) = u32::try_from(table_base + rel_idx) else {
                continue;
            };
            if candidate_codes.contains(&code_u32) || map.contains_key(&(code_u32 as i32)) {
                continue;
            }
            let bare = entry_name.trim_start_matches('$');
            if bare.is_empty()
                || bare == "fs_scalar_fallback"
                || bare == "fs_wide_fallback"
                || bare == "fs_wide_narrow"
                || !bare.starts_with("fs_scalar_body_")
                || module.is_frozen(bare)
            {
                continue;
            }
            let Some(func) = module.get_function_exact(bare) else {
                continue;
            };
            if func.params.len() != expected_params
                || func.results.len() != 1
                || !is_plain_candidate(func)
            {
                continue;
            }
            let borrowed_body = func.body.borrow();
            let insns = tarnik_ast::instruction_count(&borrowed_body);
            if !(1..=80).contains(&insns) || body_has_slot_ops(&borrowed_body) {
                continue;
            }
            let cloned_list = tarnik_ast::deep_clone_instructions(&borrowed_body);
            map.insert(
                code_u32 as i32,
                SmallCalleeTemplate {
                    code_idx: code_u32 as i32,
                    is_wide,
                    name: bare.to_owned(),
                    params: func.params.clone(),
                    results: func.results.clone(),
                    locals: func
                        .locals
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                    body: CompactInstructions::from_list(cloned_list),
                },
            );
        }
    }
    map
}

fn is_self_contained_helper(bare: &str) -> bool {
    matches!(
        bare,
        "fs_local_call_enter"
            | "fs_local_call_leave"
            | "fs_unit_read_at"
            | "fs_unit_method_at"
            | "fs_unit_array_method_at"
            | "fs_unit_string_method_at"
            | "fs_unit_split_at"
            | "fs_unit_store_at"
            | "fs_unit_store_other_shape"
            | "fs_unit_length_read_at"
            | "fs_unit_length_split_at"
            | "fs_unit_callback0"
            | "fs_unit_callback1"
            | "fs_unit_callback2"
            | "fs_unit_callback3"
    )
}

fn compute_unit_uid(
    is_whole: bool,
    scope_tag: &str,
    table_base: usize,
    ctrl_addr: u32,
    cands: &[ScannedCandidate],
    small_callees: &BTreeMap<i32, SmallCalleeTemplate>,
) -> u64 {
    let mut h = Sha256::new();
    h.update(b"offscript-tier2-unit-uid-v3\0");
    h.update([u8::from(is_whole)]);
    h.update(scope_tag.as_bytes());
    h.update((table_base as u64).to_le_bytes());
    h.update(ctrl_addr.to_le_bytes());
    for c in cands {
        h.update(c.code_idx.to_le_bytes());
        h.update([u8::from(c.is_wide)]);
        h.update((c.func_name.len() as u32).to_le_bytes());
        h.update(c.func_name.as_bytes());
        h.update((c.insn_count as u32).to_le_bytes());
        h.update(c.prop_base.to_le_bytes());
        h.update(c.prop_bytes.to_le_bytes());
        h.update((c.call_count as u32).to_le_bytes());
        h.update((c.branch_count as u32).to_le_bytes());
    }
    h.update([0xff]);
    for (&code, sc) in small_callees {
        h.update(code.to_le_bytes());
        h.update([u8::from(sc.is_wide)]);
        h.update((sc.name.len() as u32).to_le_bytes());
        h.update(sc.name.as_bytes());
    }
    let digest = h.finalize();
    let raw = u64::from_le_bytes(digest[..8].try_into().unwrap());
    if raw == 0 { 1 } else { raw }
}

// Both transports already copy a bounded call window when a candidate gets
// hot. Append the counter pairs there so sampling needs no extra host calls,
// ring entries or pointers. No counters are retained by a compiled artifact.
fn instrument_candidate(
    func: &mut WatFunction,
    sc: &ScannedCandidate,
    cand_idx: u32,
    ctrl_addr: u32,
    threshold: u32,
    next_addr: &mut u32,
    used_arities: &mut [bool; 6],
) -> Result<(u16, Vec<CallSiteMeta>)> {
    let base = *next_addr;
    let branch_base = base + sc.call_count as u32 * 8;
    if sc.branch_count != 0 {
        let count = branch_profile::instrument(func, branch_base);
        ensure!(count == sc.branch_count, "inconsistent Tier-2 branch count");
    }
    let mut sites = Vec::with_capacity(sc.call_count);
    rewrite_tier1_dynamic_calls(
        &mut func.body.borrow_mut(),
        next_addr,
        &mut sites,
        used_arities,
    );
    ensure!(*next_addr == branch_base, "inconsistent Tier-2 call count");
    *next_addr += sc.branch_count as u32 * 8;
    let bytes = u16::try_from(*next_addr - base)?;
    let packed_lens = i32::from(sc.prop_bytes) | (i32::from(bytes) << 16);
    let heat_addr = ctrl_addr + CTRL_CANDS_OFFSET + cand_idx * 8;
    let mut prologue = branch_profile::heat_check(func, heat_addr, threshold);
    prologue.push(W::r#if(
        vec![
            W::I32Const(cand_idx as i32),
            W::I32Const(sc.prop_base as i32),
            W::I32Const(packed_lens),
            W::I32Const(base as i32),
            W::I32Const((sc.branch_count * 8) as i32),
            W::call("$fs_tier2_bump"),
        ],
        None,
    ));
    func.prepend_instructions(prologue);
    Ok((bytes, sites))
}

fn branch_directions(window: &[u8], bytes: u16, calls: usize) -> [i8; branch_profile::MAX_SITES] {
    let mut directions = [0; branch_profile::MAX_SITES];
    let end = usize::from(bytes);
    let Some(branches) = window.get(calls.saturating_mul(8)..end) else {
        return directions;
    };
    for (bias, cell) in directions.iter_mut().zip(branches.chunks_exact(8)) {
        let yes = u64::from(u32::from_le_bytes(cell[..4].try_into().unwrap()));
        let no = u64::from(u32::from_le_bytes(cell[4..].try_into().unwrap()));
        let total = yes + no;
        // Sparse or mixed feedback is less useful than leaving the layout alone.
        if total >= 16 && yes.min(no) * 20 <= total {
            *bias = if yes > no { 1 } else { -1 };
        }
    }
    directions
}

/// Instrument a split/dynamic unit (`src/units.rs`: `finish_unit` and `compile_dynamic_unit`).
/// Returns the updated `sites_end` linear-memory offset past the zero-initialized Tier-2 block.
pub(crate) fn instrument_split_unit(
    module: &mut WatModule,
    manifest: &crate::units::Manifest,
    baseline_globals: &HashSet<String>,
    table_base: usize,
    sites_end: usize,
    frame_sites: &HashMap<&str, ((u64, u32), u32)>,
) -> Result<usize> {
    if !enabled() {
        return Ok(sites_end);
    }
    let mut scanned = select_candidates(module, table_base, None);
    filter_admissible_split_candidates(module, manifest, &mut scanned);
    let candidate_codes: HashSet<u32> = scanned.iter().map(|c| c.code_idx).collect();
    let small_callees = collect_small_callees(module, table_base, &candidate_codes, |_| true);
    if scanned.is_empty() && small_callees.is_empty() {
        return Ok(sites_end);
    }

    let ctrl_addr_usize = (sites_end.checked_add(7).context("tier2 align overflow")?) & !7;
    let ctrl_addr = u32::try_from(ctrl_addr_usize).context("tier2 ctrl_addr overflow")?;
    let total_cells: usize = scanned.iter().map(|c| c.call_count + c.branch_count).sum();
    let block_bytes = CTRL_CANDS_OFFSET as usize + (scanned.len() + total_cells) * 8;
    let new_sites_end = ctrl_addr_usize
        .checked_add(block_bytes)
        .context("tier2 sites_end overflow")?;
    let _ = i32::try_from(new_sites_end).context("tier2 linear memory > 2 GiB")?;

    let unit_uid = compute_unit_uid(
        false,
        &manifest.id,
        table_base,
        ctrl_addr,
        &scanned,
        &small_callees,
    );
    let sibling_candidates: BTreeMap<String, (i32, bool)> = scanned
        .iter()
        .map(|c| (format!("${}", c.func_name), (c.code_idx as i32, c.is_wide)))
        .collect();

    // Snapshot candidate templates BEFORE Tier-1 injects heat prologues or call wrappers,
    // and collect all referenced identifiers so unit-private items get `"offscript.tier2.*"` exports.
    let mut all_named = crate::units::FunctionNames::default();
    let mut all_func_refs = crate::units::FunctionNames::default();
    for small in small_callees.values() {
        let mut tmp_fn = WatFunction::new(small.name.clone());
        tmp_fn.params = small.params.clone();
        tmp_fn.results = small.results.clone();
        for (ln, lty) in &small.locals {
            tmp_fn.add_local_exact(ln.clone(), lty.clone());
        }
        tmp_fn.set_body(small.body.clone().into_list());
        crate::units::function_names(&tmp_fn, &mut all_named);
        crate::units::function_references(&tmp_fn.body.borrow(), &mut all_func_refs);
    }

    let mut next_call_addr = ctrl_addr + CTRL_CANDS_OFFSET + (scanned.len() as u32) * 8;
    let mut used_arities = [false; 6];
    let mut templates = Vec::with_capacity(scanned.len());
    let threshold = heat_threshold();

    for (cand_ordinal, sc) in scanned.iter().enumerate() {
        let cand_idx = cand_ordinal as u32;
        let (params, results, locals, snapshot_body) = {
            let func = module
                .get_function_exact(&sc.func_name)
                .context("tier2 candidate disappeared")?;
            crate::units::function_names(func, &mut all_named);
            crate::units::function_references(&func.body.borrow(), &mut all_func_refs);
            let cloned_body = tarnik_ast::deep_clone_instructions(&func.body.borrow());
            (
                func.params.clone(),
                func.results.clone(),
                func.locals
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<Vec<_>>(),
                CompactInstructions::from_list(cloned_body),
            )
        };

        let call_base = next_call_addr;
        {
            let func = module.get_function_mut(&sc.func_name).unwrap();
            let (call_bytes, call_sites) = instrument_candidate(
                func,
                sc,
                cand_idx,
                ctrl_addr,
                threshold,
                &mut next_call_addr,
                &mut used_arities,
            )?;

            let frame_site = crate::wasm_names::derived_base(&sc.func_name)
                .and_then(|base| frame_sites.get_key_value(base))
                .map(|(&k, &v)| (k.to_owned(), v));

            templates.push(Tier2CandidateTemplate {
                cand_idx,
                code_idx: sc.code_idx,
                is_wide: sc.is_wide,
                func_name: sc.func_name.clone(),
                params,
                results,
                locals,
                body: snapshot_body,
                prop_base: sc.prop_base,
                prop_bytes: sc.prop_bytes,
                prop_sites: sc.prop_sites.clone(),
                call_base,
                call_bytes,
                call_sites,
                frame_site,
            });
        }
    }

    if !scanned.is_empty() {
        // Rewrite intra-unit direct calls to Tier-2 candidates (including Tier-1 self-recursion!)
        // to go through `$fs_scalar_code_table` / `$fs_wide_code_table`, so table swaps take effect immediately.
        for func in module.functions_mut() {
            rewrite_direct_calls_to_candidates(
                &mut func.body.borrow_mut(),
                &sibling_candidates,
                None,
            );
        }

        install_tier1_helpers(module, ctrl_addr, threshold, used_arities);
    }

    // Export control block globals (`offscript.tier2.ctrl`, `offscript.tier2.uid`).
    module.globals.insert(
        "$fs_tier2_ctrl".into(),
        Global {
            name: "$fs_tier2_ctrl".into(),
            ty: T::I32,
            init: vec![W::I32Const(ctrl_addr as i32)],
            mutable: false,
        },
    );
    module.globals.insert(
        "$fs_tier2_uid".into(),
        Global {
            name: "$fs_tier2_uid".into(),
            ty: T::I64,
            init: vec![W::I64Const(unit_uid as i64)],
            mutable: false,
        },
    );
    module.add_export(CTRL_EXPORT, "global", "$fs_tier2_ctrl");
    module.add_export(UID_EXPORT, "global", "$fs_tier2_uid");

    // Collect runtime vs unit-owned imports needed by Tier-2 compilations of this unit.
    let mut runtime_functions = BTreeMap::new();
    let mut runtime_globals = BTreeMap::new();
    let mut owner_functions = BTreeMap::new();
    let mut owner_globals = BTreeMap::new();

    // Always include Tier-2 specialization fallback helpers & globals from runtime
    // (including the runtime miss continuations called by unit-local IC leaves).
    for helper in [
        "$fs_read_named_property_at",
        "$fs_read_compact_miss",
        "$fs_read_method_at",
        "$fs_property_split_at",
        "$set_property_value_at",
        "$fs_set_property_add_at",
        "$set_property_value_miss",
        "$fs_length_read_at",
        "$fs_length_split_at",
        "$fs_call_scalar0",
        "$fs_call_scalar1",
        "$fs_call_scalar2",
        "$fs_call_scalar3",
        "$fs_call_scalar",
        "$fs_call_wide8",
    ] {
        all_func_refs.insert(helper.to_owned());
        all_named.insert(helper.to_owned());
    }
    for gname in [
        "$fs_watch_epoch",
        "$fs_realm_tag",
        "$global_strict_mode",
        "$global_array_prototype",
        "$global_string_prototype",
        "$fs_scalar_code",
        "$fs_call_budget",
        "$fs_call_depth_exceeded_ref",
    ] {
        all_named.insert(gname.to_owned());
    }
    all_named.insert("$fs_scalar_code_table".to_owned());
    all_named.insert("$fs_wide_code_table".to_owned());

    for fname in &all_func_refs {
        let bare = fname.trim_start_matches('$');
        if is_self_contained_helper(bare) || sibling_candidates.contains_key(fname.as_str()) {
            continue;
        }
        if let Some(ent) = manifest.functions.get(fname) {
            runtime_functions.insert(fname.clone(), ent.import.to_owned());
        } else if let Some(imp) = module
            .get_function_exact(bare)
            .filter(|_| !module.is_frozen(bare))
            .map(crate::units::function_import)
        {
            let export_name = format!("{EXPORT_PREFIX}f.{bare}");
            module.add_export(export_name, "func", fname.clone());
            owner_functions.insert(fname.clone(), imp);
        }
    }

    for gname in &all_named {
        if let Some(ent) = manifest.globals.get(gname) {
            runtime_globals.insert(gname.clone(), ent.import.to_owned());
        } else if !baseline_globals.contains(gname.as_str())
            && let Some(gty) = module
                .globals
                .get(gname.as_str())
                .map(crate::units::global_type)
        {
            let bare = gname.trim_start_matches('$');
            let export_name = format!("{EXPORT_PREFIX}g.{bare}");
            module.add_export(export_name, "global", gname.clone());
            owner_globals.insert(gname.clone(), format!("(global {gname} {gty})"));
        }
    }

    let runtime_types_len = manifest.types.len();
    let mut types = manifest.types.clone();
    let rt_type_names: HashSet<&str> = manifest
        .types
        .iter()
        .flat_map(|(ns, _)| ns.iter().map(String::as_str))
        .collect();
    for def in &module.types {
        let ns = crate::units::type_names(def);
        if !ns.iter().any(|n| rt_type_names.contains(n.as_str())) {
            types.push((ns, crate::units::type_text(def)));
        }
    }

    let runtime_tables: BTreeMap<String, (usize, String)> = manifest
        .tables
        .iter()
        .map(|(n, t)| (n.clone(), (t.functions.len(), t.signature.clone())))
        .collect();

    let est_bytes = estimate_templates_bytes(&types, &templates, &small_callees);
    let unit_tpl = Arc::new(Tier2UnitTemplates {
        unit_uid,
        ctrl_addr,
        link: OwnerLinkKind::SplitUnit {
            runtime_namespace: manifest.namespace(),
            runtime_types_len,
            runtime_functions,
            runtime_globals,
            runtime_tables,
            runtime_tags: manifest.tags.clone(),
            non_collecting: manifest.non_collecting.clone(),
            host_functions: manifest.host_functions.clone(),
        },
        types,
        owner_functions,
        owner_globals,
        small_callees,
        sibling_candidates,
        candidates: templates,
        estimated_bytes: est_bytes,
    });

    global_telemetry()
        .instrumented_units
        .fetch_add(1, Ordering::Relaxed);
    global_telemetry()
        .instrumented_candidates
        .fetch_add(unit_tpl.candidates.len() as u64, Ordering::Relaxed);
    register_unit_templates(unit_tpl);

    Ok(new_sites_end)
}

/// Instrument a whole-program module (`src/backend.rs`: `Partition::Whole`).
/// Advances `module.data_offset` past the zero-initialized Tier-2 control block
/// and returns the registered `unit_uid` if any candidates were instrumented.
pub(crate) fn instrument_whole_module(
    module: &mut WatModule,
    translator: &jawsm::WasmTranslator,
) -> Result<Option<u64>> {
    if !enabled() {
        return Ok(None);
    }
    let program_set: BTreeSet<String> = translator
        .program_functions
        .map(|start| translator.translated_functions[start..].iter().cloned().collect())
        .unwrap_or_default();
    if program_set.is_empty() {
        return Ok(None);
    }

    let scanned = select_candidates(module, 0, Some(&program_set));
    if scanned.is_empty() {
        return Ok(None);
    }

    let ctrl_addr_usize = (module
        .data_offset
        .checked_add(7)
        .context("tier2 whole align overflow")?)
        & !7;
    let ctrl_addr = u32::try_from(ctrl_addr_usize).context("tier2 whole ctrl_addr overflow")?;
    let total_cells: usize = scanned.iter().map(|c| c.call_count + c.branch_count).sum();
    let block_bytes = CTRL_CANDS_OFFSET as usize + (scanned.len() + total_cells) * 8;
    module.data_offset = ctrl_addr_usize
        .checked_add(block_bytes)
        .context("tier2 whole data_offset overflow")?;
    crate::lookups::reserve_scratch(module)?;

    let scope_tag: String = module
        .exports
        .iter()
        .map(|(n, _, _)| n.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let candidate_codes: HashSet<u32> = scanned.iter().map(|c| c.code_idx).collect();
    let sibling_candidates: BTreeMap<String, (i32, bool)> = scanned
        .iter()
        .map(|c| (format!("${}", c.func_name), (c.code_idx as i32, c.is_wide)))
        .collect();
    let small_callees = collect_small_callees(module, 0, &candidate_codes, |f| {
        let origin = f.name.strip_prefix("fs_scalar_body_").unwrap_or(&f.name);
        program_set.contains(origin)
    });
    let unit_uid = compute_unit_uid(true, &scope_tag, 0, ctrl_addr, &scanned, &small_callees);

    let frame_sites = translator.source_table.frame_sites();
    let mut all_named = crate::units::FunctionNames::default();
    let mut all_func_refs = crate::units::FunctionNames::default();

    for small in small_callees.values() {
        let mut tmp_fn = WatFunction::new(small.name.clone());
        tmp_fn.params = small.params.clone();
        tmp_fn.results = small.results.clone();
        for (ln, lty) in &small.locals {
            tmp_fn.add_local_exact(ln.clone(), lty.clone());
        }
        tmp_fn.set_body(small.body.clone().into_list());
        crate::units::function_names(&tmp_fn, &mut all_named);
        crate::units::function_references(&tmp_fn.body.borrow(), &mut all_func_refs);
    }

    let mut next_call_addr = ctrl_addr + CTRL_CANDS_OFFSET + (scanned.len() as u32) * 8;
    let mut used_arities = [false; 6];
    let mut templates = Vec::with_capacity(scanned.len());
    let threshold = heat_threshold();

    for (cand_ordinal, sc) in scanned.iter().enumerate() {
        let cand_idx = cand_ordinal as u32;
        let (params, results, locals, snapshot_body) = {
            let func = module
                .get_function_exact(&sc.func_name)
                .context("tier2 whole candidate disappeared")?;
            crate::units::function_names(func, &mut all_named);
            crate::units::function_references(&func.body.borrow(), &mut all_func_refs);
            let cloned_body = tarnik_ast::deep_clone_instructions(&func.body.borrow());
            (
                func.params.clone(),
                func.results.clone(),
                func.locals
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<Vec<_>>(),
                CompactInstructions::from_list(cloned_body),
            )
        };

        let call_base = next_call_addr;
        {
            let func = module.get_function_mut(&sc.func_name).unwrap();
            let (call_bytes, call_sites) = instrument_candidate(
                func,
                sc,
                cand_idx,
                ctrl_addr,
                threshold,
                &mut next_call_addr,
                &mut used_arities,
            )?;

            let frame_site = crate::wasm_names::derived_base(&sc.func_name)
                .and_then(|base| frame_sites.get_key_value(base))
                .map(|(&k, &v)| (k.to_owned(), v));

            templates.push(Tier2CandidateTemplate {
                cand_idx,
                code_idx: sc.code_idx,
                is_wide: sc.is_wide,
                func_name: sc.func_name.clone(),
                params,
                results,
                locals,
                body: snapshot_body,
                prop_base: sc.prop_base,
                prop_bytes: sc.prop_bytes,
                prop_sites: sc.prop_sites.clone(),
                call_base,
                call_bytes,
                call_sites,
                frame_site,
            });
        }
    }

    for func in module.all_functions_mut() {
        rewrite_direct_calls_to_candidates(&mut func.body.borrow_mut(), &sibling_candidates, None);
    }

    install_tier1_helpers(module, ctrl_addr, threshold, used_arities);

    module.globals.insert(
        "$fs_tier2_ctrl".into(),
        Global {
            name: "$fs_tier2_ctrl".into(),
            ty: T::I32,
            init: vec![W::I32Const(ctrl_addr as i32)],
            mutable: false,
        },
    );
    module.globals.insert(
        "$fs_tier2_uid".into(),
        Global {
            name: "$fs_tier2_uid".into(),
            ty: T::I64,
            init: vec![W::I64Const(unit_uid as i64)],
            mutable: false,
        },
    );
    module.add_export(CTRL_EXPORT, "global", "$fs_tier2_ctrl");
    module.add_export(UID_EXPORT, "global", "$fs_tier2_uid");

    // If this whole module is a userspace HTTP server (`offscript.http.dispatch`),
    // attach a 1-load turn-end poll hook so `Store<Host>` upgrades functions at
    // empty-stack turn boundaries with zero edits to `src/http/*`.
    install_whole_http_turn_hook(module, ctrl_addr);

    for helper in [
        "$fs_read_named_property_at",
        "$fs_read_method_at",
        "$fs_property_split_at",
        "$set_property_value_at",
        "$fs_length_read_at",
        "$fs_length_split_at",
        "$fs_call_scalar0",
        "$fs_call_scalar1",
        "$fs_call_scalar2",
        "$fs_call_scalar3",
        "$fs_call_scalar",
        "$fs_call_wide8",
    ] {
        all_func_refs.insert(helper.to_owned());
        all_named.insert(helper.to_owned());
    }
    for gname in [
        "$fs_watch_epoch",
        "$fs_realm_tag",
        "$global_strict_mode",
        "$global_array_prototype",
        "$global_string_prototype",
        "$fs_scalar_code",
        "$fs_call_budget",
        "$fs_call_depth_exceeded_ref",
    ] {
        all_named.insert(gname.to_owned());
    }

    let mut owner_functions = BTreeMap::new();
    let mut owner_globals = BTreeMap::new();
    let existing_exports: HashSet<String> =
        module.exports.iter().map(|(n, _, _)| n.clone()).collect();

    for fname in &all_func_refs {
        let bare = fname.trim_start_matches('$');
        if is_self_contained_helper(bare) || sibling_candidates.contains_key(fname.as_str()) {
            continue;
        }
        if let Some(imp) = module.get_function(bare).map(crate::units::function_import) {
            let export_name = format!("{EXPORT_PREFIX}f.{bare}");
            if !existing_exports.contains(&export_name) {
                module.add_export(export_name, "func", fname.clone());
            }
            owner_functions.insert(fname.clone(), imp);
        } else {
            let mut found_imp = None;
            for (_, _, ty) in &module.imports {
                if let T::Func {
                    name: Some(imp_name),
                    signature,
                } = ty
                    && imp_name.as_str() == fname.as_str()
                {
                    let mut imp = format!("(func {imp_name}");
                    for (_, pty) in &signature.params {
                        let _ = write!(imp, " (param {pty})");
                    }
                    if let Some(rty) = &signature.result {
                        let _ = write!(imp, " (result {rty})");
                    }
                    imp.push(')');
                    found_imp = Some(imp);
                    break;
                }
            }
            if let Some(imp) = found_imp {
                let export_name = format!("{EXPORT_PREFIX}f.{bare}");
                if !existing_exports.contains(&export_name) {
                    module.add_export(export_name, "func", fname.clone());
                }
                owner_functions.insert(fname.clone(), imp);
            }
        }
    }

    for gname in &all_named {
        if let Some(g) = module.globals.get(gname.as_str()).cloned() {
            let bare = gname.trim_start_matches('$');
            let export_name = format!("{EXPORT_PREFIX}g.{bare}");
            if !existing_exports.contains(&export_name) {
                module.add_export(export_name, "global", gname.clone());
            }
            owner_globals.insert(
                gname.clone(),
                format!("(global {gname} {})", crate::units::global_type(&g)),
            );
        }
    }
    // Also export `"global/fs_watch_epoch"` if present so the Ring-0 guest can read it uniformly.
    if module.globals.contains_key("$fs_watch_epoch")
        && !existing_exports.contains("global/fs_watch_epoch")
    {
        module.add_export("global/fs_watch_epoch", "global", "$fs_watch_epoch");
    }

    let mut tables = BTreeMap::new();
    let mut pending_exports: Vec<(String, &'static str, String)> = Vec::new();
    for (tname, tbl) in &module.function_tables {
        let export_name = format!("table/{}", tname.trim_start_matches('$'));
        if !existing_exports.contains(&export_name) {
            pending_exports.push((export_name, "table", tname.to_string()));
        }
        tables.insert(
            tname.to_string(),
            (tbl.functions.len(), tbl.signature.to_string()),
        );
    }

    let mut tags = BTreeMap::new();
    for (tag_name, tag_ty) in &module.tags {
        let export_name = format!("tag/{}", tag_name.trim_start_matches('$'));
        if !existing_exports.contains(&export_name) {
            pending_exports.push((export_name, "tag", tag_name.to_string()));
        }
        tags.insert(tag_name.to_string(), tag_ty.to_string());
    }
    for (exp, kind, target) in pending_exports {
        module.add_export(exp, kind, target);
    }

    if !existing_exports.contains("memory") {
        module.add_export("memory", "memory", "$memory");
    }

    let types: Vec<(Vec<String>, String)> = module
        .types
        .iter()
        .map(|def| (crate::units::type_names(def), crate::units::type_text(def)))
        .collect();

    let est_bytes = estimate_templates_bytes(&types, &templates, &small_callees);
    let unit_tpl = Arc::new(Tier2UnitTemplates {
        unit_uid,
        ctrl_addr,
        link: OwnerLinkKind::WholeModule { tables, tags },
        types,
        owner_functions,
        owner_globals,
        small_callees,
        sibling_candidates,
        candidates: templates,
        estimated_bytes: est_bytes,
    });

    global_telemetry()
        .instrumented_units
        .fetch_add(1, Ordering::Relaxed);
    global_telemetry()
        .instrumented_candidates
        .fetch_add(unit_tpl.candidates.len() as u64, Ordering::Relaxed);
    register_unit_templates(unit_tpl);
    LAST_WHOLE_UID.store(unit_uid, Ordering::Release);

    Ok(Some(unit_uid))
}

fn install_whole_http_turn_hook(module: &mut WatModule, ctrl_addr: u32) {
    let targets: Vec<String> = module
        .exports
        .iter()
        .filter(|(exp, kind, _)| {
            kind == "func"
                && matches!(
                    exp.as_str(),
                    "offscript.http.dispatch" | "offscript.http.dispatch_ref"
                )
        })
        .map(|(_, _, target)| target.trim_start_matches('$').to_owned())
        .collect();
    if targets.is_empty() {
        return;
    }

    module.add_type(
        "$fs_tier2_hook_ty",
        T::Func {
            name: None,
            signature: Box::new(Signature {
                params: Vec::new(),
                result: None,
            }),
        },
    );
    let hook_ref_ty = T::Ref("$fs_tier2_hook_ty".into(), Nullable::True);
    module.globals.insert(
        "$fs_tier2_hook".into(),
        Global {
            name: "$fs_tier2_hook".into(),
            ty: hook_ref_ty.clone(),
            init: vec![W::ref_null(hook_ref_ty)],
            mutable: true,
        },
    );
    module.add_export(HOOK_EXPORT, "global", "$fs_tier2_hook");

    crate::ecmascript::raw(
        module,
        "fs_tier2_turn_check",
        &[],
        None,
        &[],
        &format!(
            "i32.const {ctrl_addr} i32.load
             i32.const {ctrl_addr} i32.load offset=4 i32.ne
             i32.const {ctrl_addr} i32.load offset=8 i32.or
             if
               global.get $fs_tier2_hook ref.is_null i32.eqz
               if
                 global.get $fs_tier2_hook ref.as_non_null call_ref $fs_tier2_hook_ty
               end
             end"
        ),
    );

    for tname in targets {
        if let Some(f) = module.get_function_mut(&tname) {
            f.add_local_exact("$fs_t2_dispatch_ret", T::I32);
            let mut body = std::mem::take(&mut *f.body.borrow_mut());
            body = inject_before_i32_returns(body);
            body.extend([
                W::local_set("$fs_t2_dispatch_ret"),
                W::call("$fs_tier2_turn_check"),
                W::local_get("$fs_t2_dispatch_ret"),
            ]);
            f.set_body(body);
        }
    }
}

fn inject_before_i32_returns(list: Vec<W>) -> Vec<W> {
    let mut out = Vec::with_capacity(list.len() + 4);
    for mut insn in list {
        match &mut insn {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                let inner = std::mem::take(&mut *instructions.borrow_mut());
                *instructions.borrow_mut() = inject_before_i32_returns(inner);
            }
            W::If { then, r#else } => {
                let t = std::mem::take(&mut *then.borrow_mut());
                *then.borrow_mut() = inject_before_i32_returns(t);
                if let Some(e) = r#else {
                    let eb = std::mem::take(&mut *e.borrow_mut());
                    *e.borrow_mut() = inject_before_i32_returns(eb);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                let tb = std::mem::take(&mut *try_block.borrow_mut());
                *try_block.borrow_mut() = inject_before_i32_returns(tb);
                for (_, arm) in catches {
                    let ab = std::mem::take(&mut *arm.borrow_mut());
                    *arm.borrow_mut() = inject_before_i32_returns(ab);
                }
                if let Some(ca) = catch_all {
                    let cab = std::mem::take(&mut *ca.borrow_mut());
                    *ca.borrow_mut() = inject_before_i32_returns(cab);
                }
            }
            W::Return => {
                out.extend([
                    W::local_set("$fs_t2_dispatch_ret"),
                    W::call("$fs_tier2_turn_check"),
                    W::local_get("$fs_t2_dispatch_ret"),
                ]);
            }
            _ => {}
        }
        out.push(insn);
    }
    out
}

fn estimate_templates_bytes(
    types: &[(Vec<String>, String)],
    cands: &[Tier2CandidateTemplate],
    small: &BTreeMap<i32, SmallCalleeTemplate>,
) -> usize {
    let ty_bytes: usize = types.iter().map(|(_, t)| t.len() + 48).sum();
    let cand_bytes: usize = cands
        .iter()
        .map(|c| 512 + c.body.symbol_count() * 48 + c.prop_sites.len() * 16)
        .sum();
    let small_bytes: usize = small
        .values()
        .map(|s| 256 + s.body.symbol_count() * 48)
        .sum();
    ty_bytes + cand_bytes + small_bytes + 1024
}

// ---------------------------------------------------------------------------
// Tier-2 Store-Locked Wasm Codegen (`specialize_candidate`)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
struct CachedSlot {
    local: Option<Name>,
    shape_word: i32,
}

#[derive(Clone, Debug, Default)]
struct ReceiverCacheState {
    slots: [CachedSlot; 2],
    next_evict: usize,
}

impl ReceiverCacheState {
    fn find(&self, local: &Name, shape_word: i32) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| s.local.as_ref() == Some(local) && s.shape_word == shape_word)
    }

    fn has_any(&self) -> bool {
        self.slots.iter().any(|s| s.local.is_some())
    }

    fn invalidate_local(&mut self, local: &Name, out: &mut Vec<W>) {
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if slot.local.as_ref() == Some(local) {
                out.push(W::ref_null(T::ref_null("$PropertyValuesArray")));
                out.push(W::local_set(vals_local(idx)));
                slot.local = None;
                slot.shape_word = 0;
            }
        }
    }

    // A slow read may invoke a getter or proxy trap which changes any
    // receiver. Keep the fast path's cache, but make subsequent reads test
    // null on the miss path, even for a different receiver.
    fn clear_on_miss(&self) -> impl std::fmt::Display + '_ {
        std::fmt::from_fn(move |f| {
            for (idx, slot) in self.slots.iter().enumerate() {
                if slot.local.is_some() {
                    write!(f, "ref.null $PropertyValuesArray local.set {} ", vals_local(idx))?;
                }
            }
            Ok(())
        })
    }

    fn flush_all(&mut self, out: &mut Vec<W>) {
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if slot.local.is_some() {
                out.push(W::ref_null(T::ref_null("$PropertyValuesArray")));
                out.push(W::local_set(vals_local(idx)));
                slot.local = None;
                slot.shape_word = 0;
            }
        }
    }

    fn alloc_slot(&mut self, local: Name, shape_word: i32, out: &mut Vec<W>) -> usize {
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if slot.local.as_ref() == Some(&local) {
                slot.shape_word = shape_word;
                return idx;
            }
        }
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if slot.local.is_none() {
                slot.local = Some(local);
                slot.shape_word = shape_word;
                return idx;
            }
        }
        let idx = self.next_evict & 1;
        self.next_evict = (idx + 1) & 1;
        out.push(W::ref_null(T::ref_null("$PropertyValuesArray")));
        out.push(W::local_set(vals_local(idx)));
        self.slots[idx] = CachedSlot {
            local: Some(local),
            shape_word,
        };
        idx
    }
}

fn vals_local(slot: usize) -> &'static str {
    if slot == 0 {
        "$fs_t2_vals0"
    } else {
        "$fs_t2_vals1"
    }
}

fn list_has_effect_or_call(list: &[W]) -> bool {
    list.iter().any(insn_has_effect_or_call)
}

fn insn_has_effect_or_call(insn: &W) -> bool {
    match insn {
        W::Call(c) => !matches!(c.as_str(), "$fs_box_number" | "$new_number"),
        W::CallRef(_)
        | W::CallIndirect { .. }
        | W::ReturnCall(_)
        | W::Loop { .. }
        | W::Try { .. }
        | W::Throw(_)
        | W::ArraySet(_)
        | W::StructSet(_, _) => true,
        W::Identifier(raw) => {
            raw.contains("call")
                || raw.contains("array.set")
                || raw.contains("struct.set")
                || raw.contains("throw")
        }
        W::Block { instructions, .. } => list_has_effect_or_call(&instructions.borrow()),
        W::If { then, r#else } => {
            list_has_effect_or_call(&then.borrow())
                || r#else
                    .as_ref()
                    .is_some_and(|arm| list_has_effect_or_call(&arm.borrow()))
        }
        _ => false,
    }
}

fn list_ends_with_terminator(list: &[W]) -> bool {
    matches!(
        list.last(),
        Some(W::Return | W::ReturnCall(_) | W::Br(_) | W::Throw(_))
    )
}

/// Count how many specialized monomorphic sites on each local receiver appear in `list`
/// (within the same basic-block level) so we only cache `$PropertyValuesArray` into
/// `$fs_t2_vals0..1` for locals that are actually read multiple times!
fn count_repeated_local_receivers(
    list: &[W],
    prop_feedback: &BTreeMap<u32, SiteFeedback>,
    counts: &mut HashMap<Name, usize>,
) {
    for (idx, insn) in list.iter().enumerate() {
        match insn {
            W::Call(callee) => {
                if let Some(kind) = classify_prop_callee(callee)
                    && kind != PropSiteKind::StoreNamed
                    && idx >= 3
                    && let (Some(W::LocalGet(recv)), Some(W::I32Const(_)), Some(W::I32Const(site))) =
                        (list.get(idx - 3), list.get(idx - 2), list.get(idx - 1))
                    && let Some(SiteFeedback::OwnData { secondaries, .. }) =
                        prop_feedback.get(&(*site as u32))
                    && secondaries.is_empty()
                {
                    *counts.entry(recv.clone()).or_insert(0) += 1;
                }
            }
            W::Block {
                label,
                instructions,
                ..
            } => {
                if label.as_str() != "$fs_split_done" && label.as_str() != "$fs_store_done" {
                    count_repeated_local_receivers(&instructions.borrow(), prop_feedback, counts);
                }
            }
            W::Loop { instructions, .. } => {
                count_repeated_local_receivers(&instructions.borrow(), prop_feedback, counts);
            }
            W::If { then, r#else } => {
                count_repeated_local_receivers(&then.borrow(), prop_feedback, counts);
                if let Some(arm) = r#else {
                    count_repeated_local_receivers(&arm.borrow(), prop_feedback, counts);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                count_repeated_local_receivers(&try_block.borrow(), prop_feedback, counts);
                for (_, arm) in catches {
                    count_repeated_local_receivers(&arm.borrow(), prop_feedback, counts);
                }
                if let Some(arm) = catch_all {
                    count_repeated_local_receivers(&arm.borrow(), prop_feedback, counts);
                }
            }
            _ => {}
        }
    }
}

#[derive(Default, Clone, Copy)]
struct LocalHelperNeeds {
    budget: bool,
    length_read: bool,
    length_split: bool,
    unit_read: bool,
    unit_method: bool,
    unit_array_method: bool,
    unit_string_method: bool,
    unit_split: bool,
    unit_store: bool,
    unit_store_other: bool,
    unit_callbacks: [bool; 4],
}

impl LocalHelperNeeds {
    fn merge(&mut self, other: Self) {
        self.budget |= other.budget;
        self.length_read |= other.length_read;
        self.length_split |= other.length_split;
        self.unit_read |= other.unit_read;
        self.unit_method |= other.unit_method;
        self.unit_array_method |= other.unit_array_method;
        self.unit_string_method |= other.unit_string_method;
        self.unit_split |= other.unit_split;
        self.unit_store |= other.unit_store;
        self.unit_store_other |= other.unit_store_other;
        for i in 0..4 {
            self.unit_callbacks[i] |= other.unit_callbacks[i];
        }
    }

    fn record_call(&mut self, callee: &mut Name, is_split_unit: bool) {
        match callee.as_str() {
            "$fs_t1_call_scalar0" => *callee = "$fs_call_scalar0".into(),
            "$fs_t1_call_scalar1" => *callee = "$fs_call_scalar1".into(),
            "$fs_t1_call_scalar2" => *callee = "$fs_call_scalar2".into(),
            "$fs_t1_call_scalar3" => *callee = "$fs_call_scalar3".into(),
            "$fs_t1_call_scalar4" => *callee = "$fs_call_scalar".into(),
            "$fs_t1_call_wide8" => *callee = "$fs_call_wide8".into(),
            "$fs_unit_read_at" => {
                if is_split_unit {
                    self.unit_read = true;
                } else {
                    *callee = "$fs_read_named_property_at".into();
                }
            }
            "$fs_unit_method_at" => {
                if is_split_unit {
                    self.unit_method = true;
                } else {
                    *callee = "$fs_read_method_at".into();
                }
            }
            "$fs_unit_array_method_at" => {
                if is_split_unit {
                    self.unit_array_method = true;
                } else {
                    *callee = "$fs_read_method_at".into();
                }
            }
            "$fs_unit_string_method_at" => {
                if is_split_unit {
                    self.unit_string_method = true;
                } else {
                    *callee = "$fs_read_method_at".into();
                }
            }
            "$fs_unit_split_at" => {
                if is_split_unit {
                    self.unit_split = true;
                } else {
                    *callee = "$fs_property_split_at".into();
                }
            }
            "$fs_unit_store_at" => {
                if is_split_unit {
                    self.unit_store = true;
                } else {
                    *callee = "$set_property_value_at".into();
                }
            }
            "$fs_unit_store_other_shape" => {
                if is_split_unit {
                    self.unit_store_other = true;
                } else {
                    *callee = "$fs_set_property_add_at".into();
                }
            }
            "$fs_unit_callback0" => {
                if is_split_unit {
                    self.unit_callbacks[0] = true;
                } else {
                    *callee = "$fs_call_scalar0".into();
                }
            }
            "$fs_unit_callback1" => {
                if is_split_unit {
                    self.unit_callbacks[1] = true;
                } else {
                    *callee = "$fs_call_scalar1".into();
                }
            }
            "$fs_unit_callback2" => {
                if is_split_unit {
                    self.unit_callbacks[2] = true;
                } else {
                    *callee = "$fs_call_scalar2".into();
                }
            }
            "$fs_unit_callback3" => {
                if is_split_unit {
                    self.unit_callbacks[3] = true;
                } else {
                    *callee = "$fs_call_scalar3".into();
                }
            }
            "$fs_local_call_enter" | "$fs_local_call_leave" => {
                self.budget = true;
            }
            "$fs_unit_length_read_at" => {
                self.length_read = true;
            }
            "$fs_unit_length_split_at" => {
                self.length_split = true;
            }
            _ => {}
        }
    }
}

// The wide table may point to a vector fallback for a variadic function
// whose scalar entry only handles the first four arguments. A matching
// code index alone does not let a wide call bypass that adapter.
fn direct_call_compatible(arity: u8, target_is_wide: bool) -> bool {
    arity <= 4 || target_is_wide
}

struct Specializer<'a> {
    u_ord: usize,
    is_split_unit: bool,
    cand_idx: u32,
    batch_code_to_func: &'a HashMap<i32, (String, bool)>,
    all_small_callees: &'a HashMap<i32, (&'a Arc<Tier2UnitTemplates>, &'a SmallCalleeTemplate)>,
    feedback: &'a Tier2Feedback,
    call_feedback_map: HashMap<usize, &'a CallFeedbackEntry>,
    hot_receivers: HashSet<Name>,
    site_label_seq: u32,
    call_ordinal: usize,
    needs_t2_target: bool,
    needs_t2_obj: bool,
    needs_t2_holder: bool,
    needs_t2_shape: bool,
    needs_t2_val: bool,
    needs_t2_res_f: bool,
    needs_t2_vals: [bool; 2],
    local_helpers: LocalHelperNeeds,
    specialized_call_helpers: Vec<(String, u8, CallFeedbackEntry)>,
    cloned_callees: BTreeSet<i32>,
    stat_prop_sites: u64,
    stat_hoisted_reads: u64,
    stat_negative_reads: u64,
    stat_call_sites: u64,
}

impl<'a> Specializer<'a> {
    fn next_id(&mut self) -> u32 {
        let id = self.site_label_seq;
        self.site_label_seq += 1;
        id
    }

    fn rewrite_unit_helper_call(&mut self, callee: &mut Name) {
        self.local_helpers.record_call(callee, self.is_split_unit);
    }

    fn rewrite_list(&mut self, list: &mut Vec<W>, cache: &mut ReceiverCacheState) {
        let src = std::mem::take(list);
        let mut out: Vec<W> = Vec::with_capacity(src.len() + 16);
        let mut i = 0usize;

        while i < src.len() {
            // Check 4-instruction local-receiver property read:
            // `[LocalGet(recv), I32Const(name), I32Const(site), Call(read_fn)]`
            if i + 3 < src.len()
                && let W::LocalGet(ref recv_local) = src[i]
                && let W::I32Const(name_off) = src[i + 1]
                && let W::I32Const(site_i32) = src[i + 2]
                && let W::Call(ref callee) = src[i + 3]
                && let Some(kind) = classify_prop_callee(callee)
                && kind != PropSiteKind::StoreNamed
                && site_i32 > 0
                && let Some(fb) = self.feedback.prop_sites.get(&(site_i32 as u32))
            {
                let emitted = self.emit_read_site(
                    Some(recv_local.clone()),
                    name_off,
                    site_i32,
                    kind,
                    fb,
                    cache,
                    &mut out,
                );
                out.extend(emitted);
                i += 4;
                continue;
            }

            // Check 3-instruction stack-receiver property read:
            // `[I32Const(name), I32Const(site), Call(read_fn)]`
            if i + 2 < src.len()
                && let W::I32Const(name_off) = src[i]
                && let W::I32Const(site_i32) = src[i + 1]
                && let W::Call(ref callee) = src[i + 2]
                && let Some(kind) = classify_prop_callee(callee)
                && kind != PropSiteKind::StoreNamed
                && site_i32 > 0
                && let Some(fb) = self.feedback.prop_sites.get(&(site_i32 as u32))
            {
                let emitted =
                    self.emit_read_site(None, name_off, site_i32, kind, fb, cache, &mut out);
                out.extend(emitted);
                i += 3;
                continue;
            }

            // Check 2-instruction property store tail:
            // `[..., I32Const(site), Call("$set_property_value_at" | "$fs_unit_store_at")]`
            if i + 1 < src.len()
                && let W::I32Const(site_i32) = src[i]
                && let W::Call(ref callee) = src[i + 1]
                && classify_prop_callee(callee) == Some(PropSiteKind::StoreNamed)
                && site_i32 > 0
                && let Some(SiteFeedback::OwnData { primary, .. }) =
                    self.feedback.prop_sites.get(&(site_i32 as u32))
            {
                // A property store could alias a cached receiver; flush cached `$t2_vals` first.
                cache.flush_all(&mut out);
                out.push(self.emit_store_site(site_i32, *primary));
                i += 2;
                continue;
            }

            let insn = src[i].clone();
            i += 1;

            match insn {
                W::LocalSet(ref l) | W::LocalTee(ref l) => {
                    cache.invalidate_local(l, &mut out);
                    out.push(insn);
                }
                W::Block {
                    label,
                    signature,
                    instructions,
                } => {
                    if label.as_str() == "$fs_split_done" || label.as_str() == "$fs_store_done" {
                        // Still normalize any unit-local fallback calls inside already-inlined blocks.
                        self.normalize_helpers_only(&mut instructions.borrow_mut());
                        out.push(W::Block {
                            label,
                            signature,
                            instructions,
                        });
                        continue;
                    }
                    let has_effect = list_has_effect_or_call(&instructions.borrow());
                    self.rewrite_list(&mut instructions.borrow_mut(), cache);
                    if has_effect && cache.has_any() {
                        let mut body = instructions.borrow_mut();
                        if !list_ends_with_terminator(&body) {
                            cache.flush_all(&mut body);
                        } else {
                            *cache = ReceiverCacheState::default();
                        }
                    }
                    out.push(W::Block {
                        label,
                        signature,
                        instructions,
                    });
                }
                W::Loop {
                    label,
                    instructions,
                } => {
                    // Loop back-edges can mutate receivers in the body; flush before loop header.
                    cache.flush_all(&mut out);
                    let mut inner_cache = ReceiverCacheState::default();
                    self.rewrite_list(&mut instructions.borrow_mut(), &mut inner_cache);
                    if inner_cache.has_any() {
                        let mut body = instructions.borrow_mut();
                        if !list_ends_with_terminator(&body) {
                            inner_cache.flush_all(&mut body);
                        }
                    }
                    out.push(W::Loop {
                        label,
                        instructions,
                    });
                }
                W::If { then, r#else } => {
                    let has_effect = list_has_effect_or_call(&then.borrow())
                        || r#else
                            .as_ref()
                            .is_some_and(|arm| list_has_effect_or_call(&arm.borrow()));
                    if !has_effect {
                        // Neither arm has calls/mutations: incoming cache stays valid,
                        // and new cache entries created inside only one arm are flushed inside that arm.
                        let mut then_cache = cache.clone();
                        self.rewrite_list(&mut then.borrow_mut(), &mut then_cache);
                        if then_cache.slots[0].local != cache.slots[0].local
                            || then_cache.slots[1].local != cache.slots[1].local
                        {
                            let mut tb = then.borrow_mut();
                            if !list_ends_with_terminator(&tb) {
                                for s in 0..2 {
                                    if then_cache.slots[s].local != cache.slots[s].local {
                                        tb.push(W::ref_null(T::ref_null("$PropertyValuesArray")));
                                        tb.push(W::local_set(vals_local(s)));
                                    }
                                }
                            }
                        }
                        if let Some(ref arm) = r#else {
                            let mut else_cache = cache.clone();
                            self.rewrite_list(&mut arm.borrow_mut(), &mut else_cache);
                            if else_cache.slots[0].local != cache.slots[0].local
                                || else_cache.slots[1].local != cache.slots[1].local
                            {
                                let mut eb = arm.borrow_mut();
                                if !list_ends_with_terminator(&eb) {
                                    for s in 0..2 {
                                        if else_cache.slots[s].local != cache.slots[s].local {
                                            eb.push(W::ref_null(T::ref_null(
                                                "$PropertyValuesArray",
                                            )));
                                            eb.push(W::local_set(vals_local(s)));
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        // Propagate incoming decoded receivers into the call-free prefix of BOTH arms,
                        // and ensure `$fs_t2_vals0..1` are `null` at the merge point!
                        let mut then_cache = cache.clone();
                        self.rewrite_list(&mut then.borrow_mut(), &mut then_cache);
                        {
                            let mut tb = then.borrow_mut();
                            if !list_ends_with_terminator(&tb) {
                                then_cache.flush_all(&mut tb);
                            }
                        }
                        if let Some(ref arm) = r#else {
                            let mut else_cache = cache.clone();
                            self.rewrite_list(&mut arm.borrow_mut(), &mut else_cache);
                            let mut eb = arm.borrow_mut();
                            if !list_ends_with_terminator(&eb) {
                                else_cache.flush_all(&mut eb);
                            }
                        } else if cache.has_any() {
                            // Empty `else` with `then` flushing cache: add explicit `else` flushing cache
                            // so `$fs_t2_vals0..1` are strictly `null` on both paths after `end`!
                            let mut flush_else = Vec::with_capacity(4);
                            let mut tmp_cache = cache.clone();
                            tmp_cache.flush_all(&mut flush_else);
                            *cache = ReceiverCacheState::default();
                            out.push(W::If {
                                then,
                                r#else: Some(std::rc::Rc::new(std::cell::RefCell::new(flush_else))),
                            });
                            continue;
                        }
                        *cache = ReceiverCacheState::default();
                    }
                    out.push(W::If { then, r#else });
                }
                W::Try {
                    try_block,
                    catches,
                    catch_all,
                } => {
                    cache.flush_all(&mut out);
                    let mut try_cache = ReceiverCacheState::default();
                    self.rewrite_list(&mut try_block.borrow_mut(), &mut try_cache);
                    {
                        let mut tb = try_block.borrow_mut();
                        if !list_ends_with_terminator(&tb) {
                            try_cache.flush_all(&mut tb);
                        }
                    }
                    for (_, arm) in &catches {
                        let mut arm_cache = ReceiverCacheState::default();
                        self.rewrite_list(&mut arm.borrow_mut(), &mut arm_cache);
                        let mut ab = arm.borrow_mut();
                        if !list_ends_with_terminator(&ab) {
                            arm_cache.flush_all(&mut ab);
                        }
                    }
                    if let Some(ref ca) = catch_all {
                        let mut ca_cache = ReceiverCacheState::default();
                        self.rewrite_list(&mut ca.borrow_mut(), &mut ca_cache);
                        let mut cab = ca.borrow_mut();
                        if !list_ends_with_terminator(&cab) {
                            ca_cache.flush_all(&mut cab);
                        }
                    }
                    out.push(W::Try {
                        try_block,
                        catches,
                        catch_all,
                    });
                }
                W::Call(mut callee) => {
                    if let Some(arity) = classify_dynamic_call_arity(&callee) {
                        let ord = self.call_ordinal;
                        self.call_ordinal += 1;
                        cache.flush_all(&mut out);
                        if ord < 64
                            && let Some(&fb_entry) = self.call_feedback_map.get(&ord)
                        {
                            let helper_name = format!(
                                "fs_t2_call_site_u{}_{}_{ord}",
                                self.u_ord, self.cand_idx
                            );
                            self.specialized_call_helpers.push((
                                helper_name.clone(),
                                arity,
                                fb_entry.clone(),
                            ));
                            self.stat_call_sites += 1;
                            restore_scalar_metadata(&mut out, &callee);
                            out.push(W::call(format!("${helper_name}")));
                            continue;
                        }
                    }
                    if !matches!(callee.as_str(), "$fs_box_number" | "$new_number") {
                        cache.flush_all(&mut out);
                    }
                    self.rewrite_unit_helper_call(&mut callee);
                    out.push(W::Call(callee));
                }
                W::ReturnCall(mut callee) => {
                    cache.flush_all(&mut out);
                    self.rewrite_unit_helper_call(&mut callee);
                    out.push(W::ReturnCall(callee));
                }
                W::CallRef(_) | W::CallIndirect { .. } => {
                    cache.flush_all(&mut out);
                    out.push(insn);
                }
                W::ArraySet(_) | W::StructSet(_, _) => {
                    cache.flush_all(&mut out);
                    out.push(insn);
                }
                W::Identifier(ref raw)
                    if raw.contains("call")
                        || raw.contains("array.set")
                        || raw.contains("struct.set") =>
                {
                    cache.flush_all(&mut out);
                    out.push(insn);
                }
                other => out.push(other),
            }
        }
        *list = out;
    }

    fn normalize_helpers_only(&mut self, list: &mut Vec<W>) {
        for insn in list.iter_mut() {
            match insn {
                W::Call(callee) | W::ReturnCall(callee) => self.rewrite_unit_helper_call(callee),
                _ => crate::late_cleanup::for_each_list(insn, |nested| {
                    self.normalize_helpers_only(nested);
                }),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    // All failed guards for a feedback-specialized access converge on one
    // general fallback block. Hint just one edge to that block per site.
    fn emit_read_site(
        &mut self,
        recv_local: Option<Name>,
        name_off: i32,
        site_addr: i32,
        kind: PropSiteKind,
        fb: &SiteFeedback,
        cache: &mut ReceiverCacheState,
        pre_out: &mut Vec<W>,
    ) -> Vec<W> {
        let id = self.next_id();
        self.stat_prop_sites += 1;

        let fallback_fn = match kind {
            PropSiteKind::ReadNamed => "$fs_read_named_property_at",
            PropSiteKind::ReadMethod => "$fs_read_method_at",
            PropSiteKind::ReadSplit => "$fs_property_split_at",
            PropSiteKind::StoreNamed => unreachable!(),
        };

        // Split numeric read (`(f64, anyref)` result):
        if kind == PropSiteKind::ReadSplit {
            return self.emit_split_read_site(recv_local, name_off, site_addr, id, fb, cache, pre_out);
        }

        // Fast Path A: Dominating receiver local already decoded in `$fs_t2_vals0..1`!
        if let Some(ref rlocal) = recv_local
            && let SiteFeedback::OwnData {
                primary: (shape_word, slot),
                secondaries,
            } = fb
            && secondaries.is_empty()
            && let Some(cslot) = cache.find(rlocal, *shape_word)
        {
            self.stat_hoisted_reads += 1;
            let vlocal = vals_local(cslot);
            let raw = format!(
                "(block $t2_done_{id} (result anyref)
                   (block $t2_miss_{id}
                     local.get {vlocal} br_on_null $t2_miss_{id}
                     i32.const {slot} array.get $PropertyValuesArray
                     br $t2_done_{id})
                   local.get {rlocal} i32.const {name_off} i32.const {site_addr}
                   {clear_receivers}call {fallback_fn})",
                clear_receivers = cache.clear_on_miss(),
            );
            return vec![W::Identifier(crate::allocator::flat_body(&raw))];
        }

        self.needs_t2_obj = true;
        let mut out = Vec::with_capacity(2);
        let recv_expr = match &recv_local {
            Some(r) => format!("local.get {r}"),
            None => {
                self.needs_t2_target = true;
                out.push(W::local_set("$fs_t2_target"));
                String::from("local.get $fs_t2_target")
            }
        };
        let clear_target = if recv_local.is_none() {
            "ref.null any local.set $fs_t2_target "
        } else {
            ""
        };

        let raw = match fb {
            SiteFeedback::OwnData {
                primary: (p_shape, p_slot),
                secondaries,
            } => {
                // Should we cache `$values` for subsequent reads on `recv_local`?
                let cache_slot = if secondaries.is_empty()
                    && let Some(ref rlocal) = recv_local
                    && self.hot_receivers.contains(rlocal)
                {
                    let s = cache.alloc_slot(rlocal.clone(), *p_shape, pre_out);
                    self.needs_t2_vals[s] = true;
                    Some(s)
                } else {
                    None
                };

                if secondaries.is_empty() {
                    let tee_vals = match cache_slot {
                        Some(s) => format!("local.tee {}", vals_local(s)),
                        None => String::new(),
                    };
                    format!(
                        "(block $t2_done_{id} (result anyref)
                           (block $t2_miss_{id}
                             (block $t2_o_{id} (result (ref $Object))
                               {recv_expr} br_on_cast $t2_o_{id} anyref (ref $Object)
                               drop br $t2_miss_{id})
                             local.tee $fs_t2_obj
                             struct.get $Object $value ref.is_null i32.eqz i32.const {GUARD_MISS} drop br_if $t2_miss_{id}
                             local.get $fs_t2_obj struct.get $PropertyMap $shape br_on_null $t2_miss_{id}
                             struct.get $PropertyShape $id i32.const 1 i32.add
                             i32.const {p_shape} i32.ne br_if $t2_miss_{id}
                             local.get $fs_t2_obj struct.get $PropertyMap $values {tee_vals}
                             i32.const {p_slot} array.get $PropertyValuesArray
                             ref.null $Object local.set $fs_t2_obj
                             {clear_target}br $t2_done_{id})
                           ref.null $Object local.set $fs_t2_obj
                           {recv_expr}
                           {clear_target}i32.const {name_off} i32.const {site_addr}
                           {clear_receivers}call {fallback_fn})",
                        clear_receivers = cache.clear_on_miss(),
                    )
                } else {
                    self.needs_t2_shape = true;
                    let mut sec_checks = String::new();
                    for &(s_shape, s_slot) in secondaries {
                        let _ = write!(
                            sec_checks,
                            "local.get $fs_t2_shape i32.const {s_shape} i32.eq
                             if
                               local.get $fs_t2_obj ref.as_non_null struct.get $PropertyMap $values
                               i32.const {s_slot} array.get $PropertyValuesArray
                               ref.null $Object local.set $fs_t2_obj
                               {clear_target}br $t2_done_{id}
                             end "
                        );
                    }
                    format!(
                        "(block $t2_done_{id} (result anyref)
                           (block $t2_miss_{id}
                             (block $t2_o_{id} (result (ref $Object))
                               {recv_expr} br_on_cast $t2_o_{id} anyref (ref $Object)
                               drop br $t2_miss_{id})
                             local.tee $fs_t2_obj
                             struct.get $Object $value ref.is_null i32.eqz i32.const {GUARD_MISS} drop br_if $t2_miss_{id}
                             local.get $fs_t2_obj struct.get $PropertyMap $shape br_on_null $t2_miss_{id}
                             struct.get $PropertyShape $id i32.const 1 i32.add local.tee $fs_t2_shape
                             i32.const {p_shape} i32.eq
                             if
                               local.get $fs_t2_obj ref.as_non_null struct.get $PropertyMap $values
                               i32.const {p_slot} array.get $PropertyValuesArray
                               ref.null $Object local.set $fs_t2_obj
                               {clear_target}br $t2_done_{id}
                             end
                             {sec_checks})
                           ref.null $Object local.set $fs_t2_obj
                           {recv_expr}
                           {clear_target}i32.const {name_off} i32.const {site_addr}
                           {clear_receivers}call {fallback_fn})",
                        clear_receivers = cache.clear_on_miss(),
                    )
                }
            }
            SiteFeedback::NegativeAbsence {
                recv_shape_word,
                watch_epoch,
                first_proto_id,
            } => {
                self.stat_negative_reads += 1;
                let watched_proto = first_proto_id | 0x4000_0000;
                // If `$rlocal` was already proven to have `shape_word == recv_shape_word` in `cache`,
                // skip re-checking `$Object`, `$value == null`, and `$shape.id`!
                let shape_already_proven = recv_local
                    .as_ref()
                    .and_then(|rl| cache.find(rl, *recv_shape_word))
                    .map(vals_local);
                if let Some(vlocal) = shape_already_proven {
                    self.stat_hoisted_reads += 1;
                    format!(
                        "(block $t2_done_{id} (result anyref)
                           (block $t2_miss_{id}
                             local.get {vlocal} ref.is_null br_if $t2_miss_{id}
                             global.get $fs_watch_epoch i32.const {watch_epoch} i32.ne i32.const {GUARD_MISS} drop br_if $t2_miss_{id}
                             (block $t2_p_{id} (result (ref $Object))
                               {recv_expr} ref.cast (ref $Object) struct.get $Object $own_prototype
                               br_on_cast $t2_p_{id} anyref (ref $Object)
                               drop br $t2_miss_{id})
                             struct.get $PropertyMap $identity i32.const 2147483647 i32.and
                             i32.const {watched_proto} i32.ne br_if $t2_miss_{id}
                             ref.null any br $t2_done_{id})
                           {recv_expr} i32.const {name_off} i32.const {site_addr}
                           {clear_receivers}call {fallback_fn})",
                        clear_receivers = cache.clear_on_miss(),
                    )
                } else {
                    format!(
                        "(block $t2_done_{id} (result anyref)
                           (block $t2_miss_{id}
                             global.get $fs_watch_epoch i32.const {watch_epoch} i32.ne i32.const {GUARD_MISS} drop br_if $t2_miss_{id}
                             (block $t2_o_{id} (result (ref $Object))
                               {recv_expr} br_on_cast $t2_o_{id} anyref (ref $Object)
                               drop br $t2_miss_{id})
                             local.tee $fs_t2_obj
                             struct.get $Object $value ref.is_null i32.eqz br_if $t2_miss_{id}
                             local.get $fs_t2_obj struct.get $PropertyMap $shape br_on_null $t2_miss_{id}
                             struct.get $PropertyShape $id i32.const 1 i32.add
                             i32.const {recv_shape_word} i32.ne br_if $t2_miss_{id}
                             (block $t2_p_{id} (result (ref $Object))
                               local.get $fs_t2_obj struct.get $Object $own_prototype
                               br_on_cast $t2_p_{id} anyref (ref $Object)
                               drop br $t2_miss_{id})
                             struct.get $PropertyMap $identity i32.const 2147483647 i32.and
                             i32.const {watched_proto} i32.ne br_if $t2_miss_{id}
                             ref.null $Object local.set $fs_t2_obj
                             {clear_target}ref.null any br $t2_done_{id})
                           ref.null $Object local.set $fs_t2_obj
                           {recv_expr}
                           {clear_target}i32.const {name_off} i32.const {site_addr}
                           {clear_receivers}call {fallback_fn})",
                        clear_receivers = cache.clear_on_miss(),
                    )
                }
            }
            SiteFeedback::InheritedData {
                recv_shape_word,
                anchor_id,
                watch_epoch,
                second_link,
                holder_slot,
            } => {
                self.needs_t2_holder = true;
                let hop2 = if *second_link {
                    format!(
                        "(block $t2_h2_{id} (result (ref $Object))
                           local.get $fs_t2_holder ref.as_non_null struct.get $Object $own_prototype
                           br_on_cast $t2_h2_{id} anyref (ref $Object)
                           drop br $t2_miss_{id})
                         local.set $fs_t2_holder"
                    )
                } else {
                    String::new()
                };
                format!(
                    "(block $t2_done_{id} (result anyref)
                       (block $t2_miss_{id}
                         global.get $fs_watch_epoch i32.const {watch_epoch} i32.ne i32.const {GUARD_MISS} drop br_if $t2_miss_{id}
                         (block $t2_o_{id} (result (ref $Object))
                           {recv_expr} br_on_cast $t2_o_{id} anyref (ref $Object)
                           drop br $t2_miss_{id})
                         local.tee $fs_t2_obj
                         struct.get $Object $value
                         (block $t2_ord_{id} (param anyref)
                           br_on_null $t2_ord_{id}
                           ref.test (ref $RegExpRecord) i32.eqz br_if $t2_miss_{id})
                         local.get $fs_t2_obj struct.get $PropertyMap $shape br_on_null $t2_miss_{id}
                         struct.get $PropertyShape $id i32.const 1 i32.add
                         i32.const {recv_shape_word} i32.ne br_if $t2_miss_{id}
                         (block $t2_h1_{id} (result (ref $Object))
                           local.get $fs_t2_obj struct.get $Object $own_prototype
                           br_on_cast $t2_h1_{id} anyref (ref $Object)
                           drop br $t2_miss_{id})
                         local.tee $fs_t2_holder
                         struct.get $PropertyMap $identity i32.const 536870911 i32.and
                         i32.const {anchor_id} i32.ne br_if $t2_miss_{id}
                         {hop2}
                         local.get $fs_t2_holder ref.as_non_null struct.get $PropertyMap $values
                         i32.const {holder_slot} array.get $PropertyValuesArray
                         ref.null $Object local.set $fs_t2_obj
                         ref.null $Object local.set $fs_t2_holder
                         {clear_target}br $t2_done_{id})
                       ref.null $Object local.set $fs_t2_obj
                       ref.null $Object local.set $fs_t2_holder
                       {recv_expr}
                       {clear_target}i32.const {name_off} i32.const {site_addr}
                       {clear_receivers}call {fallback_fn})",
                    clear_receivers = cache.clear_on_miss(),
                )
            }
        };

        out.push(W::Identifier(crate::allocator::flat_body(&raw)));
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_split_read_site(
        &mut self,
        recv_local: Option<Name>,
        name_off: i32,
        site_addr: i32,
        id: u32,
        fb: &SiteFeedback,
        cache: &mut ReceiverCacheState,
        pre_out: &mut Vec<W>,
    ) -> Vec<W> {
        self.needs_t2_res_f = true;
        self.needs_t2_val = true;

        // Fast Path A: Dominating receiver local already decoded in `$fs_t2_vals0..1`!
        if let Some(ref rlocal) = recv_local
            && let SiteFeedback::OwnData {
                primary: (shape_word, slot),
                secondaries,
            } = fb
            && secondaries.is_empty()
            && let Some(cslot) = cache.find(rlocal, *shape_word)
        {
            self.stat_hoisted_reads += 1;
            let vlocal = vals_local(cslot);
            let raw = format!(
                "(block $t2_sdone_{id} (result anyref)
                   (block $t2_smiss_{id}
                     local.get {vlocal} br_on_null $t2_smiss_{id}
                     i32.const {slot} array.get $PropertyValuesArray local.set $fs_t2_val
                     (block $t2_snum_{id} (result (ref $Number))
                       local.get $fs_t2_val br_on_cast $t2_snum_{id} anyref (ref $Number)
                       drop br $t2_smiss_{id})
                     struct.get $Number $value local.set $fs_t2_res_f
                     ref.null any br $t2_sdone_{id})
                   local.get {rlocal} i32.const {name_off} i32.const {site_addr}
                   {clear_receivers}call $fs_property_split_at
                   local.set $fs_t2_val local.set $fs_t2_res_f
                   local.get $fs_t2_val)
                 local.set $fs_t2_val
                 local.get $fs_t2_res_f local.get $fs_t2_val
                 ref.null any local.set $fs_t2_val",
                clear_receivers = cache.clear_on_miss(),
            );
            return vec![W::Identifier(crate::allocator::flat_body(&raw))];
        }

        self.needs_t2_obj = true;
        let mut out = Vec::with_capacity(2);
        let recv_expr = match &recv_local {
            Some(r) => format!("local.get {r}"),
            None => {
                self.needs_t2_target = true;
                out.push(W::local_set("$fs_t2_target"));
                String::from("local.get $fs_t2_target")
            }
        };
        let clear_target = if recv_local.is_none() {
            "ref.null any local.set $fs_t2_target "
        } else {
            ""
        };

        let raw = match fb {
            SiteFeedback::OwnData {
                primary: (p_shape, p_slot),
                secondaries,
            } => {
                let cache_slot = if secondaries.is_empty()
                    && let Some(ref rlocal) = recv_local
                    && self.hot_receivers.contains(rlocal)
                {
                    let s = cache.alloc_slot(rlocal.clone(), *p_shape, pre_out);
                    self.needs_t2_vals[s] = true;
                    Some(s)
                } else {
                    None
                };
                let tee_vals = match cache_slot {
                    Some(s) => format!("local.tee {}", vals_local(s)),
                    None => String::new(),
                };
                let mut sec_checks = String::new();
                if !secondaries.is_empty() {
                    self.needs_t2_shape = true;
                    for &(s_shape, s_slot) in secondaries {
                        let _ = write!(
                            sec_checks,
                            "local.get $fs_t2_shape i32.const {s_shape} i32.eq
                             if
                               local.get $fs_t2_obj ref.as_non_null struct.get $PropertyMap $values
                               i32.const {s_slot} array.get $PropertyValuesArray local.set $fs_t2_val
                               (block $t2_sn2_{id}_{s_shape} (result (ref $Number))
                                 local.get $fs_t2_val br_on_cast $t2_sn2_{id}_{s_shape} anyref (ref $Number)
                                 drop br $t2_smiss_{id})
                               struct.get $Number $value local.set $fs_t2_res_f
                               ref.null $Object local.set $fs_t2_obj
                               {clear_target}ref.null any br $t2_sdone_{id}
                             end "
                        );
                    }
                }
                let shape_bind = if secondaries.is_empty() {
                    format!("i32.const {p_shape} i32.ne br_if $t2_smiss_{id}")
                } else {
                    format!("local.tee $fs_t2_shape i32.const {p_shape} i32.eq if")
                };
                let primary_load = format!(
                    "local.get $fs_t2_obj ref.as_non_null struct.get $PropertyMap $values {tee_vals}
                     i32.const {p_slot} array.get $PropertyValuesArray local.set $fs_t2_val
                     (block $t2_snum_{id} (result (ref $Number))
                       local.get $fs_t2_val br_on_cast $t2_snum_{id} anyref (ref $Number)
                       drop br $t2_smiss_{id})
                     struct.get $Number $value local.set $fs_t2_res_f
                     ref.null $Object local.set $fs_t2_obj
                     {clear_target}ref.null any br $t2_sdone_{id}"
                );
                let tail = if secondaries.is_empty() {
                    primary_load
                } else {
                    format!("{primary_load} end {sec_checks}")
                };
                format!(
                    "(block $t2_sdone_{id} (result anyref)
                       (block $t2_smiss_{id}
                         (block $t2_o_{id} (result (ref $Object))
                           {recv_expr} br_on_cast $t2_o_{id} anyref (ref $Object)
                           drop br $t2_smiss_{id})
                         local.tee $fs_t2_obj
                         struct.get $Object $value ref.is_null i32.eqz i32.const {GUARD_MISS} drop br_if $t2_smiss_{id}
                         local.get $fs_t2_obj struct.get $PropertyMap $shape br_on_null $t2_smiss_{id}
                         struct.get $PropertyShape $id i32.const 1 i32.add
                         {shape_bind}
                         {tail})
                       ref.null $Object local.set $fs_t2_obj
                       {recv_expr}
                       {clear_target}i32.const {name_off} i32.const {site_addr}
                       {clear_receivers}call $fs_property_split_at
                       local.set $fs_t2_val local.set $fs_t2_res_f
                       local.get $fs_t2_val)
                     local.set $fs_t2_val
                     local.get $fs_t2_res_f local.get $fs_t2_val
                     ref.null any local.set $fs_t2_val",
                    clear_receivers = cache.clear_on_miss(),
                )
            }
            SiteFeedback::NegativeAbsence {
                recv_shape_word,
                watch_epoch,
                first_proto_id,
            } => {
                self.stat_negative_reads += 1;
                let watched_proto = first_proto_id | 0x4000_0000;
                format!(
                    "(block $t2_sdone_{id} (result anyref)
                       (block $t2_smiss_{id}
                         global.get $fs_watch_epoch i32.const {watch_epoch} i32.ne i32.const {GUARD_MISS} drop br_if $t2_smiss_{id}
                         (block $t2_o_{id} (result (ref $Object))
                           {recv_expr} br_on_cast $t2_o_{id} anyref (ref $Object)
                           drop br $t2_smiss_{id})
                         local.tee $fs_t2_obj
                         struct.get $Object $value ref.is_null i32.eqz br_if $t2_smiss_{id}
                         local.get $fs_t2_obj struct.get $PropertyMap $shape br_on_null $t2_smiss_{id}
                         struct.get $PropertyShape $id i32.const 1 i32.add
                         i32.const {recv_shape_word} i32.ne br_if $t2_smiss_{id}
                         (block $t2_p_{id} (result (ref $Object))
                           local.get $fs_t2_obj struct.get $Object $own_prototype
                           br_on_cast $t2_p_{id} anyref (ref $Object)
                           drop br $t2_smiss_{id})
                         struct.get $PropertyMap $identity i32.const 2147483647 i32.and
                         i32.const {watched_proto} i32.ne br_if $t2_smiss_{id}
                         f64.const 0 local.set $fs_t2_res_f
                         ref.null $Object local.set $fs_t2_obj
                         {clear_target}i32.const 7300731 ref.i31 br $t2_sdone_{id})
                       ref.null $Object local.set $fs_t2_obj
                       {recv_expr}
                       {clear_target}i32.const {name_off} i32.const {site_addr}
                       {clear_receivers}call $fs_property_split_at
                       local.set $fs_t2_val local.set $fs_t2_res_f
                       local.get $fs_t2_val)
                     local.set $fs_t2_val
                     local.get $fs_t2_res_f local.get $fs_t2_val
                     ref.null any local.set $fs_t2_val",
                    clear_receivers = cache.clear_on_miss(),
                )
            }
            SiteFeedback::InheritedData { .. } => unreachable!(),
        };

        out.push(W::Identifier(crate::allocator::flat_body(&raw)));
        out
    }

    fn emit_store_site(&mut self, site_addr: i32, (shape_word, slot): (i32, i32)) -> W {
        let id = self.next_id();
        self.needs_t2_target = true;
        self.needs_t2_val = true;
        self.needs_t2_obj = true;
        self.needs_t2_shape = true;
        let raw = format!(
            "local.set $fs_t2_val
             local.set $fs_t2_shape
             local.set $fs_t2_target
             (block $t2_w_done_{id}
               (block $t2_w_miss_{id}
                 (block $t2_w_o_{id} (result (ref $Object))
                   local.get $fs_t2_target br_on_cast $t2_w_o_{id} anyref (ref $Object)
                   drop br $t2_w_miss_{id})
                 local.tee $fs_t2_obj
                 struct.get $Object $value ref.is_null i32.eqz i32.const {GUARD_MISS} drop br_if $t2_w_miss_{id}
                 local.get $fs_t2_obj struct.get $PropertyMap $shape br_on_null $t2_w_miss_{id}
                 struct.get $PropertyShape $id i32.const 1 i32.add
                 i32.const {shape_word} i32.ne br_if $t2_w_miss_{id}
                 local.get $fs_t2_obj struct.get $PropertyMap $values
                 i32.const {slot} local.get $fs_t2_val array.set $PropertyValuesArray
                 ref.null $Object local.set $fs_t2_obj
                 ref.null any local.set $fs_t2_target
                 ref.null any local.set $fs_t2_val
                 br $t2_w_done_{id})
               ref.null $Object local.set $fs_t2_obj
               local.get $fs_t2_target local.get $fs_t2_shape local.get $fs_t2_val
               ref.null any local.set $fs_t2_target
               ref.null any local.set $fs_t2_val
               i32.const {site_addr} call $set_property_value_at)"
        );
        W::Identifier(crate::allocator::flat_body(&raw))
    }

    fn build_call_site_helper(
        &mut self,
        helper_name: &str,
        arity: u8,
        entry: &CallFeedbackEntry,
    ) -> WatFunction {
        let arg_names = ["$a0", "$a1", "$a2", "$a3", "$a4", "$a5", "$a6", "$a7"];
        let arg_slots = arity as usize;
        let mut f = WatFunction::new(helper_name);
        f.add_param("$func", &T::Anyref);
        f.add_param("$this", &T::Anyref);
        for &a in &arg_names[..arg_slots] {
            f.add_param(a, &T::Anyref);
        }
        if arity >= 4 {
            f.add_param("$count", &T::I32);
            f.add_param("$meta", &T::Anyref);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$fn_ref", T::r#ref("$Function"));
        f.add_local_exact("$code", T::I32);
        f.add_local_exact("$flags", T::I32);

        let emit_direct_args = |target_is_wide: bool| -> String {
            if arity <= 3 {
                let target_slots = if target_is_wide { 8 } else { 4 };
                let actuals: String = arg_names[..arg_slots]
                    .iter()
                    .map(|n| format!("local.get {n} "))
                    .collect();
                let padding = "ref.null any ".repeat(target_slots - arg_slots);
                format!("{actuals}{padding}i32.const {arity} ref.null any")
            } else if arity == 4 {
                if target_is_wide {
                    String::from(
                        "local.get $a0 local.get $a1 local.get $a2 local.get $a3 \
                         ref.null any ref.null any ref.null any ref.null any \
                         local.get $count local.get $meta",
                    )
                } else {
                    String::from(
                        "local.get $a0 local.get $a1 local.get $a2 local.get $a3 \
                         local.get $count local.get $meta",
                    )
                }
            } else {
                debug_assert!(target_is_wide);
                String::from(
                    "local.get $a0 local.get $a1 local.get $a2 local.get $a3 \
                     local.get $a4 local.get $a5 local.get $a6 local.get $a7 \
                     local.get $count local.get $meta",
                )
            }
        };

        let plain = crate::call_protocol::PLAIN;
        let batch_code_to_func = self.batch_code_to_func;
        let all_small_callees = self.all_small_callees;

        let dispatch_for = |code: i32, cloned_callees: &mut BTreeSet<i32>| -> String {
            let prefix = "local.get $fn_ref struct.get $Function $scope \
                          local.get $this ref.is_null local.get $fn_ref struct.get $Function $builtin i32.const 0 i32.lt_s i32.or \
                          if (result anyref) local.get $fn_ref struct.get $Function $this else local.get $this end";
            if let Some((batch_fn, target_is_wide)) = batch_code_to_func.get(&code)
                && direct_call_compatible(arity, *target_is_wide)
            {
                let d_args = emit_direct_args(*target_is_wide);
                format!("{prefix} {d_args} return_call {batch_fn}")
            } else if let Some((_, small_tpl)) = all_small_callees.get(&code)
                && direct_call_compatible(arity, small_tpl.is_wide)
            {
                cloned_callees.insert(code);
                let d_args = emit_direct_args(small_tpl.is_wide);
                format!("{prefix} {d_args} return_call $fs_t2_cloned_callee_{code}")
            } else if arity == 8 {
                let d_args = emit_direct_args(true);
                format!(
                    "{prefix} {d_args} \
                     i32.const {code} global.set $fs_scalar_code \
                     i32.const {code} return_call_indirect $fs_wide_code_table (type $fs_wide_signature)"
                )
            } else {
                let d_args = emit_direct_args(false);
                format!(
                    "{prefix} {d_args} \
                     i32.const {code} global.set $fs_scalar_code \
                     i32.const {code} return_call_indirect $fs_scalar_code_table (type $fs_scalar_signature)"
                )
            }
        };

        let c0 = entry.primary_code;
        let arm0 = dispatch_for(c0, &mut self.cloned_callees);
        let arm1 = match entry.secondary_code {
            Some(c1) => {
                let d1 = dispatch_for(c1, &mut self.cloned_callees);
                format!("local.get $code i32.const {c1} i32.eq if {d1} end")
            }
            None => String::new(),
        };

        let actuals: String = arg_names[..arg_slots]
            .iter()
            .map(|n| format!("local.get {n} "))
            .collect();
        let fallback_fn = fallback_call_helper_name(arity);
        let fallback_tail = if arity >= 4 {
            format!("{actuals}local.get $count local.get $meta return_call {fallback_fn}")
        } else {
            format!("{actuals}return_call {fallback_fn}")
        };

        let meta_guard = if arity >= 4 {
            "local.get $meta ref.is_null i32.eqz br_if $miss "
        } else {
            ""
        };
        let body = format!(
            "block $miss
               {meta_guard}(block $typed (result (ref $Function))
                 local.get $func br_on_cast $typed anyref (ref $Function) drop br $miss)
               local.tee $fn_ref struct.get $Function $strict global.get $fs_realm_tag i32.xor
               local.tee $flags i32.const {CALL_PROPS_MASK} i32.and i32.const {plain} i32.ne i32.const {GUARD_MISS} drop br_if $miss
               local.get $flags global.get $global_strict_mode i32.xor
               i32.const {CALL_FLIP_BITS} i32.and i32.const 1 i32.eq br_if $miss
               local.get $fn_ref struct.get $Function $func local.tee $code
               i32.const {c0} i32.eq
               if
                 {arm0}
               end
               {arm1}
             end
             local.get $func local.get $this {fallback_tail}"
        );
        f.add_instruction(W::Identifier(crate::allocator::flat_body(&body)));
        f
    }
}

fn build_local_budget_functions() -> [WatFunction; 2] {
    let mut enter = WatFunction::new("fs_local_call_enter");
    enter.add_result(T::I32);
    enter.add_local_exact("$level", T::I32);
    enter.add_instruction(W::Identifier(crate::allocator::flat_body(
        "global.get $fs_call_budget local.tee $level i32.const 0 i32.le_s
         if
           global.get $fs_call_depth_exceeded_ref call_ref $fs_call_depth_type drop unreachable
         end
         local.get $level i32.const 1 i32.sub local.tee $level global.set $fs_call_budget
         local.get $level",
    )));

    let mut leave = WatFunction::new("fs_local_call_leave");
    leave.add_param("$level", &T::I32);
    leave.add_instruction(W::Identifier(crate::allocator::flat_body(
        "local.get $level i32.const 1 i32.add global.set $fs_call_budget",
    )));
    [enter, leave]
}

fn build_local_length_function(name: &str, fallback: &str, split: bool) -> WatFunction {
    let mut f = WatFunction::new(name);
    f.add_param("$target", &T::Anyref);
    f.add_param("$name", &T::I32);
    f.add_param("$site", &T::I32);
    let finish = if split {
        f.results = vec![T::F64, T::Anyref];
        "ref.null any return"
    } else {
        f.add_result(T::Anyref);
        "struct.new $Number return"
    };
    crate::lookups::add_array_length_local(&mut f);
    let array_length = crate::lookups::ARRAY_LENGTH_I32;
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "(block $not_array
           (block $arr (result (ref $Array))
             local.get $target br_on_cast $arr anyref (ref $Array) drop br $not_array)
           {array_length} f64.convert_i32_u {finish})
         (block $not_str
           (block $s (result (ref $String))
             local.get $target br_on_cast $s anyref (ref $String) drop br $not_str)
           struct.get $String $length f64.convert_i32_s {finish})
         (block $not_static
           (block $ss (result (ref $StaticString))
             local.get $target br_on_cast $ss anyref (ref $StaticString) drop br $not_static)
           struct.get $StaticString $length f64.convert_i32_s {finish})"
    ))));
    f.add_instructions(vec![
        W::local_get("$target"),
        W::local_get("$name"),
        W::local_get("$site"),
        W::return_call(fallback),
    ]);
    f
}

fn used_type_groups(types: &[(Vec<String>, String)], named: &mut BTreeSet<String>) -> Vec<bool> {
    let mut used = vec![false; types.len()];
    loop {
        let mut added = false;
        for (idx, (names, text)) in types.iter().enumerate() {
            if !used[idx] && names.iter().any(|n| named.contains(n)) {
                used[idx] = true;
                added = true;
                crate::units::identifiers(text, named);
            }
        }
        if !added {
            return used;
        }
    }
}

#[inline]
fn is_wat_id_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-./:<=>?@\\^_`|~".contains(&b)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WatIdentMode {
    Normal,
    SkipOne,
    SkipAllUntilDelim,
    StructTypeThenField,
}

fn rename_wat_text(raw: &str, rename_map: &HashMap<String, String>) -> String {
    if rename_map.is_empty() || !raw.contains('$') {
        return raw.to_owned();
    }
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + 32);
    let mut i = 0usize;
    let mut mode = WatIdentMode::Normal;

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            let start = i;
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push_str(&raw[start..i]);
            continue;
        }
        if b == b';' && i + 1 < len && bytes[i + 1] == b';' {
            let start = i;
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            out.push_str(&raw[start..i]);
            continue;
        }
        if b == b'(' && i + 1 < len && bytes[i + 1] == b';' {
            let start = i;
            i += 2;
            let mut depth = 1u32;
            while i < len && depth > 0 {
                if i + 1 < len && bytes[i] == b'(' && bytes[i + 1] == b';' {
                    depth += 1;
                    i += 2;
                } else if i + 1 < len && bytes[i] == b';' && bytes[i + 1] == b')' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            out.push_str(&raw[start..i]);
            continue;
        }
        if b == b'"' {
            mode = WatIdentMode::Normal;
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(len);
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            out.push_str(&raw[start..i]);
            continue;
        }
        if b == b'(' || b == b')' {
            mode = WatIdentMode::Normal;
            out.push(b as char);
            i += 1;
            continue;
        }
        if b == b'$' {
            let start = i;
            i += 1;
            while i < len && is_wat_id_char(bytes[i]) {
                i += 1;
            }
            let tok = &raw[start..i];
            match mode {
                WatIdentMode::Normal => {
                    if let Some(rep) = rename_map.get(tok) {
                        out.push_str(rep);
                    } else {
                        out.push_str(tok);
                    }
                }
                WatIdentMode::SkipOne => {
                    out.push_str(tok);
                    mode = WatIdentMode::Normal;
                }
                WatIdentMode::SkipAllUntilDelim => {
                    out.push_str(tok);
                }
                WatIdentMode::StructTypeThenField => {
                    if let Some(rep) = rename_map.get(tok) {
                        out.push_str(rep);
                    } else {
                        out.push_str(tok);
                    }
                    mode = WatIdentMode::SkipOne;
                }
            }
            continue;
        }
        if is_wat_id_char(b) {
            let start = i;
            i += 1;
            while i < len && is_wat_id_char(bytes[i]) {
                i += 1;
            }
            let kw = &raw[start..i];
            out.push_str(kw);
            mode = match kw {
                "field" | "local" | "local.get" | "local.set" | "local.tee" | "param"
                | "block" | "loop" | "if" | "else" | "end" | "try" | "br" | "br_if"
                | "br_on_null" | "br_on_non_null" | "br_on_cast" | "br_on_cast_fail" => {
                    WatIdentMode::SkipOne
                }
                "br_table" => WatIdentMode::SkipAllUntilDelim,
                "struct.get" | "struct.get_s" | "struct.get_u" | "struct.set" => {
                    WatIdentMode::StructTypeThenField
                }
                _ => WatIdentMode::Normal,
            };
            continue;
        }
        mode = WatIdentMode::Normal;
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn rename_name_in_place(name: &mut Name, map: &HashMap<String, String>) {
    if let Some(rep) = map.get(name.as_str()) {
        *name = Name::from(rep.as_str());
    }
}

fn rename_signature(sig: &mut Signature, map: &HashMap<String, String>) {
    for (_pname, pty) in &mut sig.params {
        rename_wasm_type(pty, map);
    }
    if let Some(rty) = &mut sig.result {
        rename_wasm_type(rty, map);
    }
}

fn rename_wasm_type(ty: &mut T, map: &HashMap<String, String>) {
    match ty {
        T::I32
        | T::I64
        | T::F32
        | T::F64
        | T::I8
        | T::I16
        | T::I31Ref
        | T::Anyref
        | T::NullRef => {}
        T::Ref(n, _) => rename_name_in_place(n, map),
        T::Array { ty: elem, .. } => rename_wasm_type(elem, map),
        T::Struct(fields) => {
            for f in fields {
                // Never rename struct field names (`f.name`), only field types!
                rename_wasm_type(&mut f.ty, map);
            }
        }
        T::Func { name, signature } => {
            if let Some(n) = name {
                rename_name_in_place(n, map);
            }
            rename_signature(signature, map);
        }
        T::Tag { name, signature } => {
            rename_name_in_place(name, map);
            rename_signature(signature, map);
        }
        T::Results(list) => {
            let mut vec = list.to_vec();
            for item in &mut vec {
                rename_wasm_type(item, map);
            }
            *list = vec.into_boxed_slice();
        }
    }
}

fn rename_wat_list(list: &mut [W], map: &HashMap<String, String>) {
    for insn in list {
        match insn {
            W::Local { ty, .. } => rename_wasm_type(ty, map),
            W::GlobalGet(n) | W::GlobalSet(n) => rename_name_in_place(n, map),
            W::LocalGet(_)
            | W::LocalSet(_)
            | W::LocalTee(_)
            | W::LocalGetSlot(_)
            | W::LocalSetSlot(_)
            | W::LocalTeeSlot(_)
            | W::Br(_)
            | W::BrIf(_) => {}
            W::Call(n)
            | W::CallRef(n)
            | W::ReturnCall(n)
            | W::RefFunc(n)
            | W::Ref(n)
            | W::Type(n)
            | W::Throw(n) => rename_name_in_place(n, map),
            W::CallIndirect { table, signature } => {
                rename_name_in_place(table, map);
                rename_name_in_place(signature, map);
            }
            W::StructNew(ty)
            | W::ArrayNew(ty)
            | W::ArrayNewFixed(ty, _)
            | W::ArrayGet(ty)
            | W::ArrayGetU(ty)
            | W::ArraySet(ty)
            | W::ArrayFill(ty) => rename_name_in_place(ty, map),
            W::StructGet(ty, _field) | W::StructSet(ty, _field) => {
                // Rename ONLY `ty`, NEVER `_field`!
                rename_name_in_place(ty, map);
            }
            W::ArrayCopy(ty_a, ty_b) => {
                rename_name_in_place(ty_a, map);
                rename_name_in_place(ty_b, map);
            }
            W::RefNull(t) | W::RefCast(t) | W::RefTest(t) => rename_wasm_type(t, map),
            W::Block {
                signature,
                instructions,
                ..
            } => {
                rename_signature(signature, map);
                rename_wat_list(&mut instructions.borrow_mut(), map);
            }
            W::Loop { instructions, .. } => {
                rename_wat_list(&mut instructions.borrow_mut(), map);
            }
            W::If { then, r#else } => {
                rename_wat_list(&mut then.borrow_mut(), map);
                if let Some(arm) = r#else {
                    rename_wat_list(&mut arm.borrow_mut(), map);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                rename_wat_list(&mut try_block.borrow_mut(), map);
                for (tag, arm) in catches {
                    rename_name_in_place(tag, map);
                    rename_wat_list(&mut arm.borrow_mut(), map);
                }
                if let Some(ca) = catch_all {
                    rename_wat_list(&mut ca.borrow_mut(), map);
                }
            }
            W::Identifier(raw) => {
                if raw.contains('$') {
                    *raw = rename_wat_text(raw, map);
                }
            }
            _ => {}
        }
    }
}

fn rename_wat_function(f: &mut WatFunction, map: &HashMap<String, String>) {
    if map.is_empty() {
        return;
    }
    for (_pname, pty) in &mut f.params {
        rename_wasm_type(pty, map);
    }
    for rty in &mut f.results {
        rename_wasm_type(rty, map);
    }
    for lty in f.locals.values_mut() {
        rename_wasm_type(lty, map);
    }
    rename_wat_list(&mut f.body.borrow_mut(), map);
}

fn normalize_list_helpers(
    list: &mut Vec<W>,
    helpers: &mut LocalHelperNeeds,
    is_split_unit: bool,
) {
    let mut i = 0;
    while i < list.len() {
        if i >= 1
            && matches!(list[i - 1], W::I32Const(_))
            && let W::Call(ref callee) = list[i]
            && matches!(
                callee.as_str(),
                "$fs_t1_call_scalar0"
                    | "$fs_t1_call_scalar1"
                    | "$fs_t1_call_scalar2"
                    | "$fs_t1_call_scalar3"
                    | "$fs_t1_call_scalar4"
                    | "$fs_t1_call_wide8"
            )
        {
            list.remove(i - 1);
            i -= 1;
            if let W::Call(ref mut c) = list[i] {
                helpers.record_call(c, is_split_unit);
            }
            i += 1;
            continue;
        }
        match &mut list[i] {
            W::Call(callee) | W::ReturnCall(callee) => {
                helpers.record_call(callee, is_split_unit);
            }
            other => crate::late_cleanup::for_each_list(other, |nested| {
                normalize_list_helpers(nested, helpers, is_split_unit);
            }),
        }
        i += 1;
    }
}

/// Compile a specialized standalone Tier-2 `.wasm` module for `(unit, cand, feedback)`.
pub fn specialize_candidate_wasm(
    unit: &Tier2UnitTemplates,
    cand: &Tier2CandidateTemplate,
    feedback: &Tier2Feedback,
) -> Result<Vec<u8>> {
    let cand_idx = unit
        .candidates
        .iter()
        .position(|c| c.code_idx == cand.code_idx && c.func_name == cand.func_name)
        .unwrap_or(0) as u32;
    let mut entries = BTreeMap::new();
    entries.insert(cand_idx, feedback.clone());
    specialize_unit_batch_wasm(unit, &entries)
}

/// Compile a coalesced single-unit Tier-2 `.wasm` module for all hot candidates
/// in `entries` (`cand_idx -> Tier2Feedback`) of `unit`.
pub fn specialize_unit_batch_wasm(
    unit: &Tier2UnitTemplates,
    entries: &BTreeMap<u32, Tier2Feedback>,
) -> Result<Vec<u8>> {
    ensure!(!entries.is_empty(), "empty Tier-2 batch");
    let unit_arc = lookup_unit_templates(unit.unit_uid)
        .unwrap_or_else(|| Arc::new(unit.clone()));
    specialize_super_batch_wasm(&[(unit_arc, entries.clone())], &[])
}

/// Compile a fused Cross-Unit Super-Module Tier-2 `.wasm` across `1..=N` units:
/// - Fuses hot functions across multiple ES modules / dynamic `SplitUnit`s into ONE
///   shared Wasmtime `Instance` (`1` `vmctx`) with direct Wasm `call` / `return_call`
///   across package boundaries (`app.mjs` <-> `preact-render-to-string` <-> `preact`)!
/// - Supports both `0..=4`-arg narrow bodies (`$fs_scalar_code_table`) and `5..=8`-arg
///   wide bodies (`$fs_wide_code_table`), bypassing `$fs_wide_entry_*` / `$fs_wide_narrow`
///   adapters on cross-width direct calls.
/// - Disambiguates unit-private Wasm GC types, globals, and helper imports as
///   `$t2u{u_ord}_{bare}`, linking each owner's state from `"offscript-tier2-owner-<uid>"`.
pub fn specialize_super_batch_wasm(
    units_entries: &[(Arc<Tier2UnitTemplates>, BTreeMap<u32, Tier2Feedback>)],
    extra_registered_units: &[Arc<Tier2UnitTemplates>],
) -> Result<Vec<u8>> {
    ensure!(!units_entries.is_empty(), "empty Tier-2 super-batch");

    let mut active_units_map: BTreeMap<u64, (Arc<Tier2UnitTemplates>, BTreeMap<u32, Tier2Feedback>)> =
        BTreeMap::new();
    for (u, entries) in units_entries {
        if entries.is_empty() {
            continue;
        }
        let slot = active_units_map
            .entry(u.unit_uid)
            .or_insert_with(|| (u.clone(), BTreeMap::new()));
        for (&cid, fb) in entries {
            slot.1.insert(cid, fb.clone());
        }
    }
    ensure!(!active_units_map.is_empty(), "empty Tier-2 super-batch entries");
    let active_units: Vec<(Arc<Tier2UnitTemplates>, BTreeMap<u32, Tier2Feedback>)> =
        active_units_map.into_values().collect();

    let is_whole_module = active_units.len() == 1
        && matches!(active_units[0].0.link, OwnerLinkKind::WholeModule { .. });
    if !is_whole_module {
        for (u, _) in &active_units {
            ensure!(
                matches!(u.link, OwnerLinkKind::SplitUnit { .. }),
                "cannot mix WholeModule in multi-unit Tier-2 Super-Module"
            );
        }
    }
    let is_split_unit = !is_whole_module;
    let expected_rt_ns: Option<String> = match &active_units[0].0.link {
        OwnerLinkKind::SplitUnit {
            runtime_namespace, ..
        } => Some(runtime_namespace.clone()),
        OwnerLinkKind::WholeModule { .. } => None,
    };
    if let Some(ref ns) = expected_rt_ns {
        for (u, _) in &active_units {
            if let OwnerLinkKind::SplitUnit {
                runtime_namespace, ..
            } = &u.link
            {
                ensure!(
                    runtime_namespace == ns,
                    "mismatched runtime_namespace in Tier-2 Super-Module ({runtime_namespace} != {ns})"
                );
            }
        }
    }

    // 1. Map every active candidate `code_idx` -> `("$fs_t2_entry_{code_idx}", is_wide)`.
    let mut batch_code_to_func: HashMap<i32, (String, bool)> = HashMap::new();
    for (u, entries) in &active_units {
        for &cand_idx in entries.keys() {
            let cand = u
                .candidate(cand_idx)
                .context("missing tier2 candidate in super-batch")?;
            let entry_fn = format!("fs_t2_entry_{}", cand.code_idx);
            batch_code_to_func.insert(cand.code_idx as i32, (format!("${entry_fn}"), cand.is_wide));
        }
    }

    // 2. Collect `all_small_callees` across `active_units` AND `extra_registered_units`
    //    (excluding any `code_idx` that is itself an active candidate in `batch_code_to_func`).
    let mut all_small_callees: HashMap<i32, (&Arc<Tier2UnitTemplates>, &SmallCalleeTemplate)> =
        HashMap::new();
    for (u, _) in &active_units {
        for (&code, tpl) in &u.small_callees {
            if !batch_code_to_func.contains_key(&code) {
                all_small_callees.entry(code).or_insert((u, tpl));
            }
        }
    }
    if let Some(ref ns) = expected_rt_ns {
        for u in extra_registered_units {
            if let OwnerLinkKind::SplitUnit {
                runtime_namespace, ..
            } = &u.link
                && runtime_namespace == ns
            {
                for (&code, tpl) in &u.small_callees {
                    if !batch_code_to_func.contains_key(&code) {
                        all_small_callees.entry(code).or_insert((u, tpl));
                    }
                }
            }
        }
    }

    // 3. Determine exact sorted set of participating units (contributing >= 1 candidate or >= 1 cloned callee).
    let mut participating_map: BTreeMap<u64, Arc<Tier2UnitTemplates>> = BTreeMap::new();
    for (u, entries) in &active_units {
        participating_map.insert(u.unit_uid, u.clone());
        for (&cand_idx, fb) in entries {
            let cand = u
                .candidate(cand_idx)
                .context("missing tier2 candidate")?;
            let max_ord = cand.call_sites.len().min(64);
            for cs in &fb.call_sites {
                if (cs.ordinal as usize) < max_ord {
                    for code in [Some(cs.primary_code), cs.secondary_code]
                        .into_iter()
                        .flatten()
                    {
                        if !batch_code_to_func.contains_key(&code)
                            && let Some(&(owner_u, tpl)) = all_small_callees.get(&code)
                            && direct_call_compatible(
                                cand.call_sites[cs.ordinal as usize].arity,
                                tpl.is_wide,
                            )
                        {
                            participating_map
                                .entry(owner_u.unit_uid)
                                .or_insert_with(|| (*owner_u).clone());
                        }
                    }
                }
            }
        }
    }
    let participating_units: Vec<Arc<Tier2UnitTemplates>> =
        participating_map.into_values().collect();
    let uid_to_ord: HashMap<u64, usize> = participating_units
        .iter()
        .enumerate()
        .map(|(ord, u)| (u.unit_uid, ord))
        .collect();
    let single_participating_unit = participating_units.len() == 1;

    // 4. Build per-unit WAT identifier disambiguation maps (`$t2u{u_ord}_{bare}`),
    //    `super_types`, per-owner imports, and unioned `runtime` imports.
    let mut rename_maps: Vec<HashMap<String, String>> =
        vec![HashMap::new(); participating_units.len()];
    let mut super_types: Vec<(Vec<String>, String)> = Vec::new();
    // Renamed `$t2u{u_ord}_{bare}` -> `(owner_import_module, orig_bare, renamed_decl)`
    let mut super_owner_functions: BTreeMap<String, (String, String, String)> = BTreeMap::new();
    let mut super_owner_globals: BTreeMap<String, (String, String, String)> = BTreeMap::new();
    let mut union_rt_functions: BTreeMap<String, String> = BTreeMap::new();
    let mut union_rt_globals: BTreeMap<String, String> = BTreeMap::new();
    let mut union_rt_tables: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut union_rt_tags: BTreeMap<String, String> = BTreeMap::new();
    let mut union_non_collecting: BTreeSet<String> = BTreeSet::new();
    let mut union_host_functions: BTreeSet<String> = BTreeSet::new();

    if is_split_unit {
        if let OwnerLinkKind::SplitUnit {
            runtime_types_len: u0_rt_len,
            ..
        } = &participating_units[0].link
        {
            super_types.extend_from_slice(&participating_units[0].types[..*u0_rt_len]);
        }

        for (u_ord, u) in participating_units.iter().enumerate() {
            let OwnerLinkKind::SplitUnit {
                runtime_types_len,
                runtime_functions,
                runtime_globals,
                runtime_tables,
                runtime_tags,
                non_collecting,
                host_functions,
                ..
            } = &u.link
            else {
                bail!("expected SplitUnit in participating_units");
            };

            for (k, v) in runtime_functions {
                union_rt_functions.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in runtime_globals {
                union_rt_globals.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, (len, sig)) in runtime_tables {
                let entry = union_rt_tables
                    .entry(k.clone())
                    .or_insert_with(|| (*len, sig.clone()));
                entry.0 = entry.0.max(*len);
            }
            for (k, v) in runtime_tags {
                union_rt_tags.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for nc in non_collecting {
                union_non_collecting.insert(nc.clone());
            }
            union_host_functions.extend(host_functions.iter().cloned());

            let mut rmap: HashMap<String, String> = HashMap::new();
            for (ns, _) in &u.types[*runtime_types_len..] {
                for tname in ns {
                    let bare = tname.trim_start_matches('$');
                    rmap.insert(tname.clone(), format!("$t2u{u_ord}_{bare}"));
                }
            }
            for gname in u.owner_globals.keys() {
                let bare = gname.trim_start_matches('$');
                rmap.insert(gname.clone(), format!("$t2u{u_ord}_{bare}"));
            }
            for fname in u.owner_functions.keys() {
                if !is_tier2_local_unit_leaf(fname.as_str()) {
                    let bare = fname.trim_start_matches('$');
                    rmap.insert(fname.clone(), format!("$t2u{u_ord}_{bare}"));
                }
            }

            let owner_mod = if single_participating_unit {
                OWNER_IMPORT_MODULE.to_owned()
            } else {
                owner_import_module_for(u.unit_uid)
            };

            for (ns, txt) in &u.types[*runtime_types_len..] {
                let renamed_ns: Vec<String> = ns
                    .iter()
                    .map(|n| rmap.get(n).cloned().unwrap_or_else(|| n.clone()))
                    .collect();
                let renamed_txt = rename_wat_text(txt, &rmap);
                super_types.push((renamed_ns, renamed_txt));
            }
            for (gname, gdecl) in &u.owner_globals {
                let orig_bare = gname.trim_start_matches('$').to_owned();
                let renamed_g = rmap.get(gname).cloned().unwrap_or_else(|| gname.clone());
                let renamed_decl = rename_wat_text(gdecl, &rmap);
                super_owner_globals.insert(renamed_g, (owner_mod.clone(), orig_bare, renamed_decl));
            }
            for (fname, fdecl) in &u.owner_functions {
                if !is_tier2_local_unit_leaf(fname.as_str()) {
                    let orig_bare = fname.trim_start_matches('$').to_owned();
                    let renamed_f = rmap.get(fname).cloned().unwrap_or_else(|| fname.clone());
                    let renamed_decl = rename_wat_text(fdecl, &rmap);
                    super_owner_functions.insert(
                        renamed_f,
                        (owner_mod.clone(), orig_bare, renamed_decl),
                    );
                }
            }

            rename_maps[u_ord] = rmap;
        }
    } else {
        super_types = active_units[0].0.types.clone();
    }

    // Build per-unit direct-call rename maps (`$fs_scalar_body_*` -> `$fs_t2_entry_{code_idx}`)
    // for sibling candidates that are part of this Super-Module batch.
    let mut unit_direct_renames: Vec<HashMap<String, String>> =
        Vec::with_capacity(participating_units.len());
    for u in &participating_units {
        let mut dmap = HashMap::new();
        for (sib_name, &(sib_code, _)) in &u.sibling_candidates {
            if let Some((entry_dollar_name, _)) = batch_code_to_func.get(&sib_code) {
                dmap.insert(sib_name.clone(), entry_dollar_name.clone());
            }
        }
        unit_direct_renames.push(dmap);
    }

    // 5. Specialize every candidate across all active units.
    let mut defined_fns: Vec<WatFunction> = Vec::new();
    let mut batch_exports: Vec<(String, String)> = Vec::new();
    let mut owned_frames: Vec<(String, ((u64, u32), u32))> = Vec::new();
    let mut all_cloned_callees: BTreeSet<i32> = BTreeSet::new();
    let mut all_local_helpers = LocalHelperNeeds::default();
    let mut total_prop_sites = 0u64;
    let mut total_hoisted_reads = 0u64;
    let mut total_negative_reads = 0u64;
    let mut total_call_sites = 0u64;
    let mut has_branch_feedback = false;

    let is_single_active_unit = units_entries.len() == 1 && active_units.len() == 1;

    for (unit, entries) in &active_units {
        let u_ord = uid_to_ord[&unit.unit_uid];
        let rmap = &rename_maps[u_ord];
        let dmap = &unit_direct_renames[u_ord];

        for (&cand_idx, feedback) in entries {
            let cand = unit
                .candidate(cand_idx)
                .context("missing tier2 candidate")?;
            let mut body = cand.body.clone().into_list();
            if feedback.branch_bias.iter().any(|&v| v != 0) {
                branch_profile::mark(&mut body, &feedback.branch_bias);
                has_branch_feedback = true;
            }

            rewrite_direct_calls_to_candidates(&mut body, &unit.sibling_candidates, Some(dmap));

            let mut recv_counts = HashMap::new();
            count_repeated_local_receivers(&body, &feedback.prop_sites, &mut recv_counts);
            let hot_receivers: HashSet<Name> = recv_counts
                .into_iter()
                .filter_map(|(k, c)| (c >= 2).then_some(k))
                .collect();

            let call_feedback_map: HashMap<usize, &CallFeedbackEntry> = feedback
                .call_sites
                .iter()
                .map(|e| (e.ordinal as usize, e))
                .collect();

            let mut spec = Specializer {
                u_ord,
                is_split_unit,
                cand_idx,
                batch_code_to_func: &batch_code_to_func,
                all_small_callees: &all_small_callees,
                feedback,
                call_feedback_map,
                hot_receivers,
                site_label_seq: 0,
                call_ordinal: 0,
                needs_t2_target: false,
                needs_t2_obj: false,
                needs_t2_holder: false,
                needs_t2_shape: false,
                needs_t2_val: false,
                needs_t2_res_f: false,
                needs_t2_vals: [false, false],
                local_helpers: LocalHelperNeeds::default(),
                specialized_call_helpers: Vec::new(),
                cloned_callees: BTreeSet::new(),
                stat_prop_sites: 0,
                stat_hoisted_reads: 0,
                stat_negative_reads: 0,
                stat_call_sites: 0,
            };

            let mut root_cache = ReceiverCacheState::default();
            spec.rewrite_list(&mut body, &mut root_cache);
            if root_cache.has_any() && !list_ends_with_terminator(&body) {
                root_cache.flush_all(&mut body);
            }

            let entry_fn_name = format!("fs_t2_entry_{}", cand.code_idx);
            let mut main_fn = WatFunction::new(entry_fn_name.clone());
            main_fn.params = cand.params.clone();
            main_fn.results = cand.results.clone();
            for (ln, lty) in &cand.locals {
                main_fn.add_local_exact(ln.clone(), lty.clone());
            }
            if spec.needs_t2_target {
                main_fn.add_local_exact("$fs_t2_target", T::Anyref);
            }
            if spec.needs_t2_obj {
                main_fn.add_local_exact("$fs_t2_obj", T::ref_null("$Object"));
            }
            if spec.needs_t2_holder {
                main_fn.add_local_exact("$fs_t2_holder", T::ref_null("$Object"));
            }
            if spec.needs_t2_shape {
                main_fn.add_local_exact("$fs_t2_shape", T::I32);
            }
            if spec.needs_t2_val {
                main_fn.add_local_exact("$fs_t2_val", T::Anyref);
            }
            if spec.needs_t2_res_f {
                main_fn.add_local_exact("$fs_t2_res_f", T::F64);
            }
            for s in 0..2 {
                if spec.needs_t2_vals[s] {
                    main_fn.add_local_exact(vals_local(s), T::ref_null("$PropertyValuesArray"));
                }
            }
            main_fn.set_body(body);
            rename_wat_function(&mut main_fn, rmap);
            defined_fns.push(main_fn);

            batch_exports.push((code_export_name(cand.code_idx), entry_fn_name.clone()));
            if is_single_active_unit {
                batch_exports.push((entry_export_name(cand_idx), entry_fn_name.clone()));
            }
            if let Some((_, site)) = cand.frame_site {
                owned_frames.push((entry_fn_name, site));
            }

            let call_helpers = std::mem::take(&mut spec.specialized_call_helpers);
            for (hname, arity, fb_entry) in &call_helpers {
                let mut hfn = spec.build_call_site_helper(hname, *arity, fb_entry);
                rename_wat_function(&mut hfn, rmap);
                defined_fns.push(hfn);
            }

            all_cloned_callees.extend(spec.cloned_callees.iter().copied());
            all_local_helpers.merge(spec.local_helpers);
            total_prop_sites += spec.stat_prop_sites;
            total_hoisted_reads += spec.stat_hoisted_reads;
            total_negative_reads += spec.stat_negative_reads;
            total_call_sites += spec.stat_call_sites;
        }
    }

    if is_single_active_unit && active_units[0].1.len() == 1 {
        let fn_name = batch_exports[0].1.clone();
        batch_exports.push((ENTRY_EXPORT.to_owned(), fn_name));
    }

    // 6. Emit cloned cross-unit & intra-unit `SmallCalleeTemplate`s (`fs_t2_cloned_callee_{code}`).
    let mut emitted_clones: BTreeSet<i32> = BTreeSet::new();
    while let Some(&code) = all_cloned_callees
        .iter()
        .find(|c| !emitted_clones.contains(c))
    {
        emitted_clones.insert(code);
        if let Some((owner_u, tpl)) = all_small_callees.get(&code) {
            let owner_ord = uid_to_ord[&owner_u.unit_uid];
            let mut cbody = tpl.body.clone().into_list();
            rewrite_direct_calls_to_candidates(
                &mut cbody,
                &owner_u.sibling_candidates,
                Some(&unit_direct_renames[owner_ord]),
            );
            normalize_list_helpers(&mut cbody, &mut all_local_helpers, is_split_unit);
            let mut cf = WatFunction::new(format!("fs_t2_cloned_callee_{code}"));
            cf.params = tpl.params.clone();
            cf.results = tpl.results.clone();
            for (ln, lty) in &tpl.locals {
                cf.add_local_exact(ln.clone(), lty.clone());
            }
            cf.set_body(cbody);
            rename_wat_function(&mut cf, &rename_maps[owner_ord]);
            defined_fns.push(cf);
        }
    }

    // 7. Emit shared unit-local IC/callback/budget/length leaves ONCE across the entire Super-Module.
    if all_local_helpers.budget {
        defined_fns.extend(build_local_budget_functions());
    }
    if all_local_helpers.length_read {
        defined_fns.push(build_local_length_function(
            "fs_unit_length_read_at",
            "$fs_length_read_at",
            false,
        ));
    }
    if all_local_helpers.length_split {
        defined_fns.push(build_local_length_function(
            "fs_unit_length_split_at",
            "$fs_length_split_at",
            true,
        ));
    }
    if all_local_helpers.unit_read {
        defined_fns.push(crate::lookups::tier2_local_read_entry(false, false));
    }
    if all_local_helpers.unit_method {
        defined_fns.push(crate::lookups::tier2_local_read_entry(true, false));
    }
    if all_local_helpers.unit_array_method {
        defined_fns.push(crate::lookups::tier2_local_array_method_entry());
    }
    if all_local_helpers.unit_string_method {
        defined_fns.push(crate::lookups::tier2_local_string_method_entry());
    }
    if all_local_helpers.unit_split {
        defined_fns.push(crate::lookups::tier2_local_split_entry());
    }
    if all_local_helpers.unit_store {
        defined_fns.push(crate::lookups::tier2_local_store_entry(true));
    }
    if all_local_helpers.unit_store_other {
        defined_fns.push(crate::lookups::tier2_local_store_other_shape());
    }
    for arity in 0..4 {
        if all_local_helpers.unit_callbacks[arity] {
            defined_fns.push(crate::call_protocol::tier2_unit_callback(arity));
        }
    }

    // 8. Emit imports (`runtime` + per-owner `"offscript-tier2-owner[-<uid>]"`), used types, and exports.
    let defined_set: HashSet<String> = defined_fns
        .iter()
        .map(|f| format!("${}", f.name))
        .collect();
    let mut named_set = crate::units::FunctionNames::default();
    let mut func_uses = crate::units::FunctionNames::default();
    for f in &defined_fns {
        crate::units::function_names(f, &mut named_set);
        crate::units::function_references(&f.body.borrow(), &mut func_uses);
    }

    let mut sorted_names: Vec<String> = named_set.iter().cloned().collect();
    sorted_names.sort();

    let mut imports = String::new();
    let mut non_collecting_indices: Vec<u32> = Vec::new();
    let mut runtime_function_indices: Vec<u32> = Vec::new();
    let mut imported_func_idx = 0u32;

    if is_split_unit {
        let runtime_namespace = expected_rt_ns.as_deref().unwrap();
        let _ = writeln!(
            imports,
            "(import \"{runtime_namespace}\" \"memory\" (memory $memory 1))"
        );
        for name in &sorted_names {
            if !defined_set.contains(name) && func_uses.contains(name) {
                if let Some(imp_decl) = union_rt_functions.get(name) {
                    let _ = writeln!(
                        imports,
                        "(import \"{runtime_namespace}\" \"func/{}\" {imp_decl})",
                        &name[1..]
                    );
                    if union_non_collecting.contains(name) {
                        non_collecting_indices.push(imported_func_idx);
                    }
                    if !union_host_functions.contains(name) {
                        runtime_function_indices.push(imported_func_idx);
                    }
                    imported_func_idx += 1;
                } else if let Some((owner_mod, orig_bare, renamed_decl)) =
                    super_owner_functions.get(name)
                {
                    let _ = writeln!(
                        imports,
                        "(import \"{owner_mod}\" \"{EXPORT_PREFIX}f.{orig_bare}\" {renamed_decl})"
                    );
                    imported_func_idx += 1;
                }
            }
            if let Some(imp_decl) = union_rt_globals.get(name) {
                let _ = writeln!(
                    imports,
                    "(import \"{runtime_namespace}\" \"global/{}\" {imp_decl})",
                    &name[1..]
                );
            } else if let Some((owner_mod, orig_bare, renamed_decl)) =
                super_owner_globals.get(name)
            {
                let _ = writeln!(
                    imports,
                    "(import \"{owner_mod}\" \"{EXPORT_PREFIX}g.{orig_bare}\" {renamed_decl})"
                );
            }
            if let Some((len, sig)) = union_rt_tables.get(name) {
                let _ = writeln!(
                    imports,
                    "(import \"{runtime_namespace}\" \"table/{}\" (table {name} {len} (ref null {sig})))",
                    &name[1..]
                );
            }
            if let Some(tag_ty) = union_rt_tags.get(name) {
                let _ = writeln!(
                    imports,
                    "(import \"{runtime_namespace}\" \"tag/{}\" (tag {name} (type {tag_ty})))",
                    &name[1..]
                );
            }
        }
    } else if let OwnerLinkKind::WholeModule { tables, tags } = &active_units[0].0.link {
        let unit = &active_units[0].0;
        let _ = writeln!(
            imports,
            "(import \"{OWNER_IMPORT_MODULE}\" \"memory\" (memory $memory 1))"
        );
        for name in &sorted_names {
            if !defined_set.contains(name)
                && func_uses.contains(name)
                && let Some(imp_decl) = unit.owner_functions.get(name)
            {
                let _ = writeln!(
                    imports,
                    "(import \"{OWNER_IMPORT_MODULE}\" \"{EXPORT_PREFIX}f.{}\" {imp_decl})",
                    &name[1..]
                );
            }
            if let Some(imp_decl) = unit.owner_globals.get(name) {
                let _ = writeln!(
                    imports,
                    "(import \"{OWNER_IMPORT_MODULE}\" \"{EXPORT_PREFIX}g.{}\" {imp_decl})",
                    &name[1..]
                );
            }
            if let Some((len, sig)) = tables.get(name) {
                let _ = writeln!(
                    imports,
                    "(import \"{OWNER_IMPORT_MODULE}\" \"table/{}\" (table {name} {len} (ref null {sig})))",
                    &name[1..]
                );
            }
            if let Some(tag_ty) = tags.get(name) {
                let _ = writeln!(
                    imports,
                    "(import \"{OWNER_IMPORT_MODULE}\" \"tag/{}\" (tag {name} (type {tag_ty})))",
                    &name[1..]
                );
            }
        }
    }

    let mut type_roots: BTreeSet<String> = named_set.into_iter().collect();
    crate::units::identifiers(&imports, &mut type_roots);
    let used_types = used_type_groups(&super_types, &mut type_roots);

    let mut declarations = String::from("(module\n");
    declarations.push_str(&imports);
    for (idx, (_, text)) in super_types.iter().enumerate() {
        if used_types[idx] {
            declarations.push_str(text);
        }
    }
    for (exp_name, fn_name) in &batch_exports {
        let _ = writeln!(declarations, "(export \"{exp_name}\" (func ${fn_name}))");
    }
    declarations.push_str(")\n");

    let fn_refs: Vec<&WatFunction> = defined_fns.iter().collect();
    let mut wasm = match crate::encode::encode(&declarations, &fn_refs, &[], false) {
        Ok(bytes) => bytes,
        Err(_) => {
            let mut full_wat = declarations[..declarations.rfind(')').unwrap()].to_owned();
            for f in &defined_fns {
                full_wat.push_str(&f.to_string());
            }
            full_wat.push_str(")\n");
            let modernized = crate::exceptions::modernize(&full_wat)?;
            wat::parse_str(&modernized)?
        }
    };

    let frame_map: HashMap<&str, ((u64, u32), u32)> = owned_frames
        .iter()
        .map(|(k, v)| (k.as_str(), *v))
        .collect();
    wasm = crate::wasm_names::prune(wasm)?;
    wasm = crate::wasm_names::locate_frames(wasm, &frame_map)?;
    if has_branch_feedback || total_prop_sites != 0 || total_call_sites != 0 {
        let (branches, guards) = branch_hints::apply(&mut wasm)?;
        global_telemetry()
            .branch_hints
            .fetch_add(branches as u64, Ordering::Relaxed);
        global_telemetry()
            .guard_hints
            .fetch_add(guards as u64, Ordering::Relaxed);
    }

    if !non_collecting_indices.is_empty() {
        use wasm_encoder::Encode as _;
        let mut req_bytes = Vec::with_capacity(non_collecting_indices.len() * 4);
        for idx in non_collecting_indices {
            req_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        wasm.push(0);
        wasm_encoder::CustomSection {
            name: "offscript.non-collecting-imports.v1".into(),
            data: req_bytes.into(),
        }
        .encode(&mut wasm);
    }

    crate::units::one_instance_section(&mut wasm, &runtime_function_indices);

    global_telemetry()
        .coalesced_batches
        .fetch_add(1, Ordering::Relaxed);
    if participating_units.len() > 1 {
        global_telemetry()
            .super_modules
            .fetch_add(1, Ordering::Relaxed);
    }
    global_telemetry()
        .specialized_prop_sites
        .fetch_add(total_prop_sites, Ordering::Relaxed);
    global_telemetry()
        .hoisted_receiver_reads
        .fetch_add(total_hoisted_reads, Ordering::Relaxed);
    global_telemetry()
        .folded_negative_reads
        .fetch_add(total_negative_reads, Ordering::Relaxed);
    global_telemetry()
        .specialized_call_sites
        .fetch_add(total_call_sites, Ordering::Relaxed);

    Ok(wasm)
}

// ---------------------------------------------------------------------------
// Bounded Tier-2 Artifact Cache & Asynchronous Background Compiler Pool
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tier2BatchCacheKey {
    pub profile: u64,
    pub unit_uid: u64,
    pub batch_digest: [u8; 32],
}

pub type Tier2CacheKey = Tier2BatchCacheKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tier2BatchEntry {
    pub unit_uid: u64,
    pub cand_idx: u32,
    pub code_idx: u32,
    pub is_wide: bool,
    pub depends_on_watch_epoch: bool,
}

pub type CompiledTier2Entry = Tier2BatchEntry;

#[derive(Clone, Debug)]
pub struct CompiledTier2Batch {
    pub watch_epoch: i32,
    pub entries: Vec<Tier2BatchEntry>,
    pub bytes: Arc<[u8]>,
}

pub type Tier2Batch = CompiledTier2Batch;

#[derive(Default)]
struct BoundedArtifactCache {
    map: HashMap<Tier2BatchCacheKey, CompiledTier2Batch>,
    order: VecDeque<Tier2BatchCacheKey>,
    bytes: usize,
}

impl BoundedArtifactCache {
    fn get(&self, key: &Tier2BatchCacheKey) -> Option<CompiledTier2Batch> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: Tier2BatchCacheKey, val: CompiledTier2Batch) {
        if self.map.contains_key(&key) || val.bytes.len() > MAX_TIER2_CWASM_BYTES / 2 {
            return;
        }
        while (self.map.len() >= MAX_TIER2_CWASM_ENTRIES
            || self.bytes.saturating_add(val.bytes.len()) > MAX_TIER2_CWASM_BYTES)
            && let Some(old_k) = self.order.pop_front()
        {
            if let Some(old_v) = self.map.remove(&old_k) {
                self.bytes = self.bytes.saturating_sub(old_v.bytes.len());
            }
        }
        self.bytes += val.bytes.len();
        self.map.insert(key, val);
        self.order.push_back(key);
    }
}

fn artifact_cache() -> &'static Mutex<BoundedArtifactCache> {
    static CACHE: OnceLock<Mutex<BoundedArtifactCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BoundedArtifactCache::default()))
}

#[cfg(test)]
pub fn artifact_cache_stats() -> (usize, usize) {
    let g = artifact_cache().lock().unwrap_or_else(|e| e.into_inner());
    (g.map.len(), g.bytes)
}

// Only background compilations of hinted modules need this engine. Enabling
// hinting on the initial engine would bypass Wasmtime's pretranslation cache.
// branch_hints::apply places the section immediately after the Wasm header.
pub(crate) fn precompile(engine: &wasmtime::Engine, wasm: &[u8]) -> Result<Arc<[u8]>> {
    let hinted;
    let engine = if !engine.get_wasm_branch_hinting() && matches!(
        wasmparser::Parser::new(0).parse_all(wasm).nth(1),
        Some(Ok(wasmparser::Payload::CustomSection(s))) if s.name() == crate::branch_hints::SECTION
    ) {
        let mut config = engine.config().clone();
        config.wasm_branch_hinting(true);
        hinted = wasmtime::Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        &hinted
    } else {
        engine
    };
    let bytes = engine
        .precompile_module(wasm)
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    Ok(bytes.into())
}

pub type PrecompileFn = Arc<dyn Fn(&[u8]) -> Result<Arc<[u8]>> + Send + Sync>;

#[derive(Clone, Copy, Debug)]
pub struct RawCandidateWindow<'a> {
    pub cand_idx: u32,
    pub prop_window: &'a [u8],
    pub call_window: &'a [u8],
}

#[derive(Clone, Debug)]
pub struct RawSuperUnitWindow<'a> {
    pub unit_uid: u64,
    pub candidates: Vec<RawCandidateWindow<'a>>,
}

fn collect_direct_callees_in_list(list: &[W], out: &mut HashSet<String>) {
    for insn in list {
        match insn {
            W::Call(n) | W::ReturnCall(n) => {
                if n.starts_with("$fs_scalar_body_") {
                    out.insert(n.to_string());
                }
            }
            _ => crate::late_cleanup::for_each_list(insn, |nested| {
                collect_direct_callees_in_list(nested, out);
            }),
        }
    }
}

/// Harvest feedback across all currently hot candidates of `unit` and select a
/// profitable coalesced batch (`cand_idx -> Tier2Feedback`), or `None` if the
/// unit has no high-value specialization opportunities yet.
fn is_tier2_local_unit_leaf(name: &str) -> bool {
    matches!(
        name,
        "$fs_unit_read_at"
            | "$fs_unit_method_at"
            | "$fs_unit_array_method_at"
            | "$fs_unit_string_method_at"
            | "$fs_unit_split_at"
            | "$fs_unit_store_at"
            | "$fs_unit_store_other_shape"
            | "$fs_unit_length_read_at"
            | "$fs_unit_length_split_at"
            | "$fs_unit_callback0"
            | "$fs_unit_callback1"
            | "$fs_unit_callback2"
            | "$fs_unit_callback3"
            | "$fs_unit_call_enter"
            | "$fs_unit_call_leave"
            | "$fs_local_call_enter"
            | "$fs_local_call_leave"
    )
}

pub fn select_profitable_unit_batch(
    unit: &Tier2UnitTemplates,
    watch_epoch: i32,
    raw_candidates: &[RawCandidateWindow<'_>],
) -> Option<BTreeMap<u32, Tier2Feedback>> {
    let mut harvested: Vec<(u32, &Tier2CandidateTemplate, Tier2Feedback, u32)> =
        Vec::with_capacity(raw_candidates.len());
    for raw in raw_candidates {
        let Some(cand) = unit.candidate(raw.cand_idx) else {
            continue;
        };
        let fb = harvest_candidate_feedback(cand, watch_epoch, raw.prop_window, raw.call_window);
        if fb.is_empty() {
            continue;
        };
        let score = fb.candidate_score(unit, cand);
        if score > 0 {
            harvested.push((raw.cand_idx, cand, fb, score));
        }
    }
    if harvested.is_empty() {
        return None;
    }

    let is_split = matches!(unit.link, OwnerLinkKind::SplitUnit { .. });
    let min_anchor_score = if is_split { 6 } else { 4 };
    let mut admitted: BTreeSet<u32> = harvested
        .iter()
        .filter(|x| x.3 >= min_anchor_score)
        .map(|x| x.0)
        .collect();
    if admitted.is_empty() {
        return None;
    }

    // Fixed-point sibling closure: pull in any co-hot sibling (`score >= 2`)
    // directly or dynamically called by an already-admitted candidate so the
    // caller/callee pair shares one `vmctx` and inlines directly under Cranelift.
    if harvested.len() > admitted.len() {
        loop {
            let mut wanted_names: HashSet<String> = HashSet::new();
            let mut wanted_codes: HashSet<i32> = HashSet::new();
            for &(c_idx, cand, ref fb, _) in &harvested {
                if !admitted.contains(&c_idx) {
                    continue;
                }
                let body_list = cand.body.clone().into_list();
                collect_direct_callees_in_list(&body_list, &mut wanted_names);
                for cs in &fb.call_sites {
                    wanted_codes.insert(cs.primary_code);
                    if let Some(sec) = cs.secondary_code {
                        wanted_codes.insert(sec);
                    }
                }
            }
            let mut grew = false;
            for &(c_idx, cand, _, score) in &harvested {
                if score >= 2
                    && !admitted.contains(&c_idx)
                    && (wanted_codes.contains(&(cand.code_idx as i32))
                        || wanted_names.contains(&format!("${}", cand.func_name)))
                {
                    admitted.insert(c_idx);
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
    }

    let mut out = BTreeMap::new();
    for (c_idx, _, fb, _) in harvested {
        if admitted.contains(&c_idx) {
            out.insert(c_idx, fb);
        }
    }
    (!out.is_empty()).then_some(out)
}

#[inline]
fn mono_hoist_score(mono_own_sites: u32) -> u32 {
    if mono_own_sites >= 3 {
        (mono_own_sites - 2).min(2)
    } else {
        0
    }
}

fn filter_admissible_split_candidates(
    module: &WatModule,
    manifest: &crate::units::Manifest,
    scanned: &mut Vec<ScannedCandidate>,
) {
    if scanned.is_empty() {
        return;
    }
    for _pass in 0..2 {
        let cand_names: HashSet<String> = scanned
            .iter()
            .map(|c| format!("${}", c.func_name))
            .collect();
        let is_owner = |fname: &str| -> bool {
            let bare = fname.trim_start_matches('$');
            !is_self_contained_helper(bare)
                && !is_tier2_local_unit_leaf(fname)
                && !cand_names.contains(fname)
                && manifest.functions.get(fname).is_none()
                && module.get_function_exact(bare).is_some()
                && !module.is_frozen(bare)
        };
        let prev_len = scanned.len();
        scanned.retain_mut(|sc| {
            let Some(func) = module.get_function_exact(&sc.func_name) else {
                return false;
            };
            let body = func.body.borrow();
            let (mut out_calls, mut loop_calls) = (0u32, 0u32);
            let mut uniq_owners = HashSet::new();
            count_owner_calls_with(
                &body,
                &is_owner,
                false,
                &mut out_calls,
                &mut loop_calls,
                &mut uniq_owners,
            );
            let uniq_cnt = uniq_owners.len() as u32;
            let penalty = loop_calls
                .saturating_mul(6)
                .saturating_add(uniq_cnt.saturating_mul(2));
            let property_score = (sc.prop_sites.len() as u32).saturating_mul(4);
            let max_possible_score =
                property_score.saturating_add((sc.call_count as u32).saturating_mul(5));
            let can_anchor = max_possible_score >= penalty.saturating_add(6);
            let can_close = loop_calls == 0
                && uniq_cnt <= 6
                && out_calls <= 20
                && (sc.prop_sites.len() + sc.call_count) > 0;
            // Dynamic calls already collect target feedback. Extra probes
            // cost throughput when these callers remain in Tier 1. Reserve
            // them for potential property anchors without loop calls back
            // into the owner. All candidates still get IC specialization.
            if sc.call_count != 0 || loop_calls != 0 || !can_anchor {
                sc.branch_count = 0;
            }
            loop_calls < 6 && uniq_cnt < 12 && (can_anchor || can_close)
        });
        if scanned.len() == prev_len || scanned.is_empty() {
            break;
        }
    }
}

fn count_owner_calls_with(
    list: &[W],
    is_owner: &impl Fn(&str) -> bool,
    in_loop: bool,
    out_calls: &mut u32,
    loop_calls: &mut u32,
    uniq_owners: &mut HashSet<String>,
) {
    for insn in list {
        match insn {
            W::Call(n) | W::ReturnCall(n) => {
                let s = n.as_str();
                if !is_tier2_local_unit_leaf(s) && is_owner(s) {
                    uniq_owners.insert(s.to_owned());
                    if in_loop {
                        *loop_calls += 1;
                    } else {
                        *out_calls += 1;
                    }
                }
            }
            W::Identifier(raw) => {
                let mut words =
                    raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')'));
                while let Some(w) = words.next() {
                    if matches!(w, "call" | "return_call")
                        && let Some(s) = words.next()
                        && !is_tier2_local_unit_leaf(s)
                        && is_owner(s)
                    {
                        uniq_owners.insert(s.to_owned());
                        if in_loop {
                            *loop_calls += 1;
                        } else {
                            *out_calls += 1;
                        }
                    }
                }
            }
            W::Loop { instructions, .. } => {
                count_owner_calls_with(
                    &instructions.borrow(),
                    is_owner,
                    true,
                    out_calls,
                    loop_calls,
                    uniq_owners,
                );
            }
            _ => crate::late_cleanup::for_each_list(insn, |nested| {
                count_owner_calls_with(
                    nested,
                    is_owner,
                    in_loop,
                    out_calls,
                    loop_calls,
                    uniq_owners,
                );
            }),
        }
    }
}

struct HarvestedSuperCand {
    unit: Arc<Tier2UnitTemplates>,
    code_idx: i32,
    func_dollar_name: String,
    fb: Tier2Feedback,
    direct_callees: HashSet<String>,
    out_owner_calls: u32,
    uniq_owner_callees: u32,
    loop_owner_calls: u32,
    owner_call_penalty: u32,
    raw_prop_or_call_sites: usize,
    score: u32,
}

fn super_cand_calls(caller: &HarvestedSuperCand, callee: &HarvestedSuperCand) -> bool {
    (caller.unit.unit_uid == callee.unit.unit_uid
        && caller.direct_callees.contains(&callee.func_dollar_name))
        || caller.fb.call_sites.iter().any(|cs| {
            cs.primary_code == callee.code_idx || cs.secondary_code == Some(callee.code_idx)
        })
}

/// Harvest feedback across multiple hot units (`raw_units`) and registered modules
/// (`registered_unit_uids`), score cross-unit call & property IC profitability, and
/// compute a bidirectional call-graph closure for Super-Module Tier-2 fusion.
pub fn select_profitable_super_batch(
    watch_epoch: i32,
    raw_units: &[RawSuperUnitWindow<'_>],
    registered_unit_uids: &[u64],
) -> Option<Vec<(Arc<Tier2UnitTemplates>, BTreeMap<u32, Tier2Feedback>)>> {
    if raw_units.is_empty() {
        return None;
    }

    let mut resolved_raw_units: Vec<(&RawSuperUnitWindow<'_>, Arc<Tier2UnitTemplates>)> =
        Vec::with_capacity(raw_units.len());
    let mut expected_split_ns: Option<String> = None;
    let mut whole_uid: Option<u64> = None;

    for raw_u in raw_units {
        let Some(tpl) = lookup_unit_templates(raw_u.unit_uid) else {
            continue;
        };
        match &tpl.link {
            OwnerLinkKind::WholeModule { .. } => {
                if resolved_raw_units.is_empty() {
                    whole_uid = Some(tpl.unit_uid);
                    resolved_raw_units.push((raw_u, tpl));
                } else if whole_uid == Some(tpl.unit_uid) {
                    resolved_raw_units.push((raw_u, tpl));
                }
            }
            OwnerLinkKind::SplitUnit {
                runtime_namespace, ..
            } => {
                if whole_uid.is_some() {
                    continue;
                }
                match &expected_split_ns {
                    None => {
                        expected_split_ns = Some(runtime_namespace.clone());
                        resolved_raw_units.push((raw_u, tpl));
                    }
                    Some(ns) if ns == runtime_namespace => {
                        resolved_raw_units.push((raw_u, tpl));
                    }
                    Some(_) => {}
                }
            }
        }
    }
    if resolved_raw_units.is_empty() {
        return None;
    }

    let is_split = whole_uid.is_none();
    let mut harvested_map: BTreeMap<(u64, u32), HarvestedSuperCand> = BTreeMap::new();
    let mut hot_code_owner: HashMap<i32, (u64, u32)> = HashMap::new();
    let mut small_code_owner: HashMap<i32, u64> = HashMap::new();

    for &(raw_u, ref unit) in &resolved_raw_units {
        for &sc_code in unit.small_callees.keys() {
            small_code_owner.entry(sc_code).or_insert(unit.unit_uid);
        }
        for raw_c in &raw_u.candidates {
            let Some(cand) = unit.candidate(raw_c.cand_idx) else {
                continue;
            };
            let fb = harvest_candidate_feedback(
                cand,
                watch_epoch,
                raw_c.prop_window,
                raw_c.call_window,
            );
            if fb.is_empty() {
                continue;
            }
            let body_list = cand.body.clone().into_list();
            let mut direct_callees = HashSet::new();
            collect_direct_callees_in_list(&body_list, &mut direct_callees);
            let (mut out_owner_calls, mut loop_owner_calls) = (0u32, 0u32);
            let mut uniq_owners = HashSet::new();
            if is_split && !unit.owner_functions.is_empty() {
                count_owner_calls_with(
                    &body_list,
                    &|s| unit.owner_functions.contains_key(s),
                    false,
                    &mut out_owner_calls,
                    &mut loop_owner_calls,
                    &mut uniq_owners,
                );
            }
            let uniq_owner_callees = uniq_owners.len() as u32;
            let owner_call_penalty = loop_owner_calls
                .saturating_mul(6)
                .saturating_add(uniq_owner_callees.saturating_mul(2));
            let raw_prop_or_call_sites = fb.prop_sites.len() + fb.call_sites.len();
            let code_i32 = cand.code_idx as i32;
            hot_code_owner.insert(code_i32, (unit.unit_uid, raw_c.cand_idx));
            harvested_map.insert(
                (unit.unit_uid, raw_c.cand_idx),
                HarvestedSuperCand {
                    unit: unit.clone(),
                    code_idx: code_i32,
                    func_dollar_name: format!("${}", cand.func_name),
                    fb,
                    direct_callees,
                    out_owner_calls,
                    uniq_owner_callees,
                    loop_owner_calls,
                    owner_call_penalty,
                    raw_prop_or_call_sites,
                    score: 0,
                },
            );
        }
    }

    if harvested_map.is_empty() {
        return None;
    }

    if let Some(ref ns) = expected_split_ns {
        for &uid in registered_unit_uids {
            if let Some(tpl) = lookup_unit_templates(uid)
                && let OwnerLinkKind::SplitUnit {
                    runtime_namespace, ..
                } = &tpl.link
                && runtime_namespace == ns
            {
                for &sc_code in tpl.small_callees.keys() {
                    small_code_owner.entry(sc_code).or_insert(tpl.unit_uid);
                }
            }
        }
    }

    let min_anchor_score = if is_split { 6 } else { 4 };

    // Fixed-point scoring: a cross-unit or intra-unit hot call target (`hot_code_owner`)
    // only yields a direct-call fusion benefit if that target can actually be admitted
    // (either as an anchor `score >= min_anchor_score` or through bounded owner-call closure).
    let mut viable_hot_codes: HashSet<i32> = hot_code_owner.keys().copied().collect();
    for _pass in 0..3 {
        let mut next_viable: HashSet<i32> = HashSet::with_capacity(viable_hot_codes.len());
        for hc in harvested_map.values_mut() {
            let unit_uid = hc.unit.unit_uid;
            let mut score = 0u32;
            let mut mono_own_sites = 0u32;
            for pfb in hc.fb.prop_sites.values() {
                match pfb {
                    SiteFeedback::OwnData { secondaries, .. } => {
                        if !secondaries.is_empty() {
                            score += 4;
                        } else {
                            mono_own_sites += 1;
                        }
                    }
                    SiteFeedback::NegativeAbsence { .. } | SiteFeedback::InheritedData { .. } => {
                        score += 4;
                    }
                }
            }
            score += mono_hoist_score(mono_own_sites);
            for c in &hc.fb.call_sites {
                let codes = [Some(c.primary_code), c.secondary_code];
                let has_cross_unit = codes.into_iter().flatten().any(|code| {
                    small_code_owner.get(&code).is_some_and(|&u| u != unit_uid)
                        || (viable_hot_codes.contains(&code)
                            && hot_code_owner
                                .get(&code)
                                .is_some_and(|&(u, _)| u != unit_uid))
                });
                let has_same_small = codes
                    .into_iter()
                    .flatten()
                    .any(|code| small_code_owner.get(&code) == Some(&unit_uid));
                let has_same_hot = codes.into_iter().flatten().any(|code| {
                    viable_hot_codes.contains(&code)
                        && hot_code_owner
                            .get(&code)
                            .is_some_and(|&(u, _)| u == unit_uid)
                });
                if has_cross_unit {
                    score += 5;
                } else if has_same_small || c.secondary_code.is_some() {
                    score += 4;
                } else if has_same_hot {
                    score += 1;
                }
            }
            score = score.saturating_sub(hc.owner_call_penalty);
            hc.score = score;
            if score >= min_anchor_score
                || (hc.loop_owner_calls == 0
                    && hc.uniq_owner_callees <= 6
                    && hc.out_owner_calls <= 20
                    && hc.raw_prop_or_call_sites > 0)
            {
                next_viable.insert(hc.code_idx);
            }
        }
        if next_viable.len() == viable_hot_codes.len() {
            break;
        }
        viable_hot_codes = next_viable;
    }
    let mut admitted: BTreeSet<(u64, u32)> = BTreeSet::new();
    let mut max_anchor_score = 0u32;
    for (&key, hc) in &harvested_map {
        if hc.score >= min_anchor_score {
            admitted.insert(key);
            max_anchor_score = max_anchor_score.max(hc.score);
        }
    }
    if admitted.is_empty() {
        return None;
    }

    // Bidirectional cross-unit fixed-point closure (downward + upward):
    // Only pull connected siblings/cross-unit helpers that have zero loop owner calls,
    // bounded owner call footprint, and either downward reachability from an admitted
    // caller (`uniq <= 6, out <= 20`) or upward reachability with net score `>= 2` (`uniq <= 4`).
    if harvested_map.len() > admitted.len() {
        loop {
            let mut newly_admitted: Vec<(u64, u32)> = Vec::new();
            for (&key_b, hc_b) in &harvested_map {
                if admitted.contains(&key_b)
                    || hc_b.loop_owner_calls > 0
                    || hc_b.uniq_owner_callees > 6
                    || hc_b.out_owner_calls > 20
                    || hc_b.raw_prop_or_call_sites == 0
                {
                    continue;
                }
                let downward = admitted
                    .iter()
                    .any(|key_a| super_cand_calls(&harvested_map[key_a], hc_b));
                let upward = !downward
                    && hc_b.uniq_owner_callees <= 4
                    && admitted
                        .iter()
                        .any(|key_a| super_cand_calls(hc_b, &harvested_map[key_a]));
                if downward || (upward && hc_b.score >= 2) {
                    newly_admitted.push(key_b);
                }
            }
            if newly_admitted.is_empty() {
                break;
            }
            admitted.extend(newly_admitted);
        }
    }

    let distinct_units: BTreeSet<u64> = admitted.iter().map(|&(u, _)| u).collect();
    let total_admitted_score: u32 = admitted.iter().map(|k| harvested_map[k].score).sum();
    if distinct_units.len() > 1 && max_anchor_score < 8 && total_admitted_score < 10 {
        return None;
    }

    let mut grouped: BTreeMap<u64, (Arc<Tier2UnitTemplates>, BTreeMap<u32, Tier2Feedback>)> =
        BTreeMap::new();
    for (key, hc) in harvested_map {
        if admitted.contains(&key) {
            let entry = grouped
                .entry(key.0)
                .or_insert_with(|| (hc.unit, BTreeMap::new()));
            entry.1.insert(key.1, hc.fb);
        }
    }

    (!grouped.is_empty()).then(|| grouped.into_values().collect())
}

pub fn compute_batch_digest(entries: &BTreeMap<u32, Tier2Feedback>) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"offscript-live-tier2-batch-v2\0");
    h.update((entries.len() as u32).to_le_bytes());
    for (&cand_idx, fb) in entries {
        h.update(cand_idx.to_le_bytes());
        h.update(fb.digest());
    }
    h.finalize().into()
}

pub fn compute_super_batch_digest(
    selected_units: &[(Arc<Tier2UnitTemplates>, BTreeMap<u32, Tier2Feedback>)],
) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"offscript-live-tier2-super-batch-v1\0");
    h.update((selected_units.len() as u32).to_le_bytes());
    for (unit, entries) in selected_units {
        h.update(unit.unit_uid.to_le_bytes());
        h.update((entries.len() as u32).to_le_bytes());
        for (&cand_idx, fb) in entries {
            h.update(cand_idx.to_le_bytes());
            h.update(fb.digest());
        }
    }
    h.finalize().into()
}

fn compute_super_uid_hash(
    selected_units: &[(Arc<Tier2UnitTemplates>, BTreeMap<u32, Tier2Feedback>)],
) -> u64 {
    if selected_units.len() == 1 {
        return selected_units[0].0.unit_uid;
    }
    let mut h = Sha256::new();
    h.update(b"offscript-tier2-super-uid-v1\0");
    h.update((selected_units.len() as u32).to_le_bytes());
    for (unit, _) in selected_units {
        h.update(unit.unit_uid.to_le_bytes());
    }
    let d = h.finalize();
    let raw = u64::from_le_bytes(d[..8].try_into().unwrap());
    if raw == 0 { 1 } else { raw }
}

struct BgJob {
    key: Tier2BatchCacheKey,
    units_entries: Vec<(Arc<Tier2UnitTemplates>, BTreeMap<u32, Tier2Feedback>)>,
    extra_registered_units: Vec<Arc<Tier2UnitTemplates>>,
    watch_epoch: i32,
    precompile: PrecompileFn,
}

struct BgPoolState {
    in_flight: HashSet<Tier2BatchCacheKey>,
    failed: HashSet<Tier2BatchCacheKey>,
}

struct Tier2BgPool {
    state: Mutex<BgPoolState>,
    #[cfg(not(target_arch = "wasm32"))]
    tx: std::sync::mpsc::SyncSender<BgJob>,
}

fn bg_pool() -> &'static Arc<Tier2BgPool> {
    static POOL: OnceLock<Arc<Tier2BgPool>> = OnceLock::new();
    POOL.get_or_init(|| crate::affinity::unpinned(|| {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (tx, rx) = std::sync::mpsc::sync_channel::<BgJob>(MAX_IN_FLIGHT_TIER2_JOBS);
            let rx = Arc::new(Mutex::new(rx));
            let pool = Arc::new(Tier2BgPool {
                state: Mutex::new(BgPoolState {
                    in_flight: HashSet::new(),
                    failed: HashSet::new(),
                }),
                tx,
            });
            // Spawn 2 bounded background compiler threads (Cranelift + Wasm lowering).
            for worker_id in 0..2 {
                let rx_clone = rx.clone();
                let pool_clone = pool.clone();
                let _ = std::thread::Builder::new()
                    .name(format!("offscript-tier2-bg-{worker_id}"))
                    .stack_size(8 * 1024 * 1024)
                    .spawn(move || {
                        loop {
                            let job = {
                                let guard = rx_clone.lock().unwrap_or_else(|e| e.into_inner());
                                match guard.recv() {
                                    Ok(j) => j,
                                    Err(_) => break,
                                }
                            };
                            run_bg_job(&pool_clone, job);
                        }
                    });
            }
            pool
        }
        #[cfg(target_arch = "wasm32")]
        {
            Arc::new(Tier2BgPool {
                state: Mutex::new(BgPoolState {
                    in_flight: HashSet::new(),
                    failed: HashSet::new(),
                }),
            })
        }
    }))
}

fn run_bg_job(pool: &Tier2BgPool, job: BgJob) {
    let res = (|| -> Result<CompiledTier2Batch> {
        let total_cands: usize = job.units_entries.iter().map(|(_, e)| e.len()).sum();
        let mut compiled_entries = Vec::with_capacity(total_cands);
        for (unit, entries) in &job.units_entries {
            for (&cand_idx, fb) in entries {
                let cand = unit
                    .candidate(cand_idx)
                    .context("missing tier2 candidate")?;
                compiled_entries.push(Tier2BatchEntry {
                    unit_uid: unit.unit_uid,
                    cand_idx,
                    code_idx: cand.code_idx,
                    is_wide: cand.is_wide,
                    depends_on_watch_epoch: fb.depends_on_watch_epoch,
                });
            }
        }
        let wasm = specialize_super_batch_wasm(&job.units_entries, &job.extra_registered_units)?;
        let compiled = (job.precompile)(&wasm)?;
        Ok(CompiledTier2Batch {
            watch_epoch: job.watch_epoch,
            entries: compiled_entries,
            bytes: compiled,
        })
    })();

    match res {
        Ok(art) => {
            global_telemetry()
                .background_compiles
                .fetch_add(1, Ordering::Relaxed);
            artifact_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(job.key, art);
            let mut st = pool.state.lock().unwrap_or_else(|e| e.into_inner());
            st.in_flight.remove(&job.key);
        }
        Err(_e) => {
            let mut st = pool.state.lock().unwrap_or_else(|e| e.into_inner());
            st.in_flight.remove(&job.key);
            if st.failed.len() >= 256 {
                st.failed.clear();
            }
            st.failed.insert(job.key);
        }
    }
}

pub enum SubmitBatchOutcome {
    /// Already compiled in cache! Zero wait needed.
    Ready(CompiledTier2Batch),
    /// Enqueued on background worker thread; poll on future turn boundaries.
    Pending(Tier2BatchCacheKey),
    /// Nothing profitable observed in IC cells (cold/megamorphic/1-read mono) or queue full.
    Skipped,
}

fn dispatch_or_cache_bg_job(
    key: Tier2BatchCacheKey,
    units_entries: Vec<(Arc<Tier2UnitTemplates>, BTreeMap<u32, Tier2Feedback>)>,
    extra_registered_units: Vec<Arc<Tier2UnitTemplates>>,
    watch_epoch: i32,
    precompile: PrecompileFn,
) -> SubmitBatchOutcome {
    if let Some(hit) = artifact_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
    {
        global_telemetry()
            .cache_hits
            .fetch_add(1, Ordering::Relaxed);
        return SubmitBatchOutcome::Ready(hit);
    }

    let pool = bg_pool();
    {
        let mut st = pool.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.failed.contains(&key) {
            return SubmitBatchOutcome::Skipped;
        }
        if st.in_flight.contains(&key) {
            global_telemetry()
                .cache_hits
                .fetch_add(1, Ordering::Relaxed);
            return SubmitBatchOutcome::Pending(key);
        }
        if st.in_flight.len() >= MAX_IN_FLIGHT_TIER2_JOBS {
            return SubmitBatchOutcome::Skipped;
        }
        st.in_flight.insert(key);
    }

    let job = BgJob {
        key,
        units_entries,
        extra_registered_units,
        watch_epoch,
        precompile,
    };

    #[cfg(not(target_arch = "wasm32"))]
    {
        match pool.tx.try_send(job) {
            Ok(()) => SubmitBatchOutcome::Pending(key),
            Err(_) => {
                pool.state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .in_flight
                    .remove(&key);
                SubmitBatchOutcome::Skipped
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        run_bg_job(pool, job);
        match artifact_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
        {
            Some(art) => SubmitBatchOutcome::Ready(art),
            None => SubmitBatchOutcome::Skipped,
        }
    }
}

/// Submit a coalesced unit-level Tier-2 specialization request across `raw_candidates`.
/// Never blocks on Cranelift compilation (returns `Ready` on cache hit or `Pending` in `< 2 µs`).
pub fn submit_tier2_batch_job(
    profile: u64,
    unit_uid: u64,
    watch_epoch: i32,
    raw_candidates: &[RawCandidateWindow<'_>],
    precompile: PrecompileFn,
) -> SubmitBatchOutcome {
    if raw_candidates.is_empty() {
        return SubmitBatchOutcome::Skipped;
    }
    global_telemetry()
        .feedback_submissions
        .fetch_add(1, Ordering::Relaxed);
    let Some(unit) = lookup_unit_templates(unit_uid) else {
        return SubmitBatchOutcome::Skipped;
    };
    let Some(entries) = select_profitable_unit_batch(&unit, watch_epoch, raw_candidates) else {
        return SubmitBatchOutcome::Skipped;
    };

    let key = Tier2BatchCacheKey {
        profile,
        unit_uid,
        batch_digest: compute_batch_digest(&entries),
    };
    dispatch_or_cache_bg_job(
        key,
        vec![(unit, entries)],
        Vec::new(),
        watch_epoch,
        precompile,
    )
}

/// Submit a cross-unit Super-Module Tier-2 specialization request across `raw_units`
/// and `registered_unit_uids`, sharing the bounded 16 MiB `BoundedArtifactCache` and `Tier2BgPool`.
pub fn submit_tier2_super_job(
    profile: u64,
    watch_epoch: i32,
    raw_units: &[RawSuperUnitWindow<'_>],
    registered_unit_uids: &[u64],
    precompile: PrecompileFn,
) -> SubmitBatchOutcome {
    submit_tier2_super_job_dedup(
        profile,
        watch_epoch,
        raw_units,
        registered_unit_uids,
        None,
        precompile,
    )
    .1
}

/// Like [`submit_tier2_super_job`], but skips re-emitting an already-installed
/// `(watch_epoch, Tier2BatchCacheKey)` for the calling VM on Wave-2 re-harvests
/// and returns `(Some(key), outcome)` when a profitable batch was selected.
pub fn submit_tier2_super_job_dedup(
    profile: u64,
    watch_epoch: i32,
    raw_units: &[RawSuperUnitWindow<'_>],
    registered_unit_uids: &[u64],
    already_installed: Option<(i32, Tier2BatchCacheKey)>,
    precompile: PrecompileFn,
) -> (Option<Tier2BatchCacheKey>, SubmitBatchOutcome) {
    if raw_units.iter().all(|u| u.candidates.is_empty()) {
        return (None, SubmitBatchOutcome::Skipped);
    }
    global_telemetry()
        .feedback_submissions
        .fetch_add(1, Ordering::Relaxed);
    let Some(selected_units) =
        select_profitable_super_batch(watch_epoch, raw_units, registered_unit_uids)
    else {
        return (None, SubmitBatchOutcome::Skipped);
    };

    let key = Tier2BatchCacheKey {
        profile,
        unit_uid: compute_super_uid_hash(&selected_units),
        batch_digest: compute_super_batch_digest(&selected_units),
    };
    if already_installed == Some((watch_epoch, key)) {
        return (None, SubmitBatchOutcome::Skipped);
    }

    let active_uids: HashSet<u64> = selected_units.iter().map(|(u, _)| u.unit_uid).collect();
    let expected_ns = selected_units.first().and_then(|(u, _)| match &u.link {
        OwnerLinkKind::SplitUnit {
            runtime_namespace, ..
        } => Some(runtime_namespace.as_str()),
        OwnerLinkKind::WholeModule { .. } => None,
    });
    let mut extra_map: BTreeMap<u64, Arc<Tier2UnitTemplates>> = BTreeMap::new();
    if let Some(ns) = expected_ns {
        for uid in registered_unit_uids
            .iter()
            .copied()
            .chain(raw_units.iter().map(|ru| ru.unit_uid))
        {
            if !active_uids.contains(&uid)
                && !extra_map.contains_key(&uid)
                && let Some(tpl) = lookup_unit_templates(uid)
                && matches!(
                    &tpl.link,
                    OwnerLinkKind::SplitUnit {
                        runtime_namespace,
                        ..
                    } if runtime_namespace == ns
                )
            {
                extra_map.insert(uid, tpl);
            }
        }
    }
    let extra_registered_units: Vec<Arc<Tier2UnitTemplates>> = extra_map.into_values().collect();

    let outcome = dispatch_or_cache_bg_job(
        key,
        selected_units,
        extra_registered_units,
        watch_epoch,
        precompile,
    );
    (Some(key), outcome)
}

pub enum PollBatchOutcome {
    Ready(CompiledTier2Batch),
    Pending,
    Failed,
}

pub fn poll_tier2_batch_job(key: &Tier2BatchCacheKey) -> PollBatchOutcome {
    if let Some(hit) = artifact_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(key)
    {
        return PollBatchOutcome::Ready(hit);
    }
    let st = bg_pool().state.lock().unwrap_or_else(|e| e.into_inner());
    if st.in_flight.contains(key) {
        PollBatchOutcome::Pending
    } else {
        PollBatchOutcome::Failed
    }
}

// ---------------------------------------------------------------------------
// Host Userspace (`Store<Host>` / `offscript serve`) Live Tier-2 Harness
// ---------------------------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
struct HostRawCandDesc {
    cand_idx: u32,
    prop_base: u32,
    prop_len: u16,
    call_base: u32,
    call_len: u16,
}

#[cfg(not(target_arch = "wasm32"))]
struct HostInstalledCand {
    epoch_resets: u8,
    tier1_func: Option<wasmtime::Func>,
    watch_epoch: i32,
    depends_on_watch_epoch: bool,
}

#[cfg(not(target_arch = "wasm32"))]
struct HostTier2State {
    unit_uid: u64,
    ctrl_addr: u32,
    profile: u64,
    memory: wasmtime::Memory,
    watch_epoch_global: Option<wasmtime::Global>,
    scalar_table: wasmtime::Table,
    wide_table: Option<wasmtime::Table>,
    epoch_deps: u32,
    hot_set: Vec<HostRawCandDesc>,
    dirty: bool,
    rebuilds: u8,
    in_flight: Option<Tier2BatchCacheKey>,
    installed: HashMap<u32, HostInstalledCand>,
    kept_instances: Vec<wasmtime::Instance>,
}

/// Attach automatic turn-boundary Tier-2 specialization to a userspace whole-program
/// `Instance` (`offscript serve` / `host::initialize_with_deadline`) when it exports
/// `offscript.tier2.ctrl`, `offscript.tier2.uid`, and `offscript.tier2.hook`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn enable_host_whole(
    store: &mut wasmtime::Store<crate::host::Host>,
    instance: wasmtime::Instance,
) -> wasmtime::Result<()> {
    let Some(ctrl_g) = instance.get_global(&mut *store, CTRL_EXPORT) else {
        return Ok(());
    };
    let Some(uid_g) = instance.get_global(&mut *store, UID_EXPORT) else {
        return Ok(());
    };
    let Some(hook_g) = instance.get_global(&mut *store, HOOK_EXPORT) else {
        return Ok(());
    };
    let Some(memory) = instance.get_memory(&mut *store, "memory") else {
        return Ok(());
    };
    let Some(scalar_table) = instance.get_table(&mut *store, "table/fs_scalar_code_table") else {
        return Ok(());
    };
    let wide_table = instance.get_table(&mut *store, "table/fs_wide_code_table");
    let watch_epoch_global = instance.get_global(&mut *store, "global/fs_watch_epoch");
    let Some(ctrl_addr) = ctrl_g.get(&mut *store).i32().map(|v| v as u32) else {
        return Ok(());
    };
    let Some(unit_uid) = uid_g.get(&mut *store).i64().map(|v| v as u64) else {
        return Ok(());
    };
    if lookup_unit_templates(unit_uid).is_none() {
        return Ok(());
    }

    let engine = store.engine().clone();
    let profile = {
        let mut h = Sha256::new();
        h.update(b"host-engine-tier2\0");
        h.update(crate::units::engine_hash(&engine).to_le_bytes());
        let d = h.finalize();
        u64::from_le_bytes(d[..8].try_into().unwrap()) | (1u64 << 60)
    };
    let state = Arc::new(Mutex::new(HostTier2State {
        unit_uid,
        ctrl_addr,
        profile,
        memory,
        watch_epoch_global,
        scalar_table,
        wide_table,
        epoch_deps: 0,
        hot_set: Vec::new(),
        dirty: false,
        rebuilds: 0,
        in_flight: None,
        installed: HashMap::new(),
        kept_instances: Vec::new(),
    }));

    let hook_fn = wasmtime::Func::wrap(
        &mut *store,
        move |mut caller: wasmtime::Caller<'_, crate::host::Host>| -> wasmtime::Result<()> {
            poll_host_whole_turn(&mut caller, instance, &state)
        },
    );
    hook_g.set(&mut *store, wasmtime::Val::FuncRef(Some(hook_fn)))?;
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn poll_host_whole_turn(
    caller: &mut wasmtime::Caller<'_, crate::host::Host>,
    owner_inst: wasmtime::Instance,
    state_mutex: &Arc<Mutex<HostTier2State>>,
) -> wasmtime::Result<()> {
    let mut batch_to_install: Option<CompiledTier2Batch> = None;
    let scalar_table;
    let wide_table;
    let engine = caller.engine().clone();

    {
        let mut st = state_mutex.lock().unwrap_or_else(|e| e.into_inner());
        let ctrl = st.ctrl_addr as usize;
        let memory = st.memory;
        let epoch_global = st.watch_epoch_global;
        scalar_table = st.scalar_table;
        wide_table = st.wide_table;

        // Fast steady-state return: 0 epoch deps, 0 in-flight/dirty batches, empty ring (`< 10 ns`).
        let (ring_w_init, ring_r_init) = {
            let data = memory.data(&*caller);
            (
                read_i32_le(data, ctrl).unwrap_or(0) as u32,
                read_i32_le(data, ctrl + 4).unwrap_or(0) as u32,
            )
        };
        if st.epoch_deps == 0
            && st.in_flight.is_none()
            && !st.dirty
            && ring_w_init == ring_r_init
        {
            return Ok(());
        }

        let watch_epoch = epoch_global
            .and_then(|g| g.get(&mut *caller).i32())
            .unwrap_or(0);

        // 0. Check if `$fs_watch_epoch` drifted on any epoch-dependent installed candidate.
        if st.epoch_deps > 0 {
            let epoch_drifted = st.installed.values().any(|inst| {
                inst.depends_on_watch_epoch
                    && inst.watch_epoch != watch_epoch
                    && inst.epoch_resets < MAX_TIER2_VERSIONS_PER_FUNC
            });
            if epoch_drifted && let Some(tpl) = lookup_unit_templates(st.unit_uid) {
                let mut reset_cands = Vec::new();
                let mut dec_deps = 0u32;
                for (&cand_idx, inst) in &mut st.installed {
                    if inst.epoch_resets < MAX_TIER2_VERSIONS_PER_FUNC {
                        inst.epoch_resets = inst.epoch_resets.saturating_add(1);
                        if inst.depends_on_watch_epoch {
                            inst.depends_on_watch_epoch = false;
                            dec_deps = dec_deps.saturating_add(1);
                        }
                        reset_cands.push((cand_idx, inst.tier1_func));
                    }
                }
                st.epoch_deps = st.epoch_deps.saturating_sub(dec_deps);
                for (cand_idx, tier1_fn) in reset_cands {
                    if let (Some(cand), Some(f)) = (tpl.candidate(cand_idx), tier1_fn) {
                        let target_tbl = if cand.is_wide {
                            wide_table
                        } else {
                            Some(scalar_table)
                        };
                        if let Some(tbl) = target_tbl {
                            let _ = tbl.set(
                                &mut *caller,
                                u64::from(cand.code_idx),
                                wasmtime::Ref::Func(Some(f)),
                            );
                        }
                    }
                    let c_off = ctrl + (CTRL_CANDS_OFFSET as usize) + (cand_idx as usize) * 8;
                    if let Some(slice) = memory.data_mut(&mut *caller).get_mut(c_off..c_off + 8) {
                        slice.fill(0);
                    }
                }
                st.hot_set.clear();
                st.dirty = false;
                st.in_flight = None;
                st.rebuilds = 0;
            }
        }

        // 1. Poll in-flight background batch job.
        if let Some(key) = st.in_flight {
            match poll_tier2_batch_job(&key) {
                PollBatchOutcome::Ready(batch) => {
                    st.in_flight = None;
                    batch_to_install = Some(batch);
                }
                PollBatchOutcome::Pending => {}
                PollBatchOutcome::Failed => {
                    st.in_flight = None;
                }
            }
        }

        // 2. Drain any newly hot candidates from the linear-memory ring into `st.hot_set`.
        let (ring_w, mut ring_r) = {
            let data = memory.data(&*caller);
            let w = read_i32_le(data, ctrl).unwrap_or(0) as u32;
            let r = read_i32_le(data, ctrl + 4).unwrap_or(0) as u32;
            (w, r)
        };
        while ring_r != ring_w {
            let slot_off =
                ctrl + (CTRL_HEADER_BYTES as usize) + ((ring_r & RING_MASK) as usize) * 16;
            let entry = {
                let data = memory.data(&*caller);
                (
                    read_i32_le(data, slot_off).unwrap_or(-1),
                    read_i32_le(data, slot_off + 4).unwrap_or(0) as u32,
                    read_i32_le(data, slot_off + 8).unwrap_or(0) as u32,
                    read_i32_le(data, slot_off + 12).unwrap_or(0) as u32,
                )
            };
            ring_r = ring_r.wrapping_add(1);
            if entry.0 < 0 {
                continue;
            }
            let cand_idx = entry.0 as u32;
            let cur_resets = st.installed.get(&cand_idx).map_or(0, |c| c.epoch_resets);
            if cur_resets >= MAX_TIER2_VERSIONS_PER_FUNC {
                continue;
            }
            let desc = HostRawCandDesc {
                cand_idx,
                prop_base: entry.1,
                prop_len: (entry.2 & 0xffff) as u16,
                call_len: (entry.2 >> 16) as u16,
                call_base: entry.3,
            };
            if let Some(existing) = st.hot_set.iter_mut().find(|d| d.cand_idx == cand_idx) {
                *existing = desc;
            } else if st.hot_set.len() < MAX_TIER2_CANDIDATES {
                st.hot_set.push(desc);
            }
            st.dirty = true;
        }

        // 3. If dirty, no batch currently in flight, and within rebuild cap, submit coalesced batch!
        if st.dirty
            && st.in_flight.is_none()
            && batch_to_install.is_none()
            && st.rebuilds < MAX_UNIT_BATCH_REBUILDS
        {
            st.dirty = false;
            let data = memory.data(&*caller);
            let mut raw_wins: Vec<RawCandidateWindow<'_>> = Vec::with_capacity(st.hot_set.len());
            for d in &st.hot_set {
                let pb = d.prop_base as usize;
                let pl = d.prop_len as usize;
                let cb = d.call_base as usize;
                let cl = d.call_len as usize;
                let pw = data.get(pb..pb.saturating_add(pl)).unwrap_or(&[]);
                let cw = data.get(cb..cb.saturating_add(cl)).unwrap_or(&[]);
                raw_wins.push(RawCandidateWindow {
                    cand_idx: d.cand_idx,
                    prop_window: pw,
                    call_window: cw,
                });
            }
            let eng = engine.clone();
            let precompile: PrecompileFn = Arc::new(move |wasm| precompile(&eng, wasm));
            match submit_tier2_batch_job(
                st.profile,
                st.unit_uid,
                watch_epoch,
                &raw_wins,
                precompile,
            ) {
                SubmitBatchOutcome::Ready(batch) => batch_to_install = Some(batch),
                SubmitBatchOutcome::Pending(key) => st.in_flight = Some(key),
                SubmitBatchOutcome::Skipped => {}
            }
        } else if st.rebuilds >= MAX_UNIT_BATCH_REBUILDS {
            st.dirty = false;
        }

        // Update `ring_read` and `in_flight_flag` in linear memory.
        let in_flight_flag = u32::from(st.in_flight.is_some());
        if let Some(hdr) = memory.data_mut(&mut *caller).get_mut(ctrl..ctrl + 12) {
            hdr[4..8].copy_from_slice(&ring_r.to_le_bytes());
            hdr[8..12].copy_from_slice(&in_flight_flag.to_le_bytes());
        }
    }

    // 4. Link ONE coalesced Tier-2 `Instance` and atomically swap all `$fs_scalar_code_table` slots.
    if let Some(batch) = batch_to_install {
        let Ok(module) = (unsafe { wasmtime::Module::deserialize(&engine, &batch.bytes) }) else {
            return Ok(());
        };
        let mut imports = Vec::with_capacity(module.imports().len());
        for imp in module.imports() {
            let Some(ext) = owner_inst.get_export(&mut *caller, imp.name()) else {
                return Ok(());
            };
            imports.push(ext);
        }
        let Ok(t2_inst) = wasmtime::Instance::new(&mut *caller, &module, &imports) else {
            return Ok(());
        };

        let mut swapped: Vec<(Tier2BatchEntry, Option<wasmtime::Func>)> =
            Vec::with_capacity(batch.entries.len());
        for entry in &batch.entries {
            let code_exp = code_export_name(entry.code_idx);
            let entry_fn = t2_inst
                .get_func(&mut *caller, &code_exp)
                .or_else(|| t2_inst.get_func(&mut *caller, &entry_export_name(entry.cand_idx)));
            let Some(entry_fn) = entry_fn else {
                continue;
            };
            let target_table = if entry.is_wide {
                let Some(wt) = wide_table else {
                    continue;
                };
                wt
            } else {
                scalar_table
            };
            let prev_fn = match target_table.get(&mut *caller, u64::from(entry.code_idx)) {
                Some(wasmtime::Ref::Func(f)) => f,
                _ => None,
            };
            if target_table
                .set(
                    &mut *caller,
                    u64::from(entry.code_idx),
                    wasmtime::Ref::Func(Some(entry_fn)),
                )
                .is_ok()
            {
                swapped.push((*entry, prev_fn));
            }
        }

        if !swapped.is_empty() {
            #[cfg(test)]
            HOST_TEST_INSTALLS.set(HOST_TEST_INSTALLS.get() + swapped.len());
            global_telemetry()
                .specialized_installs
                .fetch_add(swapped.len() as u64, Ordering::Relaxed);
            let mut st = state_mutex.lock().unwrap_or_else(|e| e.into_inner());
            st.rebuilds = st.rebuilds.saturating_add(1);
            if st.kept_instances.len() < (MAX_UNIT_BATCH_REBUILDS as usize) * 2 {
                st.kept_instances.push(t2_inst);
            }
            for (entry, prev_fn) in swapped {
                let prev_dep = st
                    .installed
                    .get(&entry.cand_idx)
                    .is_some_and(|s| s.depends_on_watch_epoch);
                let slot = st.installed.entry(entry.cand_idx).or_insert(HostInstalledCand {
                    epoch_resets: 0,
                    tier1_func: prev_fn,
                    watch_epoch: batch.watch_epoch,
                    depends_on_watch_epoch: false,
                });
                slot.watch_epoch = batch.watch_epoch;
                slot.depends_on_watch_epoch = entry.depends_on_watch_epoch;
                if !prev_dep && entry.depends_on_watch_epoch {
                    st.epoch_deps = st.epoch_deps.saturating_add(1);
                } else if prev_dep && !entry.depends_on_watch_epoch {
                    st.epoch_deps = st.epoch_deps.saturating_sub(1);
                }
            }
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Binary Sidecar Codec (`whole-<tag>.tier2`) for Cross-Process `--whole-program` Cache
// ---------------------------------------------------------------------------

pub fn save_templates_sidecar(unit_uid: u64) -> Result<Option<Vec<u8>>> {
    let Some(tpl) = lookup_unit_templates(unit_uid) else {
        return Ok(None);
    };
    let mut out = Vec::with_capacity(tpl.estimated_bytes / 2);
    out.extend_from_slice(SIDECAR_MAGIC);
    codec::write_u64(&mut out, tpl.unit_uid);
    codec::write_u32(&mut out, tpl.ctrl_addr);
    match &tpl.link {
        OwnerLinkKind::WholeModule { tables, tags } => {
            out.push(1);
            codec::write_u32(&mut out, tables.len() as u32);
            for (k, (len, sig)) in tables {
                codec::write_str(&mut out, k);
                codec::write_u32(&mut out, *len as u32);
                codec::write_str(&mut out, sig);
            }
            codec::write_u32(&mut out, tags.len() as u32);
            for (k, v) in tags {
                codec::write_str(&mut out, k);
                codec::write_str(&mut out, v);
            }
        }
        OwnerLinkKind::SplitUnit { .. } => bail!("sidecar only used for WholeModule"),
    }
    codec::write_u32(&mut out, tpl.types.len() as u32);
    for (ns, txt) in &tpl.types {
        codec::write_u32(&mut out, ns.len() as u32);
        for n in ns {
            codec::write_str(&mut out, n);
        }
        codec::write_str(&mut out, txt);
    }
    codec::write_str_map(&mut out, &tpl.owner_functions);
    codec::write_str_map(&mut out, &tpl.owner_globals);
    codec::write_u32(&mut out, tpl.sibling_candidates.len() as u32);
    for (k, &(code_i32, is_wide)) in &tpl.sibling_candidates {
        codec::write_str(&mut out, k);
        codec::write_i32(&mut out, code_i32);
        out.push(u8::from(is_wide));
    }
    codec::write_u32(&mut out, tpl.small_callees.len() as u32);
    for (&code, sc) in &tpl.small_callees {
        codec::write_i32(&mut out, code);
        out.push(u8::from(sc.is_wide));
        codec::write_str(&mut out, &sc.name);
        codec::write_params(&mut out, &sc.params);
        codec::write_types(&mut out, &sc.results);
        codec::write_locals(&mut out, &sc.locals);
        let insns = sc.body.clone().into_list();
        codec::write_insns(&mut out, &insns);
    }
    codec::write_u32(&mut out, tpl.candidates.len() as u32);
    for c in &tpl.candidates {
        codec::write_u32(&mut out, c.cand_idx);
        codec::write_u32(&mut out, c.code_idx);
        out.push(u8::from(c.is_wide));
        codec::write_str(&mut out, &c.func_name);
        codec::write_params(&mut out, &c.params);
        codec::write_types(&mut out, &c.results);
        codec::write_locals(&mut out, &c.locals);
        let insns = c.body.clone().into_list();
        codec::write_insns(&mut out, &insns);
        codec::write_u32(&mut out, c.prop_base);
        codec::write_u16(&mut out, c.prop_bytes);
        codec::write_u32(&mut out, c.prop_sites.len() as u32);
        for &(addr, kind) in &c.prop_sites {
            codec::write_u32(&mut out, addr);
            out.push(match kind {
                PropSiteKind::ReadNamed => 0,
                PropSiteKind::ReadMethod => 1,
                PropSiteKind::ReadSplit => 2,
                PropSiteKind::StoreNamed => 3,
            });
        }
        codec::write_u32(&mut out, c.call_base);
        codec::write_u16(&mut out, c.call_bytes);
        codec::write_u32(&mut out, c.call_sites.len() as u32);
        for cs in &c.call_sites {
            codec::write_u32(&mut out, cs.cell_addr);
            out.push(cs.arity);
        }
        match &c.frame_site {
            Some((base, ((h, l), pos))) => {
                out.push(1);
                codec::write_str(&mut out, base);
                codec::write_u64(&mut out, *h);
                codec::write_u32(&mut out, *l);
                codec::write_u32(&mut out, *pos);
            }
            None => out.push(0),
        }
    }
    Ok(Some(out))
}

pub fn load_templates_sidecar(bytes: &[u8]) -> Result<u64> {
    let mut cur = codec::Dec(bytes);
    let magic = cur.bytes(8)?;
    ensure!(magic == SIDECAR_MAGIC, "tier2 sidecar magic mismatch");
    let unit_uid = cur.u64()?;
    if lookup_unit_templates(unit_uid).is_some() {
        return Ok(unit_uid);
    }
    let ctrl_addr = cur.u32()?;
    let link_tag = cur.u8()?;
    ensure!(link_tag == 1, "unsupported tier2 sidecar link_tag");
    let tbl_count = cur.u32()? as usize;
    let mut tables = BTreeMap::new();
    for _ in 0..tbl_count {
        let k = cur.str()?;
        let len = cur.u32()? as usize;
        let sig = cur.str()?;
        tables.insert(k, (len, sig));
    }
    let tag_count = cur.u32()? as usize;
    let mut tags = BTreeMap::new();
    for _ in 0..tag_count {
        tags.insert(cur.str()?, cur.str()?);
    }
    let ty_count = cur.u32()? as usize;
    let mut types = Vec::with_capacity(ty_count);
    for _ in 0..ty_count {
        let nlen = cur.u32()? as usize;
        let mut ns = Vec::with_capacity(nlen);
        for _ in 0..nlen {
            ns.push(cur.str()?);
        }
        let txt = cur.str()?;
        types.push((ns, txt));
    }
    let owner_functions = cur.str_map()?;
    let owner_globals = cur.str_map()?;
    let sib_count = cur.u32()? as usize;
    let mut sibling_candidates = BTreeMap::new();
    for _ in 0..sib_count {
        let k = cur.str()?;
        let code_i32 = cur.i32()?;
        let is_wide = cur.u8()? != 0;
        sibling_candidates.insert(k, (code_i32, is_wide));
    }
    let sc_count = cur.u32()? as usize;
    let mut small_callees = BTreeMap::new();
    for _ in 0..sc_count {
        let code = cur.i32()?;
        let is_wide = cur.u8()? != 0;
        let name = cur.str()?;
        let params = cur.params()?;
        let results = cur.types()?;
        let locals = cur.locals()?;
        let body = CompactInstructions::from_list(cur.insns()?);
        small_callees.insert(
            code,
            SmallCalleeTemplate {
                code_idx: code,
                is_wide,
                name,
                params,
                results,
                locals,
                body,
            },
        );
    }
    let c_count = cur.u32()? as usize;
    let mut candidates = Vec::with_capacity(c_count);
    for _ in 0..c_count {
        let cand_idx = cur.u32()?;
        let code_idx = cur.u32()?;
        let is_wide = cur.u8()? != 0;
        let func_name = cur.str()?;
        let params = cur.params()?;
        let results = cur.types()?;
        let locals = cur.locals()?;
        let body = CompactInstructions::from_list(cur.insns()?);
        let prop_base = cur.u32()?;
        let prop_bytes = cur.u16()?;
        let ps_len = cur.u32()? as usize;
        let mut prop_sites = Vec::with_capacity(ps_len);
        for _ in 0..ps_len {
            let addr = cur.u32()?;
            let kind = match cur.u8()? {
                0 => PropSiteKind::ReadNamed,
                1 => PropSiteKind::ReadMethod,
                2 => PropSiteKind::ReadSplit,
                _ => PropSiteKind::StoreNamed,
            };
            prop_sites.push((addr, kind));
        }
        let call_base = cur.u32()?;
        let call_bytes = cur.u16()?;
        let cs_len = cur.u32()? as usize;
        let mut call_sites = Vec::with_capacity(cs_len);
        for _ in 0..cs_len {
            call_sites.push(CallSiteMeta {
                cell_addr: cur.u32()?,
                arity: cur.u8()?,
            });
        }
        let frame_site = if cur.u8()? != 0 {
            Some((cur.str()?, ((cur.u64()?, cur.u32()?), cur.u32()?)))
        } else {
            None
        };
        candidates.push(Tier2CandidateTemplate {
            cand_idx,
            code_idx,
            is_wide,
            func_name,
            params,
            results,
            locals,
            body,
            prop_base,
            prop_bytes,
            prop_sites,
            call_base,
            call_bytes,
            call_sites,
            frame_site,
        });
    }
    let estimated_bytes = estimate_templates_bytes(&types, &candidates, &small_callees);
    register_unit_templates(Arc::new(Tier2UnitTemplates {
        unit_uid,
        ctrl_addr,
        link: OwnerLinkKind::WholeModule { tables, tags },
        types,
        owner_functions,
        owner_globals,
        small_callees,
        sibling_candidates,
        candidates,
        estimated_bytes,
    }));
    Ok(unit_uid)
}

mod codec {
    use anyhow::{Result, bail, ensure};
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;
    use tarnik_ast::{Name, Nullable, Signature, StructField, WasmType as T, WatInstruction as W};

    pub fn write_u16(out: &mut Vec<u8>, v: u16) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    pub fn write_u32(out: &mut Vec<u8>, v: u32) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    pub fn write_i32(out: &mut Vec<u8>, v: i32) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    pub fn write_u64(out: &mut Vec<u8>, v: u64) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    pub fn write_str(out: &mut Vec<u8>, s: &str) {
        write_u32(out, s.len() as u32);
        out.extend_from_slice(s.as_bytes());
    }
    pub fn write_opt_name(out: &mut Vec<u8>, n: &Option<Name>) {
        match n {
            Some(s) => {
                out.push(1);
                write_str(out, s.as_str());
            }
            None => out.push(0),
        }
    }
    pub fn write_str_map(out: &mut Vec<u8>, m: &BTreeMap<String, String>) {
        write_u32(out, m.len() as u32);
        for (k, v) in m {
            write_str(out, k);
            write_str(out, v);
        }
    }
    pub fn write_sig(out: &mut Vec<u8>, sig: &Signature) {
        write_params(out, &sig.params);
        match &sig.result {
            Some(t) => {
                out.push(1);
                write_type(out, t);
            }
            None => out.push(0),
        }
    }
    pub fn write_type(out: &mut Vec<u8>, ty: &T) {
        match ty {
            T::I32 => out.push(0),
            T::I64 => out.push(1),
            T::F32 => out.push(2),
            T::F64 => out.push(3),
            T::I8 => out.push(4),
            T::I16 => out.push(5),
            T::I31Ref => out.push(6),
            T::Anyref => out.push(7),
            T::NullRef => out.push(8),
            T::Ref(n, nul) => {
                out.push(9);
                write_str(out, n.as_str());
                out.push(u8::from(*nul == Nullable::True));
            }
            T::Array { mutable, ty } => {
                out.push(10);
                out.push(u8::from(*mutable));
                write_type(out, ty);
            }
            T::Struct(fields) => {
                out.push(11);
                write_u32(out, fields.len() as u32);
                for f in fields {
                    write_opt_name(out, &f.name);
                    write_type(out, &f.ty);
                    out.push(u8::from(f.mutable));
                }
            }
            T::Func { name, signature } => {
                out.push(12);
                write_opt_name(out, name);
                write_sig(out, signature);
            }
            T::Tag { name, signature } => {
                out.push(13);
                write_str(out, name.as_str());
                write_sig(out, signature);
            }
            T::Results(list) => {
                out.push(14);
                write_u32(out, list.len() as u32);
                for item in list.iter() {
                    write_type(out, item);
                }
            }
        }
    }
    pub fn write_params(out: &mut Vec<u8>, p: &[(Option<Name>, T)]) {
        write_u32(out, p.len() as u32);
        for (n, t) in p {
            write_opt_name(out, n);
            write_type(out, t);
        }
    }
    pub fn write_types(out: &mut Vec<u8>, t: &[T]) {
        write_u32(out, t.len() as u32);
        for item in t {
            write_type(out, item);
        }
    }
    pub fn write_locals(out: &mut Vec<u8>, l: &[(Name, T)]) {
        write_u32(out, l.len() as u32);
        for (n, t) in l {
            write_str(out, n.as_str());
            write_type(out, t);
        }
    }
    pub fn write_insns(out: &mut Vec<u8>, list: &[W]) {
        write_u32(out, list.len() as u32);
        for w in list {
            write_insn(out, w);
        }
    }
    fn write_insn(out: &mut Vec<u8>, w: &W) {
        macro_rules! simple {
            ($tag:expr) => {
                out.push($tag)
            };
        }
        macro_rules! named {
            ($tag:expr, $n:expr) => {{
                out.push($tag);
                write_str(out, $n.as_str());
            }};
        }
        macro_rules! mem {
            ($tag:expr, $m:expr) => {{
                out.push($tag);
                write_opt_name(out, $m);
            }};
        }
        match w {
            W::Nop => simple!(0),
            W::Local { name, ty } => {
                out.push(1);
                write_str(out, name.as_str());
                write_type(out, ty);
            }
            W::GlobalGet(n) => named!(2, n),
            W::GlobalSet(n) => named!(3, n),
            W::LocalGet(n) => named!(4, n),
            W::LocalSet(n) => named!(5, n),
            W::LocalGetSlot(s) => {
                out.push(6);
                write_u32(out, *s);
            }
            W::LocalSetSlot(s) => {
                out.push(7);
                write_u32(out, *s);
            }
            W::LocalTeeSlot(s) => {
                out.push(8);
                write_u32(out, *s);
            }
            W::Call(n) => named!(9, n),
            W::CallRef(n) => named!(10, n),
            W::CallIndirect { table, signature } => {
                out.push(11);
                write_str(out, table.as_str());
                write_str(out, signature.as_str());
            }
            W::I32Const(v) => {
                out.push(12);
                write_i32(out, *v);
            }
            W::I64Const(v) => {
                out.push(13);
                write_u64(out, *v as u64);
            }
            W::F32Const(v) => {
                out.push(14);
                write_u32(out, v.to_bits());
            }
            W::F64Const(v) => {
                out.push(15);
                write_u64(out, v.to_bits());
            }
            W::F64Inf => simple!(16),
            W::F64NegInf => simple!(17),
            W::F64Nan => simple!(18),
            W::F32Floor => simple!(19),
            W::F64Floor => simple!(20),
            W::F32Trunc => simple!(21),
            W::F64Trunc => simple!(22),
            W::F32Neg => simple!(23),
            W::F64Neg => simple!(24),
            W::I32Eqz => simple!(25),
            W::I64Eqz => simple!(26),
            W::F32Eqz => simple!(27),
            W::F64Eqz => simple!(28),
            W::I32Eq => simple!(29),
            W::I64Eq => simple!(30),
            W::F32Eq => simple!(31),
            W::F64Eq => simple!(32),
            W::I32Ne => simple!(33),
            W::I64Ne => simple!(34),
            W::F32Ne => simple!(35),
            W::F64Ne => simple!(36),
            W::I32Add => simple!(37),
            W::I64Add => simple!(38),
            W::F32Add => simple!(39),
            W::F64Add => simple!(40),
            W::I32Sub => simple!(41),
            W::I64Sub => simple!(42),
            W::F32Sub => simple!(43),
            W::F64Sub => simple!(44),
            W::I32Mul => simple!(45),
            W::I64Mul => simple!(46),
            W::F32Mul => simple!(47),
            W::F64Mul => simple!(48),
            W::I32DivS => simple!(49),
            W::I64DivS => simple!(50),
            W::I32DivU => simple!(51),
            W::I64DivU => simple!(52),
            W::F32Div => simple!(53),
            W::F64Div => simple!(54),
            W::I32RemS => simple!(55),
            W::I64RemS => simple!(56),
            W::I32RemU => simple!(57),
            W::I64RemU => simple!(58),
            W::I32And => simple!(59),
            W::I64And => simple!(60),
            W::I32Or => simple!(61),
            W::I64Or => simple!(62),
            W::I32Xor => simple!(63),
            W::I64Xor => simple!(64),
            W::I32LtS => simple!(65),
            W::I64LtS => simple!(66),
            W::I32LtU => simple!(67),
            W::I64LtU => simple!(68),
            W::F32Lt => simple!(69),
            W::F64Lt => simple!(70),
            W::I32LeS => simple!(71),
            W::I64LeS => simple!(72),
            W::I32LeU => simple!(73),
            W::I64LeU => simple!(74),
            W::F32Le => simple!(75),
            W::F64Le => simple!(76),
            W::I32GeS => simple!(77),
            W::I64GeS => simple!(78),
            W::I32GeU => simple!(79),
            W::I64GeU => simple!(80),
            W::F32Ge => simple!(81),
            W::F64Ge => simple!(82),
            W::I32GtS => simple!(83),
            W::I64GtS => simple!(84),
            W::I32GtU => simple!(85),
            W::I64GtU => simple!(86),
            W::F32Gt => simple!(87),
            W::F64Gt => simple!(88),
            W::I32Shl => simple!(89),
            W::I64Shl => simple!(90),
            W::I32ShrS => simple!(91),
            W::I64ShrS => simple!(92),
            W::I32ShrU => simple!(93),
            W::I64ShrU => simple!(94),
            W::I64ExtendI32S => simple!(95),
            W::I32WrapI64 => simple!(96),
            W::F64PromoteF32 => simple!(97),
            W::F32DemoteF64 => simple!(98),
            W::F32ConvertI32S => simple!(99),
            W::F32ConvertI32U => simple!(100),
            W::F32ConvertI64S => simple!(101),
            W::F32ConvertI64U => simple!(102),
            W::F64ConvertI32S => simple!(103),
            W::F64ConvertI32U => simple!(104),
            W::F64ConvertI64S => simple!(105),
            W::F64ConvertI64U => simple!(106),
            W::I32TruncF32S => simple!(107),
            W::I32TruncF32U => simple!(108),
            W::I32TruncF64S => simple!(109),
            W::I32TruncF64U => simple!(110),
            W::I64TruncF32S => simple!(111),
            W::I64TruncF32U => simple!(112),
            W::I64TruncF64S => simple!(113),
            W::I64TruncF64U => simple!(114),
            W::I32ReinterpretF32 => simple!(115),
            W::F32ReinterpretI32 => simple!(116),
            W::I64ReinterpretF64 => simple!(117),
            W::F64ReinterpretI64 => simple!(118),
            W::I31GetS => simple!(119),
            W::I31GetU => simple!(120),
            W::I32Store(m) => mem!(121, m),
            W::I64Store(m) => mem!(122, m),
            W::F32Store(m) => mem!(123, m),
            W::F64Store(m) => mem!(124, m),
            W::I32Store8(m) => mem!(125, m),
            W::I32Store16(m) => mem!(126, m),
            W::I64Store8(m) => mem!(127, m),
            W::I64Store16(m) => mem!(128, m),
            W::I64Store32(m) => mem!(129, m),
            W::I32Load(m) => mem!(130, m),
            W::I64Load(m) => mem!(131, m),
            W::F32Load(m) => mem!(132, m),
            W::F64Load(m) => mem!(133, m),
            W::I32Load8S(m) => mem!(134, m),
            W::I32Load8U(m) => mem!(135, m),
            W::I32Load16S(m) => mem!(136, m),
            W::I32Load16U(m) => mem!(137, m),
            W::I64Load8S(m) => mem!(138, m),
            W::I64Load8U(m) => mem!(139, m),
            W::I64Load16S(m) => mem!(140, m),
            W::I64Load16U(m) => mem!(141, m),
            W::I64Load32S(m) => mem!(142, m),
            W::I64Load32U(m) => mem!(143, m),
            W::StructNew(n) => named!(144, n),
            W::StructGet(a, b) => {
                out.push(145);
                write_str(out, a.as_str());
                write_str(out, b.as_str());
            }
            W::StructSet(a, b) => {
                out.push(146);
                write_str(out, a.as_str());
                write_str(out, b.as_str());
            }
            W::ArrayNew(n) => named!(147, n),
            W::ArrayNewFixed(n, k) => {
                out.push(148);
                write_str(out, n.as_str());
                write_u16(out, *k);
            }
            W::ArrayLen => simple!(149),
            W::ArrayGet(n) => named!(150, n),
            W::ArrayGetU(n) => named!(151, n),
            W::ArraySet(n) => named!(152, n),
            W::ArrayCopy(a, b) => {
                out.push(153);
                write_str(out, a.as_str());
                write_str(out, b.as_str());
            }
            W::ArrayFill(n) => named!(154, n),
            W::RefNull(t) => {
                out.push(155);
                write_type(out, t);
            }
            W::RefCast(t) => {
                out.push(156);
                write_type(out, t);
            }
            W::RefTest(t) => {
                out.push(157);
                write_type(out, t);
            }
            W::RefAsNonNull => simple!(158),
            W::Ref(n) => named!(159, n),
            W::RefFunc(n) => named!(160, n),
            W::Type(n) => named!(161, n),
            W::Return => simple!(162),
            W::ReturnCall(n) => named!(163, n),
            W::Block {
                label,
                signature,
                instructions,
            } => {
                out.push(164);
                write_str(out, label.as_str());
                write_sig(out, signature);
                write_insns(out, &instructions.borrow());
            }
            W::Loop {
                label,
                instructions,
            } => {
                out.push(165);
                write_str(out, label.as_str());
                write_insns(out, &instructions.borrow());
            }
            W::If { then, r#else } => {
                out.push(166);
                write_insns(out, &then.borrow());
                match r#else {
                    Some(arm) => {
                        out.push(1);
                        write_insns(out, &arm.borrow());
                    }
                    None => out.push(0),
                }
            }
            W::BrIf(n) => named!(167, n),
            W::Br(n) => named!(168, n),
            W::Empty => simple!(169),
            W::Log => simple!(170),
            W::Identifier(s) => {
                out.push(171);
                write_str(out, s);
            }
            W::Drop => simple!(172),
            W::LocalTee(n) => named!(173, n),
            W::RefI31 => simple!(174),
            W::Throw(n) => named!(175, n),
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                out.push(176);
                write_insns(out, &try_block.borrow());
                write_u32(out, catches.len() as u32);
                for (tag, arm) in catches {
                    write_str(out, tag.as_str());
                    write_insns(out, &arm.borrow());
                }
                match catch_all {
                    Some(ca) => {
                        out.push(1);
                        write_insns(out, &ca.borrow());
                    }
                    None => out.push(0),
                }
            }
            W::RefEq => simple!(177),
        }
    }

    pub struct Dec<'a>(pub &'a [u8]);
    impl<'a> Dec<'a> {
        pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
            ensure!(self.0.len() >= n, "truncated tier2 sidecar");
            let (h, t) = self.0.split_at(n);
            self.0 = t;
            Ok(h)
        }
        pub fn u8(&mut self) -> Result<u8> {
            Ok(self.bytes(1)?[0])
        }
        pub fn u16(&mut self) -> Result<u16> {
            let b = self.bytes(2)?;
            Ok(u16::from_le_bytes([b[0], b[1]]))
        }
        pub fn u32(&mut self) -> Result<u32> {
            let b = self.bytes(4)?;
            Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        }
        pub fn i32(&mut self) -> Result<i32> {
            Ok(self.u32()? as i32)
        }
        pub fn u64(&mut self) -> Result<u64> {
            let b = self.bytes(8)?;
            Ok(u64::from_le_bytes(b.try_into().unwrap()))
        }
        pub fn str(&mut self) -> Result<String> {
            let len = self.u32()? as usize;
            let b = self.bytes(len)?;
            Ok(std::str::from_utf8(b)?.to_owned())
        }
        pub fn name(&mut self) -> Result<Name> {
            Ok(Name::from(self.str()?))
        }
        pub fn opt_name(&mut self) -> Result<Option<Name>> {
            Ok(if self.u8()? != 0 {
                Some(self.name()?)
            } else {
                None
            })
        }
        pub fn str_map(&mut self) -> Result<BTreeMap<String, String>> {
            let n = self.u32()? as usize;
            let mut m = BTreeMap::new();
            for _ in 0..n {
                m.insert(self.str()?, self.str()?);
            }
            Ok(m)
        }
        pub fn sig(&mut self) -> Result<Signature> {
            let params = self.params()?;
            let result = if self.u8()? != 0 {
                Some(self.ty()?)
            } else {
                None
            };
            Ok(Signature { params, result })
        }
        pub fn ty(&mut self) -> Result<T> {
            Ok(match self.u8()? {
                0 => T::I32,
                1 => T::I64,
                2 => T::F32,
                3 => T::F64,
                4 => T::I8,
                5 => T::I16,
                6 => T::I31Ref,
                7 => T::Anyref,
                8 => T::NullRef,
                9 => {
                    let n = self.name()?;
                    let nul = if self.u8()? != 0 {
                        Nullable::True
                    } else {
                        Nullable::False
                    };
                    T::Ref(n, nul)
                }
                10 => {
                    let mutable = self.u8()? != 0;
                    T::Array {
                        mutable,
                        ty: Box::new(self.ty()?),
                    }
                }
                11 => {
                    let k = self.u32()? as usize;
                    let mut fields = Vec::with_capacity(k);
                    for _ in 0..k {
                        fields.push(StructField {
                            name: self.opt_name()?,
                            ty: self.ty()?,
                            mutable: self.u8()? != 0,
                        });
                    }
                    T::Struct(fields)
                }
                12 => T::Func {
                    name: self.opt_name()?,
                    signature: Box::new(self.sig()?),
                },
                13 => T::Tag {
                    name: self.name()?,
                    signature: Box::new(self.sig()?),
                },
                14 => {
                    let k = self.u32()? as usize;
                    let mut list = Vec::with_capacity(k);
                    for _ in 0..k {
                        list.push(self.ty()?);
                    }
                    T::Results(list.into_boxed_slice())
                }
                other => bail!("unknown tier2 WasmType tag {other}"),
            })
        }
        pub fn params(&mut self) -> Result<Vec<(Option<Name>, T)>> {
            let k = self.u32()? as usize;
            let mut v = Vec::with_capacity(k);
            for _ in 0..k {
                v.push((self.opt_name()?, self.ty()?));
            }
            Ok(v)
        }
        pub fn types(&mut self) -> Result<Vec<T>> {
            let k = self.u32()? as usize;
            let mut v = Vec::with_capacity(k);
            for _ in 0..k {
                v.push(self.ty()?);
            }
            Ok(v)
        }
        pub fn locals(&mut self) -> Result<Vec<(Name, T)>> {
            let k = self.u32()? as usize;
            let mut v = Vec::with_capacity(k);
            for _ in 0..k {
                v.push((self.name()?, self.ty()?));
            }
            Ok(v)
        }
        pub fn insns(&mut self) -> Result<Vec<W>> {
            let k = self.u32()? as usize;
            let mut v = Vec::with_capacity(k);
            for _ in 0..k {
                v.push(self.insn()?);
            }
            Ok(v)
        }
        fn insn(&mut self) -> Result<W> {
            let wrap = |v: Vec<W>| Rc::new(RefCell::new(v));
            Ok(match self.u8()? {
                0 => W::Nop,
                1 => W::Local {
                    name: self.name()?,
                    ty: Box::new(self.ty()?),
                },
                2 => W::GlobalGet(self.name()?),
                3 => W::GlobalSet(self.name()?),
                4 => W::LocalGet(self.name()?),
                5 => W::LocalSet(self.name()?),
                6 => W::LocalGetSlot(self.u32()?),
                7 => W::LocalSetSlot(self.u32()?),
                8 => W::LocalTeeSlot(self.u32()?),
                9 => W::Call(self.name()?),
                10 => W::CallRef(self.name()?),
                11 => W::CallIndirect {
                    table: self.name()?,
                    signature: self.name()?,
                },
                12 => W::I32Const(self.i32()?),
                13 => W::I64Const(self.u64()? as i64),
                14 => W::F32Const(f32::from_bits(self.u32()?)),
                15 => W::F64Const(f64::from_bits(self.u64()?)),
                16 => W::F64Inf,
                17 => W::F64NegInf,
                18 => W::F64Nan,
                19 => W::F32Floor,
                20 => W::F64Floor,
                21 => W::F32Trunc,
                22 => W::F64Trunc,
                23 => W::F32Neg,
                24 => W::F64Neg,
                25 => W::I32Eqz,
                26 => W::I64Eqz,
                27 => W::F32Eqz,
                28 => W::F64Eqz,
                29 => W::I32Eq,
                30 => W::I64Eq,
                31 => W::F32Eq,
                32 => W::F64Eq,
                33 => W::I32Ne,
                34 => W::I64Ne,
                35 => W::F32Ne,
                36 => W::F64Ne,
                37 => W::I32Add,
                38 => W::I64Add,
                39 => W::F32Add,
                40 => W::F64Add,
                41 => W::I32Sub,
                42 => W::I64Sub,
                43 => W::F32Sub,
                44 => W::F64Sub,
                45 => W::I32Mul,
                46 => W::I64Mul,
                47 => W::F32Mul,
                48 => W::F64Mul,
                49 => W::I32DivS,
                50 => W::I64DivS,
                51 => W::I32DivU,
                52 => W::I64DivU,
                53 => W::F32Div,
                54 => W::F64Div,
                55 => W::I32RemS,
                56 => W::I64RemS,
                57 => W::I32RemU,
                58 => W::I64RemU,
                59 => W::I32And,
                60 => W::I64And,
                61 => W::I32Or,
                62 => W::I64Or,
                63 => W::I32Xor,
                64 => W::I64Xor,
                65 => W::I32LtS,
                66 => W::I64LtS,
                67 => W::I32LtU,
                68 => W::I64LtU,
                69 => W::F32Lt,
                70 => W::F64Lt,
                71 => W::I32LeS,
                72 => W::I64LeS,
                73 => W::I32LeU,
                74 => W::I64LeU,
                75 => W::F32Le,
                76 => W::F64Le,
                77 => W::I32GeS,
                78 => W::I64GeS,
                79 => W::I32GeU,
                80 => W::I64GeU,
                81 => W::F32Ge,
                82 => W::F64Ge,
                83 => W::I32GtS,
                84 => W::I64GtS,
                85 => W::I32GtU,
                86 => W::I64GtU,
                87 => W::F32Gt,
                88 => W::F64Gt,
                89 => W::I32Shl,
                90 => W::I64Shl,
                91 => W::I32ShrS,
                92 => W::I64ShrS,
                93 => W::I32ShrU,
                94 => W::I64ShrU,
                95 => W::I64ExtendI32S,
                96 => W::I32WrapI64,
                97 => W::F64PromoteF32,
                98 => W::F32DemoteF64,
                99 => W::F32ConvertI32S,
                100 => W::F32ConvertI32U,
                101 => W::F32ConvertI64S,
                102 => W::F32ConvertI64U,
                103 => W::F64ConvertI32S,
                104 => W::F64ConvertI32U,
                105 => W::F64ConvertI64S,
                106 => W::F64ConvertI64U,
                107 => W::I32TruncF32S,
                108 => W::I32TruncF32U,
                109 => W::I32TruncF64S,
                110 => W::I32TruncF64U,
                111 => W::I64TruncF32S,
                112 => W::I64TruncF32U,
                113 => W::I64TruncF64S,
                114 => W::I64TruncF64U,
                115 => W::I32ReinterpretF32,
                116 => W::F32ReinterpretI32,
                117 => W::I64ReinterpretF64,
                118 => W::F64ReinterpretI64,
                119 => W::I31GetS,
                120 => W::I31GetU,
                121 => W::I32Store(self.opt_name()?),
                122 => W::I64Store(self.opt_name()?),
                123 => W::F32Store(self.opt_name()?),
                124 => W::F64Store(self.opt_name()?),
                125 => W::I32Store8(self.opt_name()?),
                126 => W::I32Store16(self.opt_name()?),
                127 => W::I64Store8(self.opt_name()?),
                128 => W::I64Store16(self.opt_name()?),
                129 => W::I64Store32(self.opt_name()?),
                130 => W::I32Load(self.opt_name()?),
                131 => W::I64Load(self.opt_name()?),
                132 => W::F32Load(self.opt_name()?),
                133 => W::F64Load(self.opt_name()?),
                134 => W::I32Load8S(self.opt_name()?),
                135 => W::I32Load8U(self.opt_name()?),
                136 => W::I32Load16S(self.opt_name()?),
                137 => W::I32Load16U(self.opt_name()?),
                138 => W::I64Load8S(self.opt_name()?),
                139 => W::I64Load8U(self.opt_name()?),
                140 => W::I64Load16S(self.opt_name()?),
                141 => W::I64Load16U(self.opt_name()?),
                142 => W::I64Load32S(self.opt_name()?),
                143 => W::I64Load32U(self.opt_name()?),
                144 => W::StructNew(self.name()?),
                145 => W::StructGet(self.name()?, self.name()?),
                146 => W::StructSet(self.name()?, self.name()?),
                147 => W::ArrayNew(self.name()?),
                148 => W::ArrayNewFixed(self.name()?, self.u16()?),
                149 => W::ArrayLen,
                150 => W::ArrayGet(self.name()?),
                151 => W::ArrayGetU(self.name()?),
                152 => W::ArraySet(self.name()?),
                153 => W::ArrayCopy(self.name()?, self.name()?),
                154 => W::ArrayFill(self.name()?),
                155 => W::RefNull(self.ty()?),
                156 => W::RefCast(self.ty()?),
                157 => W::RefTest(self.ty()?),
                158 => W::RefAsNonNull,
                159 => W::Ref(self.name()?),
                160 => W::RefFunc(self.name()?),
                161 => W::Type(self.name()?),
                162 => W::Return,
                163 => W::ReturnCall(self.name()?),
                164 => W::Block {
                    label: self.name()?,
                    signature: Box::new(self.sig()?),
                    instructions: wrap(self.insns()?),
                },
                165 => W::Loop {
                    label: self.name()?,
                    instructions: wrap(self.insns()?),
                },
                166 => {
                    let then = wrap(self.insns()?);
                    let r#else = if self.u8()? != 0 {
                        Some(wrap(self.insns()?))
                    } else {
                        None
                    };
                    W::If { then, r#else }
                }
                167 => W::BrIf(self.name()?),
                168 => W::Br(self.name()?),
                169 => W::Empty,
                170 => W::Log,
                171 => W::Identifier(self.str()?),
                172 => W::Drop,
                173 => W::LocalTee(self.name()?),
                174 => W::RefI31,
                175 => W::Throw(self.name()?),
                176 => {
                    let try_block = wrap(self.insns()?);
                    let c = self.u32()? as usize;
                    let mut catches = Vec::with_capacity(c);
                    for _ in 0..c {
                        catches.push((self.name()?, wrap(self.insns()?)));
                    }
                    let catch_all = if self.u8()? != 0 {
                        Some(wrap(self.insns()?))
                    } else {
                        None
                    };
                    W::Try {
                        try_block,
                        catches,
                        catch_all,
                    }
                }
                177 => W::RefEq,
                other => bail!("unknown tier2 WatInstruction tag {other}"),
            })
        }
    }
}

#[cfg(all(test, feature = "http"))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{Duration, Instant};

    fn get_body(session: &mut crate::http::Session, id: u32, url: &str) -> String {
        let pkt = crate::http::Packet::new(
            1,
            id,
            0,
            json!({"method": "GET", "url": url, "headers": []}),
            Vec::new(),
        );
        let replies = session.dispatch(&pkt).expect("HTTP session dispatch");
        let resp = replies
            .iter()
            .find(|p| !p.body.is_empty())
            .or_else(|| replies.first())
            .expect("HTTP reply packet");
        String::from_utf8_lossy(&resp.body).into_owned()
    }

    #[test]
    fn branch_feedback_is_bounded_and_cache_keys_track_only_directions() {
        let feedback = |yes: u32, no: u32| {
            let window: Vec<_> = [64, 0, yes, no, 0, 16, 99, 0]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect();
            Tier2Feedback {
                watch_epoch: 1,
                prop_sites: BTreeMap::new(),
                call_sites: Vec::new(),
                depends_on_watch_epoch: false,
                // Skip a dynamic call cell, read two sites, ignore any trailing data.
                branch_bias: branch_directions(&window, 24, 1),
            }
        };
        let warm = feedback(19, 1);
        assert_eq!(&warm.branch_bias[..3], &[1, -1, 0]);
        assert_eq!(warm.digest(), feedback(64, 0).digest());
        assert_ne!(warm.digest(), feedback(0, 64).digest());
        assert_eq!(feedback(15, 0).branch_bias[0], 0);
        assert_eq!(feedback(18, 1).branch_bias[0], 0);
        assert_eq!(feedback(u32::MAX, u32::MAX).branch_bias[0], 0);
        assert_eq!(branch_directions(&[0; 15], 16, 1), [0; branch_profile::MAX_SITES]);
        assert_eq!(branch_directions(&[0; 16], 8, 2), [0; branch_profile::MAX_SITES]);
    }

    #[test]
    fn host_live_tier2_preserves_wide_rest_arguments_and_getter_side_effects() {
        let js = concat!(
            include_str!("../tests/js/live-tier2-promotion.js"),
            "\nserve(function () { return new Response(probePromotion()); });",
        );
        let prepared = crate::http::prepared::compile_application(js, false).unwrap();
        let mut session = crate::http::Session::with_options(
            &prepared.module,
            Duration::from_secs(30),
            false,
            false,
        )
        .unwrap();
        let before = HOST_TEST_INSTALLS.get();
        let expected = "1:2:undefined|1:2:6:1:2:8|1:2:3:4|1:2:9:4";
        let run = |s: &mut crate::http::Session, id| get_body(s, id, "http://127.0.0.1/");
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut id = 1;
        // Warm eighth, invokeWide and readAcross, then issue a fresh request
        // after the turn boundary has actually swapped the table entries.
        while HOST_TEST_INSTALLS.get() < before + 3 {
            assert!(Instant::now() < deadline, "waiting for Tier 2 promotion");
            assert_eq!(run(&mut session, id), expected);
            id += 1;
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(run(&mut session, id), expected);
    }

    #[test]
    fn host_live_tier2_specializes_and_deopts_on_shape_delete_getter_and_prototype_epoch() {
        let js = r#"
function addPair(x, y) { return x + y; }
function mulPair(x, y) { return x * y; }
function subPair(x, y) { return x - y; }

function mutatingPair(x, y, target) {
    delete target.a;
    target.extra = 999;
    Object.defineProperty(target, "after", {
        get: function () { return "mutated-getter"; },
        configurable: true,
    });
    return x + y;
}

function renderNode(node, opts, fn) {
    var t = node.a;
    var p = node.b;
    var c = node.c;
    var absent = node.__c;
    var nul = node.nul;
    var hook = opts.hook;
    var computed = fn(t, p, node);
    var after = node.after;
    if (hook !== undefined) {
        computed = hook(computed, c);
    }
    return (
        String(computed) + "|" +
        String(c) + "|" +
        (absent === undefined ? "undef" : "val:" + String(absent)) + "|" +
        (nul === null ? "null" : "bad:" + String(nul)) + "|" +
        String(after)
    );
}

var baseOpts = { mode: 1 };

serve(function (req) {
    var u = new URL(req.url);
    var mode = u.searchParams.get("mode") || "warm";
    if (mode === "warm") {
        var out = "";
        for (var i = 0; i < 40; i++) {
            out = renderNode(
                { a: i, b: 10, c: "ok", nul: null, after: "orig" },
                baseOpts,
                i % 2 === 0 ? addPair : mulPair
            );
        }
        return new Response(out);
    }
    if (mode === "reorder") {
        return new Response(renderNode({ after: "reo", b: 7, a: 30, c: "flip", nul: null }, baseOpts, addPair));
    }
    if (mode === "delete") {
        var d = { a: 50, b: 10, c: "del", nul: null, after: "post" };
        delete d.a;
        return new Response(renderNode(d, baseOpts, addPair));
    }
    if (mode === "getter") {
        var hits = 0;
        var g = { a: 1, b: 20, c: "get", nul: null, after: "gpost" };
        Object.defineProperty(g, "a", {
            get: function () { hits++; return 99; },
            configurable: true,
        });
        return new Response(renderNode(g, baseOpts, addPair) + "|hits=" + hits);
    }
    if (mode === "mid_mutate") {
        return new Response(renderNode({ a: 12, b: 30, c: "mid", nul: null, after: "orig" }, baseOpts, mutatingPair));
    }
    if (mode === "third_callee") {
        return new Response(renderNode({ a: 25, b: 8, c: "sub", nul: null, after: "s" }, baseOpts, subPair));
    }
    if (mode === "type_error") {
        try {
            renderNode({ a: 1, b: 2, c: "bad", nul: null, after: "b" }, baseOpts, 12345);
            return new Response("no-error");
        } catch (e) {
            return new Response("err:" + (e instanceof TypeError));
        }
    }
    if (mode === "hook") {
        return new Response(renderNode({ a: 4, b: 5, c: "live", nul: null, after: "h" },
            { hook: function (value, arg) { return value + arg; } }, addPair));
    }
    if (mode === "proto_epoch") {
        Object.defineProperty(Object.prototype, "__c", {
            get: function () { return "from-proto"; },
            configurable: true,
        });
        var res1 = renderNode({ a: 4, b: 5, c: "watched", nul: null, after: "w" }, baseOpts, addPair);
        delete Object.prototype.__c;
        var res2 = renderNode({ a: 4, b: 5, c: "restored", nul: null, after: "r" }, baseOpts, addPair);
        return new Response(res1 + "&&" + res2);
    }
    return new Response("unknown");
});
"#;

        let hints_before = global_telemetry().branch_hints.load(Ordering::Relaxed);
        let installs_before = HOST_TEST_INSTALLS.get();
        let prop_before = global_telemetry().specialized_prop_sites.load(Ordering::Relaxed);
        let hoisted_before = global_telemetry().hoisted_receiver_reads.load(Ordering::Relaxed);
        let neg_before = global_telemetry().folded_negative_reads.load(Ordering::Relaxed);
        let calls_before = global_telemetry().specialized_call_sites.load(Ordering::Relaxed);

        let prepared = crate::http::prepared::compile_application(js, true)
            .expect("compile HTTP application with Tier-2 instrumentation");
        let mut session = crate::http::Session::with_options(
            &prepared.module,
            Duration::from_secs(30),
            false,
            false,
        )
        .expect("start HTTP session");

        // Turn 1 & Turn 2 (80 calls to `renderNode`, crossing DEFAULT_HEAT_THRESHOLD = 64).
        assert_eq!(
            get_body(&mut session, 1, "http://127.0.0.1/?mode=warm"),
            "390|ok|undef|null|orig"
        );
        assert_eq!(
            get_body(&mut session, 2, "http://127.0.0.1/?mode=warm"),
            "390|ok|undef|null|orig"
        );

        // Wait for background compilation thread and run turn 3 to install Tier-2 into `$fs_scalar_code_table`.
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut req_id = 3u32;
        while HOST_TEST_INSTALLS.get() <= installs_before {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for background Tier-2 installation"
            );
            std::thread::sleep(Duration::from_millis(15));
            assert_eq!(
                get_body(&mut session, req_id, "http://127.0.0.1/?mode=warm"),
                "390|ok|undef|null|orig"
            );
            req_id += 1;
        }

        assert!(
            global_telemetry().branch_hints.load(Ordering::Relaxed) > hints_before,
            "expected branch feedback to reach the background compiler"
        );
        assert!(
            global_telemetry().specialized_prop_sites.load(Ordering::Relaxed) >= prop_before + 4,
            "expected specialized property read sites"
        );
        assert!(
            global_telemetry().hoisted_receiver_reads.load(Ordering::Relaxed) >= hoisted_before + 2,
            "expected dominating local-receiver $PropertyValuesArray hoisting"
        );
        assert!(
            global_telemetry().folded_negative_reads.load(Ordering::Relaxed) > neg_before,
            "expected watched negative-absence undefined fold"
        );
        assert!(
            global_telemetry().specialized_call_sites.load(Ordering::Relaxed) > calls_before,
            "expected bimorphic dynamic call-target specialization"
        );

        // Exercise adversarial deopt & fallback invariants on the LIVE Tier-2 code!
        assert_eq!(
            get_body(&mut session, req_id + 1, "http://127.0.0.1/?mode=reorder"),
            "37|flip|undef|null|reo"
        );
        assert_eq!(
            get_body(&mut session, req_id + 2, "http://127.0.0.1/?mode=delete"),
            "NaN|del|undef|null|post"
        );
        assert_eq!(
            get_body(&mut session, req_id + 3, "http://127.0.0.1/?mode=getter"),
            "119|get|undef|null|gpost|hits=1"
        );
        assert_eq!(
            get_body(&mut session, req_id + 4, "http://127.0.0.1/?mode=mid_mutate"),
            "42|mid|undef|null|mutated-getter"
        );
        assert_eq!(
            get_body(&mut session, req_id + 5, "http://127.0.0.1/?mode=third_callee"),
            "17|sub|undef|null|s"
        );
        assert_eq!(
            get_body(&mut session, req_id + 6, "http://127.0.0.1/?mode=type_error"),
            "err:true"
        );
        // The previously untaken arm remains executable after promotion.
        assert_eq!(
            get_body(&mut session, req_id + 7, "http://127.0.0.1/?mode=hook"),
            "9live|live|undef|null|h"
        );
        assert_eq!(
            get_body(&mut session, req_id + 8, "http://127.0.0.1/?mode=proto_epoch"),
            "9|watched|val:from-proto|null|w&&9|restored|undef|null|r"
        );
    }

    #[test]
    fn tier2_sidecar_roundtrip_and_bounded_cache_eviction() {
        let _scope = CompileScope::enter();
        let js = r#"
function helper(o, cb) {
    return String(cb(o.x, o.y)) + ":" + String(o.z) + ":" + String(o.missing);
}
serve(function (req) {
    return new Response(helper({ x: 1, y: 2, z: 3 }, function (a, b) { return a + b; }));
});
"#;
        let _ = crate::http::compile_http(js).expect("compile http module");
        let uid = take_last_whole_unit_uid().expect("expected registered whole-program unit_uid");
        let bytes = save_templates_sidecar(uid)
            .expect("save sidecar")
            .expect("non-empty sidecar");
        {
            let mut reg = template_registry().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(old) = reg.map.remove(&uid) {
                reg.bytes = reg.bytes.saturating_sub(old.estimated_bytes);
            }
            reg.order.retain(|&u| u != uid);
        }
        assert!(lookup_unit_templates(uid).is_none());
        let loaded_uid = load_templates_sidecar(&bytes).expect("load sidecar");
        assert_eq!(loaded_uid, uid);
        let tpl = lookup_unit_templates(uid).expect("restored templates");
        assert!(!tpl.candidates.is_empty());

        // Verify explicit byte & entry bounds on BoundedArtifactCache (`AGENTS.md`).
        let mut cache = BoundedArtifactCache::default();
        let payload: Arc<[u8]> = vec![0xabu8; 128 * 1024].into(); // 128 KiB each
        for i in 0..400u32 {
            let mut bd = [0u8; 32];
            bd[..4].copy_from_slice(&i.to_le_bytes());
            cache.insert(
                Tier2BatchCacheKey {
                    profile: 1,
                    unit_uid: 99,
                    batch_digest: bd,
                },
                CompiledTier2Batch {
                    watch_epoch: 0,
                    entries: vec![Tier2BatchEntry {
                        unit_uid: 99,
                        cand_idx: i,
                        code_idx: i,
                        is_wide: false,
                        depends_on_watch_epoch: false,
                    }],
                    bytes: payload.clone(),
                },
            );
            assert!(cache.map.len() <= MAX_TIER2_CWASM_ENTRIES);
            assert!(cache.bytes <= MAX_TIER2_CWASM_BYTES);
        }
        // 16 MiB / 128 KiB = 128 entries max.
        assert_eq!(cache.map.len(), 128);
        assert!(cache.bytes <= MAX_TIER2_CWASM_BYTES);
    }

    #[test]
    fn tier2_coalesces_multi_candidate_unit_with_direct_sibling_calls_and_local_ic_leaves() {
        let js = r#"
function formatLabel(item) {
    // Partially unspecialized sites + store site so the coalesced SplitUnit
    // Tier-2 module emits local `$fs_unit_read_at` / `$fs_unit_store_at` leaves!
    item.hits = (item.hits || 0) + 1;
    return item.sku + ":" + String(item.unwarmed);
}

function scoreSibling(item, opts, fn) {
    var base = item.base;
    var units = item.units;
    var absent = item.__c;
    var label = formatLabel(item);
    return String(fn(base, units)) + "|" + label + "|" + String(absent === undefined) + "|" + String(opts.pad);
}

globalThis.__runCoalesce = function () {
    return scoreSibling({ sku: "A1", base: 10, units: 3, hits: 0 }, { pad: 7 }, function (x, y) { return x * y; });
};
"#;
        let options = crate::JavascriptOptions::default();
        let artifact = crate::units::on_compiler_thread(|| {
            let _scope = CompileScope::enter();
            let rt = crate::units::runtime_metadata(crate::units::Variant::Script, options)?;
            crate::units::compile_script_in_runtime(&rt, js, &crate::TypeHints::default())
        })
        .expect("compile split unit with Tier-2 instrumentation");

        // Locate the registered `SplitUnit` template from the compiled unit's `offscript.tier2.uid` export.
        let wat_txt = wasmprinter::print_bytes(&artifact.wasm).expect("disassemble split unit");
        assert!(wat_txt.contains(UID_EXPORT), "expected Tier-2 uid export on split unit");

        let unit_tpl = {
            let reg = template_registry().lock().unwrap_or_else(|e| e.into_inner());
            reg.order
                .iter()
                .rev()
                .filter_map(|uid| reg.map.get(uid).cloned())
                .find(|u| {
                    matches!(u.link, OwnerLinkKind::SplitUnit { .. }) && u.candidates.len() >= 2
                })
                .expect("expected SplitUnit template with >= 2 candidates")
        };

        // Build synthetic feedback for BOTH `formatLabel` and `scoreSibling` in one coalesced batch:
        // leave 1 property site in `formatLabel` unspecialized so `$fs_unit_read_at` / `$fs_unit_store_at`
        // must be emitted locally inside the coalesced Tier-2 `.wasm`!
        let mut batch = BTreeMap::new();
        for (idx, cand) in unit_tpl.candidates.iter().enumerate() {
            let mut props = BTreeMap::new();
            if let Some(&(first_site, kind)) = cand.prop_sites.first() {
                if kind != PropSiteKind::StoreNamed {
                    props.insert(
                        first_site,
                        SiteFeedback::OwnData {
                            primary: (12, 0),
                            secondaries: vec![(15, 1)],
                        },
                    );
                }
            }
            if !props.is_empty() {
                batch.insert(
                    idx as u32,
                    Tier2Feedback {
                        watch_epoch: 1,
                        prop_sites: props,
                        call_sites: Vec::new(),
                        branch_bias: [0; branch_profile::MAX_SITES],
                        depends_on_watch_epoch: false,
                    },
                );
            }
        }
        assert!(batch.len() >= 2, "expected >= 2 co-hot candidates in batch");

        let coalesced_wasm =
            specialize_unit_batch_wasm(&unit_tpl, &batch).expect("compile coalesced unit Tier-2 wasm");
        let coalesced_wat =
            wasmprinter::print_bytes(&coalesced_wasm).expect("disassemble coalesced Tier-2 wasm");

        // 1. Every candidate in the batch is exported from the SINGLE coalesced `.wasm`.
        for &c_idx in batch.keys() {
            let exp = entry_export_name(c_idx);
            assert!(
                coalesced_wat.contains(&exp),
                "missing coalesced export {exp} in Tier-2 module"
            );
        }

        // 2. Unit-local IC leaves (`fs_unit_read_at` / `fs_unit_store_at`) are defined locally
        //    (NOT imported from `runtime.cwasm`, which doesn't even export `fs_unit_read_at`!).
        assert!(
            !coalesced_wat.contains("\"func/fs_unit_read_at\"")
                && !coalesced_wat.contains("\"func/fs_unit_store_at\""),
            "unit-local IC leaves must never be imported from runtime"
        );

        // 3. Validate & Cranelift-compile (`Inlining::Yes`) the coalesced `.wasm` to bare-metal `.cwasm`!
        #[cfg(feature = "unikernel-vm")]
        {
            let cwasm = crate::unikernel_dynamic::precompile_dynamic_cwasm(
                &coalesced_wasm,
                crate::JavascriptOptions::default(),
                2 * 1024 * 1024,
                &crate::unikernel_dynamic::DynamicTelemetry::default(),
            )
            .expect("coalesced multi-function Tier-2 wasm must validate and Cranelift-compile cleanly");
            assert!(!cwasm.is_empty());
        }
    }

    #[test]
    fn tier2_fuses_cross_unit_super_module_with_wide_calls_and_cross_package_inlining() {
        #[derive(Clone)]
        struct LinkedTestMod {
            key: String,
            unit_uid: u64,
            ctrl_addr: u32,
            instance: wasmtime::Instance,
        }

        fn rt_get_i32(
            caller: &mut wasmtime::Caller<'_, crate::host::Host>,
            rt: wasmtime::Instance,
            name: &str,
        ) -> i32 {
            rt.get_global(&mut *caller, name)
                .unwrap_or_else(|| panic!("missing runtime global {name}"))
                .get(&mut *caller)
                .i32()
                .expect("expected i32 global")
        }

        fn rt_set_i32(
            caller: &mut wasmtime::Caller<'_, crate::host::Host>,
            rt: wasmtime::Instance,
            name: &str,
            val: u32,
        ) {
            rt.get_global(&mut *caller, name)
                .unwrap_or_else(|| panic!("missing runtime global {name}"))
                .set(&mut *caller, wasmtime::Val::I32(val as i32))
                .expect("set runtime i32 global");
        }

        fn rt_read_u32(bytes: &[u8], off: usize) -> u32 {
            u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap())
        }

        fn rt_ensure_arena(
            caller: &mut wasmtime::Caller<'_, crate::host::Host>,
            rt: wasmtime::Instance,
            memory: wasmtime::Memory,
            bytes: usize,
        ) -> u32 {
            let need = ((bytes as u32).wrapping_add(7)) & !7;
            let cur_start = (rt_get_i32(caller, rt, "global/fs_arena_start") as u32 + 7) & !7;
            let cur_end = rt_get_i32(caller, rt, "global/fs_arena_end") as u32;
            if cur_start != 0 && cur_end >= cur_start && (cur_end - cur_start) >= need {
                rt_set_i32(caller, rt, "global/fs_arena_start", cur_start);
                return cur_start;
            }
            let pages = u64::from(need.div_ceil(65_536).max(2));
            let prev_pages = memory.grow(&mut *caller, pages).expect("grow arena memory") as u32;
            let new_start = prev_pages * 65_536;
            let new_end = (prev_pages + pages as u32) * 65_536;
            rt_set_i32(caller, rt, "global/fs_arena_start", new_start);
            rt_set_i32(caller, rt, "global/fs_arena_end", new_end);
            new_start
        }

        fn rt_alloc_arena(
            caller: &mut wasmtime::Caller<'_, crate::host::Host>,
            rt: wasmtime::Instance,
            memory: wasmtime::Memory,
            bytes: usize,
        ) -> u32 {
            let start = rt_ensure_arena(caller, rt, memory, bytes);
            let end = rt_get_i32(caller, rt, "global/fs_arena_end") as u32;
            let aligned = ((bytes as u32).wrapping_add(7)) & !7;
            rt_set_i32(caller, rt, "global/fs_arena_start", start + aligned);
            assert!(start + aligned <= end);
            start
        }

        fn rt_fnv_utf16(bytes: &[u8]) -> u32 {
            bytes.chunks_exact(2).fold(0x811c_9dc5_u32, |hash, pair| {
                let unit = u16::from_le_bytes([pair[0], pair[1]]);
                (hash ^ u32::from(unit)).wrapping_mul(16_777_619)
            })
        }

        fn rt_insert_name_index(
            data: &mut [u8],
            index: usize,
            slots: usize,
            offset: u32,
            u16_len: u32,
            hash: u32,
        ) {
            let mut slot = ((u64::from(hash) * slots as u64) >> 32) as usize;
            for _ in 0..slots {
                let at = index + slot * 8;
                if data[at..at + 4] == [0, 0, 0, 0] {
                    data[at..at + 4].copy_from_slice(&offset.to_le_bytes());
                    data[at + 4..at + 8].copy_from_slice(&u16_len.to_le_bytes());
                    return;
                }
                slot = if slot + 1 == slots { 0 } else { slot + 1 };
            }
            panic!("unit name index full");
        }

        fn rt_register_names(
            caller: &mut wasmtime::Caller<'_, crate::host::Host>,
            rt: wasmtime::Instance,
            memory: wasmtime::Memory,
            names: &[(u32, Vec<u8>)],
        ) {
            if names.is_empty() {
                return;
            }
            let mut table = rt_get_i32(caller, rt, "global/fs_unit_names") as usize;
            let first = if table == 0 {
                0usize
            } else {
                rt_read_u32(memory.data(&*caller), table) as usize
            };
            let count = first + names.len();
            if rt_get_i32(caller, rt, "global/fs_unit_data_start") == 0 {
                rt_set_i32(caller, rt, "global/fs_unit_data_start", names[0].0);
            }
            let capacity = rt_get_i32(caller, rt, "global/fs_unit_names_capacity") as usize;
            if table == 0 || capacity < count {
                let new_cap = (count * 2).max(64);
                let moved = rt_alloc_arena(caller, rt, memory, 4 + new_cap * 8) as usize;
                rt_set_i32(caller, rt, "global/fs_unit_names_capacity", new_cap as u32);
                if first != 0 {
                    memory
                        .data_mut(&mut *caller)
                        .copy_within(table + 4..table + 4 + first * 8, moved + 4);
                }
                rt_set_i32(caller, rt, "global/fs_unit_names", moved as u32);
                table = moved;
            }
            {
                let data = memory.data_mut(&mut *caller);
                for (i, (off, bytes)) in names.iter().enumerate() {
                    let at = table + 4 + (first + i) * 8;
                    data[at..at + 4].copy_from_slice(&off.to_le_bytes());
                    data[at + 4..at + 8].copy_from_slice(&((bytes.len() / 2) as u32).to_le_bytes());
                }
                data[table..table + 4].copy_from_slice(&(count as u32).to_le_bytes());
            }
            let size = rt_get_i32(caller, rt, "global/fs_unit_index_size") as usize;
            if size == 0 && rt_get_i32(caller, rt, "global/fs_string_index_size") == 0 {
                return;
            }
            let slots = (count * 4).max(64);
            let index = rt_alloc_arena(caller, rt, memory, slots * 8) as usize;
            memory.data_mut(&mut *caller)[index..index + slots * 8].fill(0);
            rt_set_i32(caller, rt, "global/fs_unit_index_offset", index as u32);
            rt_set_i32(caller, rt, "global/fs_unit_index_size", slots as u32);
            {
                let data = memory.data_mut(&mut *caller);
                for i in 0..count {
                    let offset = rt_read_u32(data, table + 4 + i * 8);
                    let u16_len = rt_read_u32(data, table + 8 + i * 8);
                    let s = offset as usize;
                    let hash = rt_fnv_utf16(&data[s..s + (u16_len as usize) * 2]);
                    rt_insert_name_index(data, index, slots, offset, u16_len, hash);
                }
            }
            rt_set_i32(caller, rt, "global/fs_unit_index_count", count as u32);
        }

        // 1. Define 3 separate ES module packages (`pkg:vnode`, `pkg:ssr`, `pkg:app`):
        //    - `pkg:vnode`: 1-param `isVNode(x)` small callee + 5-param wide `createVNode(t, p, k, r, o)`
        //      + unit-private string/object/global literals (`VNODE_BRAND`, object literal site).
        //    - `pkg:ssr`: 8-param wide recursive `renderTree(node, ctx, svg, sel, parent, asyncMode, opts, hooks)`
        //      calling `isVNode(node)` + `node.type(node.props)` + watched negative-absence `node.__c`.
        //    - `pkg:app`: `Card(props)` calling `createVNode` with 5 args (`$fs_call_wide8`),
        //      `Badge(props)` calling `createVNode` with 3 and 4 args (cross-width!),
        //      `formatSummary(a, b, c, d)` (4-arg `$fs_call_scalar4`), and `runSsr(mode)` calling
        //      `renderTree` with 8 args (`$fs_call_wide8`).
        let boot_js = r##"
const SOURCES = {
  "pkg:vnode": `
    const VNODE_BRAND = "vn";

    export function isVNode(x) {
      return x !== null && x !== undefined && x._vnodeTag === VNODE_BRAND;
    }

    export function createVNode(t, p, k, r, o) {
      const hasP = p !== null && p !== undefined;
      const keyVal = k !== undefined && k !== null ? k : (hasP ? p.key : null);
      const refVal = r !== undefined && r !== null ? r : (hasP ? p.ref : null);
      const varVal = hasP ? p.variant : undefined;
      const optTag = o !== undefined && o !== null ? o.tag : "plain";
      return {
        _vnodeTag: VNODE_BRAND,
        type: t,
        props: p,
        key: keyVal,
        ref: refVal,
        variant: varVal,
        opt: optTag,
      };
    }
  `,
  "pkg:ssr": `
    import { isVNode } from "pkg:vnode";

    const SSR_SEP = "|";

    export function renderTree(node, ctx, svg, sel, parent, asyncMode, opts, hooks) {
      if (!isVNode(node)) {
        return String(node);
      }
      const cached = node.__c;
      const prefix = ctx.prefix;
      const modeName = opts !== undefined && opts !== null ? opts.mode : "def";
      const t = node.type;
      if (typeof t === "function") {
        const sub = t(node.props);
        return renderTree(sub, ctx, svg, sel, node, asyncMode, opts, hooks);
      }
      const props = node.props;
      const inner = props.children !== undefined
        ? renderTree(props.children, ctx, svg, sel, node, asyncMode, opts, hooks)
        : String(props.text);
      const cacheStr = cached === undefined ? "miss" : ("hit:" + String(cached));
      const varStr = node.variant === undefined ? "-" : String(node.variant);
      return prefix + "<" + String(t) + ":" + String(node.key) + ":" + String(node.opt) + ":" + varStr + ":" + String(svg) + ":" + modeName + SSR_SEP + cacheStr + ">" + inner + "</" + String(t) + ">";
    }
  `,
  "pkg:app": `
    import { createVNode } from "pkg:vnode";
    import { renderTree } from "pkg:ssr";

    const APP_TAG = "app";

    export function formatSummary(html, ctx, opts, turnIdx) {
      if (APP_TAG === "") return html;
      return ctx.prefix + opts.mode + turnIdx + html;
    }

    export function Badge(props) {
      const label = props.label;
      const count = props.count;
      const badgeKind = props.kind;
      if (badgeKind === "bold") {
        return createVNode("b", { text: label + "=" + String(count), count: count }, "kb", "rb");
      }
      return createVNode("span", { text: label + ":" + String(count), variant: "pill", extra: 1 }, "ks");
    }

    export function Card(props) {
      const title = props.title;
      const count = props.count;
      const kind = props.kind;
      const badge = createVNode(Badge, { label: title, count: count, kind: kind }, "kbadge", null, { tag: "sub" });
      return createVNode("div", { title: title, count: count, children: badge }, "kcard", null, { tag: "root" });
    }

    export function AlertCard(props) {
      return createVNode("section", { text: "ALERT:" + String(props.title), variant: "warn", extra: 2 }, "kalert", null, { tag: "alert" });
    }

    export function runSsr(mode) {
      const hooks = { fmt: formatSummary };
      if (mode === "warm_a") {
        const ctx = { prefix: "P:" };
        const opts = { mode: "ssr" };
        const root = createVNode(Card, { title: "item", count: 10, kind: "pill" }, "kroot", null, { tag: "entry" });
        const html = renderTree(root, ctx, false, null, null, false, opts, hooks);
        return hooks.fmt(html, ctx, opts, 10);
      }
      if (mode === "warm_b") {
        const ctx = { alt: 1, prefix: "P:" };
        const opts = { extra: true, mode: "ssr" };
        const root = createVNode(Card, { kind: "bold", title: "item", count: 21, flag: 1 }, "kroot", null, { tag: "entry" });
        const html = renderTree(root, ctx, false, null, null, false, opts, hooks);
        return hooks.fmt(html, ctx, opts, 21);
      }
      const ctx = { prefix: "P:" };
      const opts = { mode: "ssr" };
      if (mode === "single") {
        const root = createVNode(Card, { title: "hello", count: 7, kind: "pill" }, "kroot", null, { tag: "entry" });
        const html = renderTree(root, ctx, false, null, null, false, opts, hooks);
        return hooks.fmt(html, ctx, opts, 1);
      }
      if (mode === "reorder") {
        const rCtx = { z: 0, prefix: "R:" };
        const rOpts = { z: 2, mode: "reo" };
        const root = createVNode(Card, { extra: 9, kind: "bold", count: 42, title: "flip" }, "kflip", null, { z: 1, tag: "reo" });
        const html = renderTree(root, rCtx, true, null, null, false, rOpts, hooks);
        return hooks.fmt(html, rCtx, rOpts, 2);
      }
      if (mode === "delete") {
        const p = { title: "del", count: 5, kind: "pill" };
        delete p.kind;
        const root = createVNode(Card, p, "kdel", null, { tag: "del" });
        return renderTree(root, ctx, false, null, null, false, opts, hooks);
      }
      if (mode === "getter") {
        let hits = 0;
        const p = { title: "base", count: 9, kind: "pill" };
        Object.defineProperty(p, "title", {
          get() { hits++; return "dyn-get"; },
          configurable: true,
        });
        const root = createVNode(Card, p, "kget", null, { tag: "get" });
        return renderTree(root, ctx, false, null, null, false, opts, hooks) + "|hits=" + String(hits);
      }
      if (mode === "third_callee") {
        const root = createVNode(AlertCard, { title: "fire" }, "k3", null, { tag: "t3" });
        return renderTree(root, ctx, false, null, null, false, opts, hooks);
      }
      if (mode === "arity_mismatch") {
        const v2 = createVNode("i", { text: "short" });
        return renderTree(v2, ctx, false, null);
      }
      if (mode === "proto_epoch") {
        Object.defineProperty(Object.prototype, "__c", {
          get() { return "proto-hit"; },
          configurable: true,
        });
        try {
          const root = createVNode(Card, { title: "ep", count: 3, kind: "pill" }, "kep", null, { tag: "ep" });
          return renderTree(root, ctx, false, null, null, false, opts, hooks);
        } finally {
          delete Object.prototype.__c;
        }
      }
      return "unknown:" + String(mode);
    }

    globalThis.__superRun = runSsr;
  `
};

const hostCompile = __es.module_set_compile(function (kind, a, b) {
  const op = kind & 0xff;
  if (op === 6) return hostCompile(6, a, b);
  if (op === 7) {
    if (__es.module_map[b] !== undefined) return b;
    return hostCompile(6, b, SOURCES[b]);
  }
  return hostCompile(kind, a, b);
});
__es.module_link_entry("pkg:app", SOURCES["pkg:app"]);
__es.module_evaluate_entry();
__es.module_check();
"##;

        let warm_js = r#"
var lastWarm = "";
for (var i = 0; i < 90; i++) {
  lastWarm = globalThis.__superRun(i % 2 === 0 ? "warm_a" : "warm_b");
}
print(lastWarm);
"#;

        let page_scripts = [
            boot_js,
            warm_js,
            r#"print(globalThis.__superRun("single"));"#,
            r#"print(globalThis.__superRun("reorder"));"#,
            r#"print(globalThis.__superRun("delete"));"#,
            r#"print(globalThis.__superRun("getter"));"#,
            r#"print(globalThis.__superRun("third_callee"));"#,
            r#"print(globalThis.__superRun("arity_mismatch"));"#,
            r#"print(globalThis.__superRun("proto_epoch"));"#,
        ];

        let options = crate::JavascriptOptions::default();
        let linked_rt = crate::units::testing::linked(crate::units::Variant::Script, options);
        let engine = crate::units::testing::engine().clone();
        let page_wasm = crate::units::on_compiler_thread(|| {
            let rt = crate::units::runtime_metadata(crate::units::Variant::Script, options)?;
            Ok(rt.compile_page(&page_scripts)?.wasm)
        })
        .expect("compile bootstrap page unit");
        let page_mod = wasmtime::Module::new(&engine, &page_wasm).expect("page module");
        let linker = crate::host::linker(&engine).expect("host linker");
        let mut store = wasmtime::Store::new(&engine, crate::host::Host::default());
        crate::host::configure_gc_heap(&mut store);
        let (runtime_inst, page_inst) =
            crate::units::instantiate(&mut store, &linker, &linked_rt.module, &page_mod)
                .expect("instantiate runtime + page");

        let memory = runtime_inst
            .get_memory(&mut store, "memory")
            .expect("runtime memory");
        let linked_mods: Arc<Mutex<Vec<LinkedTestMod>>> = Arc::new(Mutex::new(Vec::new()));
        let names_gen = Arc::new(AtomicU64::new(1));

        {
            let linked_mods_cl = linked_mods.clone();
            let names_gen_cl = names_gen.clone();
            let dyn_compiler = wasmtime::Func::wrap(
                &mut store,
                move |mut caller: wasmtime::Caller<'_, crate::host::Host>,
                      kind: i32,
                      at: i32,
                      plen: i32,
                      blen: i32|
                      -> wasmtime::Result<Option<wasmtime::Func>> {
                    if kind == -2 {
                        return Ok(runtime_inst.get_func(&mut caller, "func/fs_realm_supported"));
                    }
                    let dkind = crate::units::DynamicKind::from_i32(kind & 0xff)
                        .expect("valid dynamic kind");
                    assert_eq!(dkind, crate::units::DynamicKind::Module);

                    let (mod_key, mod_src, names_arc) = {
                        let data = memory.data(&caller);
                        let p_start = at as usize;
                        let p_end = p_start + (plen as usize) * 2;
                        let b_end = p_end + (blen as usize) * 2;
                        let decode = |s: &[u8]| -> String {
                            let u: Vec<u16> = s
                                .chunks_exact(2)
                                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                                .collect();
                            String::from_utf16(&u).expect("valid utf16 dynamic source")
                        };
                        let key_str = decode(&data[p_start..p_end]);
                        let src_str = decode(&data[p_end..b_end]);

                        let tbl = {
                            let g = runtime_inst
                                .get_global(&mut caller, "global/fs_unit_names")
                                .unwrap();
                            g.get(&mut caller).i32().unwrap() as usize
                        };
                        let data = memory.data(&caller);
                        let mut existing = Vec::new();
                        if tbl != 0 {
                            let cnt = rt_read_u32(data, tbl) as usize;
                            existing.reserve(cnt);
                            for i in 0..cnt {
                                let off = rt_read_u32(data, tbl + 4 + i * 8);
                                let ulen = rt_read_u32(data, tbl + 8 + i * 8) as usize;
                                existing.push((
                                    off,
                                    data[off as usize..off as usize + ulen * 2].to_vec(),
                                ));
                            }
                        }
                        (key_str, src_str, Arc::from(existing))
                    };

                    let table_length = runtime_inst
                        .get_table(&mut caller, "table/fs_js_code_table")
                        .expect("js code table")
                        .size(&caller) as usize;
                    let reserve = 64 * 1024 + mod_src.len() * 4;
                    let data_start = rt_ensure_arena(&mut caller, runtime_inst, memory, reserve);
                    let cur_gen = names_gen_cl.fetch_add(1, Ordering::Relaxed);

                    let req = crate::units::DynamicRequest {
                        kind: crate::units::DynamicKind::Module,
                        strict_caller: false,
                        in_function: false,
                        in_parameters: false,
                        in_derived_constructor: false,
                        in_field_initializer: false,
                        has_new_target: false,
                        in_method: false,
                        in_class: false,
                        in_with: false,
                        in_parameter_expressions: false,
                        parameters: mod_key.clone(),
                        body: mod_src,
                        names: names_arc,
                        names_key: (999_999, cur_gen),
                        data_start,
                        names_start: None,
                        table_length,
                        param_feedback: Default::default(),
                        script_call_feedback: Default::default(),
                    };

                    let unit = crate::units::on_compiler_thread(move || {
                        let _scope = CompileScope::enter();
                        let rt = crate::units::runtime_metadata(
                            crate::units::Variant::Script,
                            options,
                        )?;
                        rt.compile_dynamic(&req)
                            .map_err(|e| anyhow::anyhow!("{e:?}"))
                    })
                    .expect("compile dynamic ES module SplitUnit with Tier-2 instrumentation");

                    let used_aligned = ((unit.data.len() as u32).wrapping_add(7)) & !7;
                    let arena_end = rt_get_i32(&mut caller, runtime_inst, "global/fs_arena_end") as u32;
                    assert!(data_start + used_aligned <= arena_end);
                    rt_set_i32(
                        &mut caller,
                        runtime_inst,
                        "global/fs_arena_start",
                        data_start + used_aligned,
                    );
                    memory
                        .write(&mut caller, data_start as usize, &unit.data)
                        .expect("write dynamic module data");
                    rt_register_names(&mut caller, runtime_inst, memory, &unit.names);

                    let unit_mod = wasmtime::Module::new(caller.engine(), &unit.wasm)
                        .expect("compile dynamic ES module Wasm");
                    let mut imports = Vec::with_capacity(unit_mod.imports().len());
                    for imp in unit_mod.imports() {
                        let ext = runtime_inst
                            .get_export(&mut caller, imp.name())
                            .unwrap_or_else(|| panic!("runtime missing export {}", imp.name()));
                        imports.push(ext);
                    }
                    let owner_inst = wasmtime::Instance::new(&mut caller, &unit_mod, &imports)
                        .expect("instantiate dynamic ES module");

                    let unit_uid = owner_inst
                        .get_global(&mut caller, UID_EXPORT)
                        .expect("SplitUnit offscript.tier2.uid export")
                        .get(&mut caller)
                        .i64()
                        .unwrap() as u64;
                    let ctrl_addr = owner_inst
                        .get_global(&mut caller, CTRL_EXPORT)
                        .expect("SplitUnit offscript.tier2.ctrl export")
                        .get(&mut caller)
                        .i32()
                        .unwrap() as u32;

                    linked_mods_cl
                        .lock()
                        .unwrap()
                        .push(LinkedTestMod {
                            key: mod_key,
                            unit_uid,
                            ctrl_addr,
                            instance: owner_inst,
                        });

                    Ok(owner_inst.get_func(&mut caller, "offscript.dynamic"))
                },
            );
            runtime_inst
                .get_global(&mut store, "global/fs_dynamic_compiler")
                .expect("fs_dynamic_compiler global")
                .set(&mut store, wasmtime::Val::FuncRef(Some(dyn_compiler)))
                .expect("install test dynamic module compiler");
        }

        page_inst
            .get_typed_func::<(), ()>(&mut store, crate::units::PAGE_START)
            .expect("PAGE_START")
            .call(&mut store, ())
            .expect("start runtime");
        let page_script_fn = page_inst
            .get_typed_func::<i32, i32>(&mut store, crate::units::PAGE_SCRIPT)
            .expect("PAGE_SCRIPT");

        let run_step = |store: &mut wasmtime::Store<crate::host::Host>, idx: i32| -> String {
            store.data_mut().stdout.clear();
            let failed = page_script_fn
                .call(&mut *store, idx)
                .unwrap_or_else(|e| panic!("page script {idx} trapped: {e:#}"));
            assert_eq!(
                failed,
                0,
                "page script {idx} threw JS error: {}",
                String::from_utf8_lossy(&store.data().stdout)
            );
            String::from_utf8(std::mem::take(&mut store.data_mut().stdout))
                .expect("utf8 stdout")
                .trim_end_matches('\n')
                .to_owned()
        };

        // Link & evaluate the 3 separate dynamic ES module SplitUnits (`pkg:app`, `pkg:vnode`, `pkg:ssr`).
        let _ = run_step(&mut store, 0);
        let mods = linked_mods.lock().unwrap().clone();
        assert_eq!(mods.len(), 3, "expected 3 distinct dynamic ES module SplitUnits");
        let vnode_mod = mods.iter().find(|m| m.key == "pkg:vnode").expect("pkg:vnode");
        let ssr_mod = mods.iter().find(|m| m.key == "pkg:ssr").expect("pkg:ssr");
        let app_mod = mods.iter().find(|m| m.key == "pkg:app").expect("pkg:app");

        let vnode_tpl = lookup_unit_templates(vnode_mod.unit_uid).expect("vnode templates");
        let ssr_tpl = lookup_unit_templates(ssr_mod.unit_uid).expect("ssr templates");
        let app_tpl = lookup_unit_templates(app_mod.unit_uid).expect("app templates");
        assert!(
            vnode_tpl.candidates.iter().any(|c| c.is_wide),
            "expected 5-param createVNode to be a wide candidate in $fs_wide_code_table"
        );
        assert!(
            !vnode_tpl.small_callees.is_empty(),
            "expected 1-param isVNode to be a SmallCalleeTemplate in pkg:vnode"
        );
        assert!(
            ssr_tpl.candidates.iter().any(|c| c.is_wide),
            "expected 8-param renderTree to be a wide candidate in $fs_wide_code_table"
        );
        assert!(
            app_tpl.candidates.len() >= 3,
            "expected Card, Badge, and runSsr candidates in pkg:app"
        );

        assert!(
            app_tpl.candidates.iter().any(|c| c.call_sites.iter().any(|site| site.arity == 4)),
            "expected four-argument calls to produce call-IC feedback"
        );

        // Warm all 3 units so linear-memory property ICs, arity-1/3/4/8 dynamic call-ICs,
        // and Tier-2 heat rings populate naturally!
        let warm_tier1 = run_step(&mut store, 1);
        assert_eq!(
            warm_tier1,
            "P:ssr21P:<div:kcard:root:-:false:ssr|miss>P:<b:kb:plain:-:false:ssr|miss>item=21</b></div>",
            "unexpected warm_tier1={warm_tier1}"
        );

        // 2. Harvest IC + call-IC feedback from linear memory across all 3 units into
        //    `select_profitable_super_batch` and `specialize_super_batch_wasm`.
        let watch_epoch = runtime_inst
            .get_global(&mut store, "global/fs_watch_epoch")
            .and_then(|g| g.get(&mut store).i32())
            .unwrap_or(0);
        let registered_uids = [vnode_mod.unit_uid, ssr_mod.unit_uid, app_mod.unit_uid];

        let (selected, super_wasm, submitted_batch) = {
            let mem_bytes = memory.data(&store);
            let mut raw_units: Vec<RawSuperUnitWindow<'_>> = Vec::with_capacity(3);
            for m in [&vnode_mod, &ssr_mod, &app_mod] {
                let ctrl = m.ctrl_addr as usize;
                let ring_w = read_i32_le(mem_bytes, ctrl).unwrap_or(0) as u32;
                let mut ring_r = read_i32_le(mem_bytes, ctrl + 4).unwrap_or(0) as u32;
                assert!(
                    ring_w > ring_r,
                    "expected hot candidates in linear-memory ring for {}",
                    m.key
                );
                let mut cands = Vec::new();
                while ring_r != ring_w {
                    let slot = ctrl
                        + (CTRL_HEADER_BYTES as usize)
                        + ((ring_r & RING_MASK) as usize) * 16;
                    let c_idx = read_i32_le(mem_bytes, slot).unwrap_or(-1);
                    let pb = read_i32_le(mem_bytes, slot + 4).unwrap_or(0) as usize;
                    let plens = read_i32_le(mem_bytes, slot + 8).unwrap_or(0) as u32;
                    let cb = read_i32_le(mem_bytes, slot + 12).unwrap_or(0) as usize;
                    let pl = (plens & 0xffff) as usize;
                    let cl = (plens >> 16) as usize;
                    if c_idx >= 0 {
                        cands.push(RawCandidateWindow {
                            cand_idx: c_idx as u32,
                            prop_window: &mem_bytes[pb..pb + pl],
                            call_window: &mem_bytes[cb..cb + cl],
                        });
                    }
                    ring_r = ring_r.wrapping_add(1);
                }
                raw_units.push(RawSuperUnitWindow {
                    unit_uid: m.unit_uid,
                    candidates: cands,
                });
            }

            let selected = select_profitable_super_batch(watch_epoch, &raw_units, &registered_uids)
                .expect("expected profitable 3-unit cross-package Super-Module batch");
            assert_eq!(
                selected.len(),
                3,
                "bidirectional call-graph closure must fuse all 3 ES module units"
            );

            let prev_super = global_telemetry().super_modules.load(Ordering::Relaxed);
            let super_wasm = specialize_super_batch_wasm(&selected, &[])
                .expect("compile fused cross-unit Super-Module Tier-2 Wasm");
            assert!(
                global_telemetry().super_modules.load(Ordering::Relaxed) > prev_super,
                "expected Tier2Telemetry::super_modules to increment"
            );

            // Also verify `submit_tier2_super_job` + `poll_tier2_batch_job` + 0 ms cache hit!
            let eng_cl = engine.clone();
            let precompile: PrecompileFn = Arc::new(move |w: &[u8]| {
                let cw = eng_cl
                    .precompile_module(w)
                    .map_err(|e| anyhow::anyhow!("{e:#}"))?;
                Ok(cw.into())
            });
            let test_profile = 0x55aa_0000_0000_0001u64;
            let batch = match submit_tier2_super_job(
                test_profile,
                watch_epoch,
                &raw_units,
                &registered_uids,
                precompile.clone(),
            ) {
                SubmitBatchOutcome::Ready(b) => b,
                SubmitBatchOutcome::Pending(key) => {
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                    loop {
                        match poll_tier2_batch_job(&key) {
                            PollBatchOutcome::Ready(b) => break b,
                            PollBatchOutcome::Pending => {
                                assert!(std::time::Instant::now() < deadline, "super job timed out");
                                std::thread::sleep(std::time::Duration::from_millis(10));
                            }
                            PollBatchOutcome::Failed => panic!("background super job failed"),
                        }
                    }
                }
                SubmitBatchOutcome::Skipped => panic!("expected super job submission, got Skipped"),
            };
            let prev_hits = global_telemetry().cache_hits.load(Ordering::Relaxed);
            match submit_tier2_super_job(
                test_profile,
                watch_epoch,
                &raw_units,
                &registered_uids,
                precompile,
            ) {
                SubmitBatchOutcome::Ready(_) => {}
                _ => panic!("second worker submission must hit BoundedArtifactCache in 0 ms"),
            }
            assert!(global_telemetry().cache_hits.load(Ordering::Relaxed) > prev_hits);

            (selected, super_wasm, batch)
        };

        // 3. Disassemble with `wasmprinter::print_bytes` and verify exports, direct cross-unit
        //    calls (zero indirect table calls for fused targets), and per-owner imports!
        let super_wat =
            wasmprinter::print_bytes(&super_wasm).expect("disassemble fused Super-Module Wasm");

        let mut expected_codes = Vec::new();
        for (u, entries) in &selected {
            let owner_mod_name = owner_import_module_for(u.unit_uid);
            assert!(
                super_wat.contains(&format!("\"{owner_mod_name}\"")),
                "expected per-owner import module {owner_mod_name} in Super-Module WAT"
            );
            for &c_idx in entries.keys() {
                let cand = u.candidate(c_idx).unwrap();
                expected_codes.push((u.unit_uid, cand.code_idx, cand.is_wide));
                let exp = code_export_name(cand.code_idx);
                assert!(
                    super_wat.contains(&format!("\"{exp}\"")),
                    "missing fused export {exp} for unit {:016x} cand {c_idx}",
                    u.unit_uid
                );
            }
        }
        assert!(
            expected_codes.iter().any(|&(_, _, w)| w)
                && expected_codes.iter().any(|&(_, _, w)| !w),
            "expected both wide ($fs_wide_code_table) and scalar ($fs_scalar_code_table) fused entries"
        );
        assert_eq!(submitted_batch.entries.len(), expected_codes.len());
        assert!(
            submitted_batch.entries.iter().any(|e| e.is_wide)
                && submitted_batch.entries.iter().any(|e| !e.is_wide)
        );
        assert!(
            submitted_batch.entries.iter().any(|e| e.depends_on_watch_epoch),
            "expected watched NegativeAbsence epoch dependency on fused entries"
        );
        // Verify cross-unit calls emit direct `call` / `return_call` with ZERO indirect table
        // calls for any fused candidate or cloned cross-package small callee:
        // - `"table/fs_wide_code_table"` is not even imported because 100% of wide calls
        //   (`createVNode` in `pkg:vnode` and recursive `renderTree` in `pkg:ssr`) are direct!
        // - No `i32.const <code_idx>` table-slot operand precedes `call_indirect` / `return_call_indirect`.
        assert!(
            !super_wat.contains("\"table/fs_wide_code_table\""),
            "fused wide targets must use direct call/return_call without importing fs_wide_code_table"
        );
        let direct_tail_calls = super_wat.matches("return_call ").count();
        assert!(
            direct_tail_calls >= 20,
            "expected direct return_call across fused cross-unit call-site helpers (direct_return_call={direct_tail_calls})"
        );
        let mut fused_target_codes: HashSet<u32> =
            expected_codes.iter().map(|&(_, code, _)| code).collect();
        for tpl in [&vnode_tpl, &ssr_tpl, &app_tpl] {
            for &sc_code in tpl.small_callees.keys() {
                if let Ok(cu32) = u32::try_from(sc_code) {
                    fused_target_codes.insert(cu32);
                }
            }
        }
        assert!(fused_target_codes.len() >= 6);
        let wat_lines: Vec<&str> = super_wat.lines().map(str::trim).collect();
        for w in wat_lines.windows(2) {
            if (w[1].starts_with("call_indirect") || w[1].starts_with("return_call_indirect"))
                && let Some(num_str) = w[0].strip_prefix("i32.const ")
                && let Ok(code_u32) = num_str.trim().parse::<u32>()
            {
                assert!(
                    !fused_target_codes.contains(&code_u32),
                    "fused target code_idx={code_u32} must emit direct call/return_call, not indirect table call: {} -> {}",
                    w[0],
                    w[1]
                );
            }
        }

        // 4a. Validate & compile to bare-metal `.cwasm` via `precompile_dynamic_cwasm`!
        #[cfg(feature = "unikernel-vm")]
        {
            let bare_cwasm = crate::unikernel_dynamic::precompile_dynamic_cwasm(
                &super_wasm,
                options,
                2 * 1024 * 1024,
                &crate::unikernel_dynamic::DynamicTelemetry::default(),
            )
            .expect("fused 3-unit Super-Module Wasm must Cranelift-compile to bare-metal .cwasm");
            assert!(!bare_cwasm.is_empty());
        }

        // 4b. Capture exact pre-swap Tier-1 oracle results across normal & adversarial modes.
        let pre_single = run_step(&mut store, 2);
        let pre_reorder = run_step(&mut store, 3);
        let pre_delete = run_step(&mut store, 4);
        let pre_getter = run_step(&mut store, 5);
        let pre_third = run_step(&mut store, 6);
        let pre_arity = run_step(&mut store, 7);
        assert!(pre_single.contains("hello:7") && pre_single.contains("|miss>"));
        assert!(pre_reorder.contains("flip=42") && pre_reorder.contains("R:reo2"));
        assert!(pre_delete.contains("del:5") && pre_delete.contains(":pill:"));
        assert!(pre_getter.contains("dyn-get:9") && pre_getter.ends_with("|hits=1"));
        assert!(pre_third.contains("<section:kalert:alert:warn:false:ssr|miss>ALERT:fire</section>"));
        assert!(
            pre_arity.contains("<i:undefined:plain:-:false:def|miss>short</i>"),
            "unexpected pre_arity={pre_arity}"
        );

        // 4c. Instantiate the fused Super-Module in the live Wasmtime `Store` against `runtime_inst`
        //     + the 3 owner `Instance`s, and swap BOTH `table/fs_scalar_code_table` and `table/fs_wide_code_table`!
        let owner_by_mod_name: HashMap<String, wasmtime::Instance> = [vnode_mod, ssr_mod, app_mod]
            .into_iter()
            .map(|m| (owner_import_module_for(m.unit_uid), m.instance))
            .collect();

        let super_host_mod =
            unsafe { wasmtime::Module::deserialize(&engine, &submitted_batch.bytes) }
                .expect("deserialize precompiled Super-Module on host engine");
        let mut super_imports = Vec::with_capacity(super_host_mod.imports().len());
        for imp in super_host_mod.imports() {
            let provider = if let Some(&owner_inst) = owner_by_mod_name.get(imp.module()) {
                owner_inst
            } else {
                runtime_inst
            };
            let ext = provider.get_export(&mut store, imp.name()).unwrap_or_else(|| {
                panic!(
                    "missing import {}::{} when linking Super-Module",
                    imp.module(),
                    imp.name()
                )
            });
            super_imports.push(ext);
        }
        let super_inst = wasmtime::Instance::new(&mut store, &super_host_mod, &super_imports)
            .expect("instantiate fused 3-unit Super-Module in live Store");

        let scalar_table = runtime_inst
            .get_table(&mut store, "table/fs_scalar_code_table")
            .expect("table/fs_scalar_code_table");
        let wide_table = runtime_inst
            .get_table(&mut store, "table/fs_wide_code_table")
            .expect("table/fs_wide_code_table");

        let mut saved_tier1_slots: Vec<(bool, u32, Option<wasmtime::Func>)> = Vec::new();
        for entry in &submitted_batch.entries {
            let exp_name = code_export_name(entry.code_idx);
            let t2_fn = super_inst
                .get_func(&mut store, &exp_name)
                .unwrap_or_else(|| panic!("Super-Module missing export {exp_name}"));
            let tbl = if entry.is_wide { wide_table } else { scalar_table };
            let prev = match tbl.get(&mut store, u64::from(entry.code_idx)) {
                Some(wasmtime::Ref::Func(f)) => f,
                _ => None,
            };
            tbl.set(
                &mut store,
                u64::from(entry.code_idx),
                wasmtime::Ref::Func(Some(t2_fn)),
            )
            .expect("swap code table slot to Super-Module entry");
            saved_tier1_slots.push((entry.is_wide, entry.code_idx, prev));
        }
        assert!(saved_tier1_slots.len() >= 5);

        // 4d. Execute live Super-Module and verify identical JS outputs before & after swap
        //     AND across all adversarial shape / getter / delete / 3rd-callee / arity-mismatch / epoch deopts!
        assert_eq!(run_step(&mut store, 1), warm_tier1, "warm loop after Super-Module swap");
        assert_eq!(run_step(&mut store, 2), pre_single, "single after Super-Module swap");
        assert_eq!(run_step(&mut store, 3), pre_reorder, "shape reorder deopt on Super-Module");
        assert_eq!(run_step(&mut store, 4), pre_delete, "property delete deopt on Super-Module");
        assert_eq!(run_step(&mut store, 5), pre_getter, "accessor getter deopt on Super-Module");
        assert_eq!(run_step(&mut store, 6), pre_third, "3rd-callee call-IC miss on Super-Module");
        assert_eq!(run_step(&mut store, 7), pre_arity, "wide arity-mismatch call on Super-Module");

        let post_proto = run_step(&mut store, 8);
        assert!(
            post_proto.contains("|hit:proto-hit>"),
            "Super-Module watched NegativeAbsence guard must deopt on Object.prototype.__c: {post_proto}"
        );
        // Restore Tier-1 table slots and verify `proto_epoch` produces the exact same string!
        for (is_wide, code_idx, prev_fn) in saved_tier1_slots {
            let tbl = if is_wide { wide_table } else { scalar_table };
            tbl.set(&mut store, u64::from(code_idx), wasmtime::Ref::Func(prev_fn))
                .expect("restore Tier-1 table slot");
        }
        let tier1_proto = run_step(&mut store, 8);
        assert_eq!(post_proto, tier1_proto, "proto_epoch parity vs Tier-1");
    }
}
