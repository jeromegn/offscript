//! Store-owned, non-rooting call feedback. A cell is zero (unseen), a source
//! descriptor address or high-bit-tagged runtime code (monomorphic), a
//! tagged pair address (bimorphic, ordinary calls only), or u32::MAX
//! (polymorphic/non-callable).
//! Workers receive only namespace-relative function ids and source offsets.
use std::collections::BTreeMap;

pub(crate) mod script;

// Private native function source encodes -(external-slot + 1) * 8.
// Three low bits are reserved for typed Wasm signature kinds. Kinds 4 (i32 to
// i32) and 5 (two f64 to f64) have no shared slot: only direct sites decode them. Ordinary
// native code feedback is tagged near 0x80000000 and never enters this range.
pub(crate) const WASM_SOURCE_MIN: u32 = 0xfff8_0000;
pub(crate) fn native_code(raw: u32) -> Option<i32> {
    (0x8000_0000..PAIR_TAG).contains(&raw).then_some((raw & 0x7fff_ffff) as i32)
}

/// An ordinary call's cell that saw two distinct source-defined targets holds
/// `PAIR_TAG | address >> 3`: an 8-aligned (first, second) pair of source
/// descriptor addresses in a bounded, Store-owned pool (tier0/runtime.rs).
/// Native code indices stay below 2^30, so the tag shares no value with them.
pub(crate) const PAIR_TAG: u32 = 0xc000_0000;
pub(crate) const PAIR_MASK: u32 = 0xe000_0000;
/// 64 KiB pool pages a Store may take for pairs: at most 32,768 bimorphic
/// sites, 8 bytes each, touched only as sites become bimorphic.
pub(crate) const PAIR_PAGES: u32 = 4;
pub(crate) fn pair_address(raw: u32) -> Option<usize> {
    (raw & PAIR_MASK == PAIR_TAG).then_some(raw.wrapping_shl(3) as usize)
}

/// Snapshot and body-table offsets with these bits name a bimorphic site's
/// first and second observed targets. A pair has no entry at its plain offset,
/// so a consumer that knows one target per site sees none there, as for the
/// saturated cell before, and a pair missing either half (one target not
/// compiled yet, say) is not taken for a monomorphic site. Function-relative
/// source offsets stay below both bits; a site at or above them records none.
pub(crate) const FIRST_TARGET: u32 = 0x4000_0000;
pub(crate) const SECOND_TARGET: u32 = 0x8000_0000;
pub(crate) const PAIR_KEYS: u32 = FIRST_TARGET | SECOND_TARGET;

/// Call an observed built-in's scalar body from a promoted site, behind a
/// guard on the live callee (`call_protocol::native_direct_call`), instead of
/// going through the runtime's shared dispatcher. Enabled by default when
/// `adaptive-codegen` is active (`OFFSCRIPT_NATIVE_FEEDBACK=0` disables it).
pub(crate) fn natives() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(feature = "adaptive-codegen") && *ENABLED.get_or_init(||
        std::env::var_os("OFFSCRIPT_NATIVE_FEEDBACK").is_none_or(|v| v != "0"))
}

/// A built-in target's name in `Bodies`: its runtime code index and name.
const NATIVE_BODY: &str = "fs_native_code_";
pub(crate) fn native_body(code: i32, name: &str) -> String { format!("{NATIVE_BODY}{code}_{name}") }
pub(crate) fn native_target(body: &str) -> Option<(i32, &str)> {
    let (code, name) = body.strip_prefix(NATIVE_BODY)?.split_once('_')?;
    Some((code.parse().ok()?, name))
}

/// Cross-module direct call target slot in `Site.target`: `XM_TAG | slot`.
/// Disjoint from local function ids (`< 0x8000_0000`), `native_code`
/// (`0x8000_0000..PAIR_TAG`), `PAIR_TAG` (`0xc000_0000..XM_TAG`), and
/// `WASM_SOURCE_MIN` (`0xfff8_0000..`).
pub(crate) const XM_TAG: u32 = 0xe000_0000;
pub(crate) const XM_END: u32 = 0xf000_0000;
pub(crate) const MAX_XM_TARGETS: usize = 128;
pub(crate) const XM_EXPORT_PREFIX: &str = "offscript.xm.";

pub(crate) fn xm_slot(raw: u32) -> Option<usize> {
    (XM_TAG..XM_END).contains(&raw).then(|| (raw - XM_TAG) as usize)
}

pub(crate) fn xm_tag(slot: usize) -> u32 {
    debug_assert!(slot < MAX_XM_TARGETS);
    XM_TAG | slot as u32
}

const XM_BODY: &str = "fs_external_xm_";
pub(crate) fn xm_body(slot: usize) -> String { format!("{XM_BODY}{slot}") }
pub(crate) fn xm_target(body: &str) -> Option<usize> {
    body.strip_prefix(XM_BODY)?.parse().ok()
}

/// Portable descriptor of a call target in another loaded module namespace.
/// Holds no Store-local `base` or GC reference, keeping compiled units
/// cache-portable across runs and Stores.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct CrossModuleTarget {
    pub script_identity: (u64, u32),
    pub local_id: u32,
    pub expected_arguments: i32,
    pub arrow: bool,
    pub construct: bool,
}

/// Read-only view of a loaded Store namespace, sorted by `base`.
#[derive(Clone, Copy)]
pub(crate) struct LinkedNamespace<'a> {
    pub base: u32,
    pub program: &'a crate::lazy::Program,
}

pub(crate) fn wasm_source(raw: u32) -> bool {
    raw >= WASM_SOURCE_MIN && raw != u32::MAX && raw & 7 <= 5
}

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_DIRECT_CALLS").is_none_or(|v| v != "0"))
}

/// Diagnostic reference mode; production records only the last 64 heat ticks.
pub(crate) fn full_recording() -> bool {
    static FULL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FULL.get_or_init(|| std::env::var_os("OFFSCRIPT_DIRECT_CALL_FULL").is_some())
}

/// An infinity-threshold CLI cannot consume feedback. Keep its interpreter
/// dispatch identical to the switched-off runtime, including code layout.
/// Full mode explicitly overrides this for diagnostic reference recordings.
pub(crate) fn collecting() -> bool {
    static COLLECTING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *COLLECTING.get_or_init(|| enabled() && (full_recording() || std::env::var_os("OFFSCRIPT_TIER_THRESHOLD").is_none_or(|v| v != "inf")))
}

pub(crate) fn stats() -> bool {
    static STATS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STATS.get_or_init(|| std::env::var_os("OFFSCRIPT_DIRECT_CALL_STATS").is_some())
}

/// Runtime WAT as well as tier-up code depends on these process settings.
pub(crate) fn cache_tag() -> &'static str {
    if enabled() && !collecting() { return if stats() { "-direct-dormant-stats" } else { "-direct-dormant" }; }
    if enabled() && !poly() { return if stats() { "-direct-nopoly-stats" } else { "-direct-nopoly" }; }
    match (enabled(), stats(), full_recording()) {
        (false, false, _) => "",
        (true, false, false) => "-direct-window",
        (true, false, true) => "-direct-full",
        (false, true, _) => "-direct-stats",
        (true, true, false) => "-direct-window-stats",
        (true, true, true) => "-direct-full-stats",
    }
}

pub(crate) fn add_count(name: &str, amount: i64) -> Vec<tarnik_ast::WatInstruction> {
    use tarnik_ast::WatInstruction as W;
    let name = format!("$fs_feedback_{name}");
    vec![W::global_get(&name), W::I64Const(amount), W::I64Add, W::global_set(&name)]
}
pub(crate) fn increment(name: &str) -> Vec<tarnik_ast::WatInstruction> { add_count(name, 1) }

pub(crate) fn install(module: &mut tarnik_ast::WatModule) {
    if !stats() { return; }
    for name in ["sites", "hits", "misses", "unavailable_sites", "construct_sites", "construct_hits", "construct_misses", "construct_protocol_sites", "construct_protocol_hits", "construct_protocol_misses"] {
        let name = format!("$fs_feedback_{name}");
        module.globals.insert(name.clone().into(), tarnik_ast::Global {
            name: name.into(), ty: tarnik_ast::WasmType::I64, mutable: true,
            init: vec![tarnik_ast::WatInstruction::I64Const(0)],
        });
    }
}

pub(crate) fn construct_outline() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_DIRECT_CALL_CONSTRUCT_OUTLINE").is_none_or(|v| v != "0"))
}

/// Feedback-driven 2-target dispatch (`OFFSCRIPT_DIRECT_CALL_POLY=0` keeps
/// recording pairs but compiles their sites as polymorphic, for measurement).
pub(crate) fn poly() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_DIRECT_CALL_POLY").is_none_or(|v| v != "0"))
}

pub(crate) fn constructs() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_DIRECT_CALL_CONSTRUCT").is_none_or(|v| v != "0"))
}

/// Function id -> stable source offsets, code ids and constructor-call kinds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site { pub offset: u32, pub target: u32, pub construct: bool }
pub type Snapshot = BTreeMap<u32, Vec<Site>>;
/// The same table after re-lowering, naming this unit's Wasm bodies.
pub(crate) struct Target {
    pub body: String,
    pub construct: bool,
    pub protocol: bool,
    /// The target is an arrow function: every arrow carries its creation
    /// receiver (`bind_this`), so a guard on that bit never passes. It is a
    /// direct target only when its body does not read the receiver.
    pub arrow: bool,
    /// `body` is this unit's private copy of a function of another unit
    /// (`spec_inline::chain`), whose published code index the site must find.
    /// Its namespace id.
    pub clone_of: Option<i32>,
}
pub(crate) type Bodies = BTreeMap<String, BTreeMap<u32, Target>>;

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

pub(crate) fn snapshot(data: &[u8], directory: usize, base: u32, program: &crate::lazy::Program, ids: &[u32]) -> Snapshot {
    snapshot_calls(data, directory, base, program, ids.iter().copied(), false, None, None, &[], false).0
}

/// Snapshot call feedback including direct call targets in other loaded module
/// namespaces (`namespaces`, sorted by `base`). When `include_waiting_xm` is
/// true, targets in other namespaces that are still in Tier 0 are included so
/// late rebinding can bind them when their defining module promotes.
pub(crate) fn snapshot_with_namespaces(
    data: &[u8],
    directory: usize,
    base: u32,
    program: &crate::lazy::Program,
    ids: &[u32],
    namespaces: &[LinkedNamespace<'_>],
    include_waiting_xm: bool,
) -> (Snapshot, Vec<CrossModuleTarget>) {
    snapshot_calls(data, directory, base, program, ids.iter().copied(), false, None, None, namespaces, include_waiting_xm)
}

/// Also lists the executed sites (function, offset) that have no single
/// target or pair, which a `Snapshot` leaves out like those never reached.
pub(crate) fn snapshot_with_saturated(
    data: &[u8], directory: usize, base: u32, program: &crate::lazy::Program, ids: &[u32], saturated: &mut Vec<(u32, u32)>,
) -> Snapshot {
    snapshot_calls(data, directory, base, program, ids.iter().copied(), false, None, Some(saturated), &[], false).0
}

/// The synchronous compiler only consumes native intrinsic hints. The taken
/// scalar call already recorded its code index; no additional sampling sites.
pub(crate) fn native_calls(data: &[u8], directory: usize, base: u32, program: &crate::lazy::Program, ids: impl Iterator<Item=u32>) -> Snapshot {
    snapshot_calls(data, directory, base, program, ids, true, None, None, &[], false).0
}

pub(crate) fn snapshot_with_script(
    data: &[u8], directory: usize, base: u32, program: &crate::lazy::Program,
    ids: &[u32], observations: &mut script::Capture,
) -> Snapshot {
    snapshot_calls(data, directory, base, program, ids.iter().copied(), false, Some(observations), None, &[], false).0
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ObservedTarget {
    Local(u32),
    CrossModule(CrossModuleTarget),
}

fn snapshot_calls(
    data: &[u8],
    directory: usize,
    base: u32,
    program: &crate::lazy::Program,
    ids: impl Iterator<Item=u32>,
    native_only: bool,
    mut observations: Option<&mut script::Capture>,
    mut saturated: Option<&mut Vec<(u32, u32)>>,
    namespaces: &[LinkedNamespace<'_>],
    include_waiting_xm: bool,
) -> (Snapshot, Vec<CrossModuleTarget>) {
    if !enabled() { return (Snapshot::new(), Vec::new()); }
    let mut out = Snapshot::new();
    let mut xm_map: BTreeMap<CrossModuleTarget, usize> = BTreeMap::new();
    let profile = std::env::var_os("OFFSCRIPT_DIRECT_CALL_PROFILE").is_some();
    for id in ids {
        let Some(header) = word(data, directory + (base + id) as usize * 4).filter(|h| *h != 0) else { continue };
        let Some(end) = word(data, header as usize + 24).map(|p| p as usize) else { continue };
        if end < 8 || word(data, end - 4) != Some(crate::tier0::CALL_SITES_MAGIC) { continue; }
        let Some(count) = word(data, end - 8).map(|n| n as usize) else { continue };
        let Some(start) = count.checked_mul(8).and_then(|n| end.checked_sub(n + 8)) else { continue };
        let Some(distance) = start.checked_sub(4).and_then(|at| word(data, at)) else { continue };
        let Some(caller) = program.function(id as usize) else { continue };
        let Some(anchor) = caller.candidate.end.checked_sub(distance & 0x7fff_ffff) else { continue };
        let script_caller = observations.is_some()
            && word(data, header as usize + 20).is_some_and(|flags| flags & crate::tier0::HAS_SCRIPT_CALL_FEEDBACK != 0)
            && caller.candidate.script == 0
            && anchor == caller.candidate.start;
        for at in (start..end - 8).step_by(8) {
            let Some(pc) = word(data, at).map(|pc| header as usize + pc as usize) else { continue };
            let cell = word(data, pc + 8).unwrap_or(0);
            if cell == 0 && !profile { continue; }
            let opcode = data.get(pc).copied().map(|op| op.checked_sub(crate::tier0::FEEDBACK_CALL)
                .and_then(|i| crate::tier0::CALL_OPS.get(i as usize).copied()).unwrap_or(op));
            let ordinary = matches!(opcode, Some(op) if crate::tier0::ordinary_feedback_call(op));
            let is_construct = matches!(opcode, Some(63 | 89));
            // Only an ordinary call's cell names a pair: two distinct source
            // descriptors. Both halves are validated as a monomorphic target
            // is, and recorded under the pair keys, or the site under none.
            let pair = pair_address(cell).filter(|_| ordinary)
                .map(|pair| (word(data, pair).unwrap_or(0), word(data, pair + 4).unwrap_or(0)));
            let raw = match pair {
                Some((first, second)) if first != second && first != 0 && second != 0
                    && (first | second) < 0x8000_0000 => first,
                Some(_) => u32::MAX,
                None => cell,
            };
            let native = native_code(raw).is_some();
            if native_only && !native { continue; }
            let offset = word(data, at + 4).and_then(|offset| anchor.checked_add(offset))
                .and_then(|absolute| absolute.checked_sub(caller.candidate.start));
            let observe = |raw: u32, construct_call: bool| {
                let source = (raw != 0 && raw < 0x8000_0000).then_some(raw as usize)?;
                // An eager descriptor has no lazy-id word. Validate the whole
                // descriptor before interpreting its following data as an id.
                let global_id = word(data, source + 16)?;
                if let Some(target) = global_id.checked_sub(base)
                    && let Some(function) = program.function(target as usize)
                {
                    let record = word(data, directory + global_id as usize * 4).filter(|p| *p != 0)?;
                    let flags = word(data, record as usize + 20)?;
                    let script = program.scripts.get(function.candidate.script as usize)?;
                    let script_header = word(data, source + 8).and_then(|back| source.checked_sub(back as usize))?;
                    if word(data, source) != Some(function.candidate.start_unit)
                        || word(data, script_header) != Some(script.identity.0 as u32)
                        || word(data, script_header + 4) != Some((script.identity.0 >> 32) as u32)
                        || word(data, script_header + 8) != Some(script.identity.1) { return None; }
                    let span = (function.candidate.script == 0)
                        .then_some((function.candidate.start, function.candidate.end));
                    return Some((ObservedTarget::Local(target), flags, function.candidate.kind.clone(), function.expected_arguments, span));
                }
                if namespaces.is_empty() { return None; }
                let ns_at = namespaces.partition_point(|ns| ns.base <= global_id);
                let ns = ns_at.checked_sub(1).and_then(|i| namespaces.get(i))?;
                if ns.base == base { return None; }
                let local_id = global_id - ns.base;
                if local_id >= (1 << 30) { return None; }
                let function = ns.program.function(local_id as usize)?;
                let record = word(data, directory + global_id as usize * 4).filter(|p| *p != 0)?;
                let threshold = word(data, record as usize + 12)?;
                if threshold == u32::MAX || (threshold != 0 && !include_waiting_xm) { return None; }
                let flags = word(data, record as usize + 20)?;
                if flags & 0x300 != 0 { return None; }
                let script = ns.program.scripts.get(function.candidate.script as usize)?;
                let script_header = word(data, source + 8).and_then(|back| source.checked_sub(back as usize))?;
                if word(data, source) != Some(function.candidate.start_unit)
                    || word(data, script_header) != Some(script.identity.0 as u32)
                    || word(data, script_header + 4) != Some((script.identity.0 >> 32) as u32)
                    || word(data, script_header + 8) != Some(script.identity.1) { return None; }
                use jawsm::lazy::LazyKind::{Arrow, BaseConstructor, Declaration, DerivedConstructor, Expression, Method};
                let eligible = if construct_call {
                    constructs() && matches!(function.candidate.kind, Declaration | Expression | BaseConstructor | DerivedConstructor)
                } else {
                    matches!(function.candidate.kind, Arrow | Declaration | Expression | Method)
                };
                if !eligible { return None; }
                let xm = CrossModuleTarget {
                    script_identity: script.identity,
                    local_id,
                    expected_arguments: function.expected_arguments,
                    arrow: function.candidate.kind == Arrow,
                    construct: construct_call,
                };
                Some((ObservedTarget::CrossModule(xm), flags, function.candidate.kind.clone(), function.expected_arguments, None))
            };
            let observed = observe(raw, is_construct && pair.is_none());
            let selected = observed.as_ref().filter(|(_, flags, _, _, _)| flags & 0x300 == 0).filter(|_| offset.is_some());
            let second = pair.filter(|_| raw != u32::MAX && selected.is_some())
                .and_then(|(_, second)| observe(second, false))
                .filter(|(target, flags, _, _, _)| flags & 0x300 == 0 && selected.is_some_and(|first| first.0 != *target));
            if script_caller && raw != 0
                && ordinary
                && let Some(offset) = offset.filter(|offset| *offset < caller.candidate.end - caller.candidate.start)
            {
                // A whole-script table keeps one target per site: a pair is
                // polymorphic there, as its saturated cell was before.
                let target = selected.filter(|_| pair.is_none()).and_then(|(_, _, kind, _, span)| {
                    // An arrow is a target when its body does not read its
                    // receiver, which the compiler checks at each site.
                    use jawsm::lazy::LazyKind::{Arrow, Declaration, Expression, Method};
                    matches!(kind, Arrow | Declaration | Expression | Method).then_some(*span).flatten()
                });
                observations.as_deref_mut().unwrap().observe(
                    (caller.candidate.start, caller.candidate.end, offset), target);
            }
            if profile {
                let profile_id = |t: &ObservedTarget| match t {
                    ObservedTarget::Local(id) => Some(*id),
                    ObservedTarget::CrossModule(xm) => Some(xm.local_id),
                };
                eprintln!("offscript-call-profile: {}", serde_json::json!({"caller": id, "site": offset,
                    "opcode": opcode, "state": if raw == 0 { "unseen" } else if raw == u32::MAX { "poly" } else if pair.is_some() { "bimorphic" } else if raw >= 0x8000_0000 { "native" } else { "mono" },
                    "target": selected.and_then(|(target, _, _, _, _)| profile_id(target)), "observed_target": observed.as_ref().and_then(|(target, _, _, _, _)| profile_id(target)),
                    "second_target": second.as_ref().and_then(|(target, _, _, _, _)| profile_id(target)),
                    "cross_module": selected.is_some_and(|(target, _, _, _, _)| matches!(target, ObservedTarget::CrossModule(_))),
                    "kind": observed.as_ref().map(|(_, _, kind, _, _)| format!("{kind:?}")),
                    "arity": observed.as_ref().map(|(_, _, _, arity, _)| arity), "suspended": observed.as_ref().is_some_and(|(_, flags, _, _, _)| flags & 0x300 != 0)}));
            }
            // A nonzero cell with no usable target is evidence against
            // installing a direct call, even if only one callee ran.
            let mut named = false;
            if let Some(offset)=offset.filter(|_|wasm_source(raw) || native) {
                if matches!(opcode, Some(op) if !matches!(op, 63 | 89)) {
                    out.entry(id).or_insert_with(Vec::new).push(Site { offset, target: raw, construct: false });
                    named = true;
                }
            }
            let assign = |xm_map: &mut BTreeMap<CrossModuleTarget, usize>, target: ObservedTarget| -> u32 {
                match target {
                    ObservedTarget::Local(id) => id,
                    ObservedTarget::CrossModule(xm) => {
                        let next = xm_map.len();
                        let slot = *xm_map.entry(xm).or_insert(next);
                        xm_tag(slot)
                    }
                }
            };
            if let (Some(offset), Some((target, _, _, _, _)), Some(opcode)) = (offset, selected, opcode) {
                let sites = out.entry(id).or_insert_with(Vec::new);
                let before = sites.len();
                match second {
                    Some((second, _, _, _, _)) if offset & PAIR_KEYS == 0 => {
                        let need = usize::from(matches!(target, ObservedTarget::CrossModule(xm) if !xm_map.contains_key(xm)))
                            + usize::from(matches!(second, ObservedTarget::CrossModule(ref xm) if !xm_map.contains_key(xm)));
                        if xm_map.len() + need <= MAX_XM_TARGETS {
                            let first_id = assign(&mut xm_map, *target);
                            let second_id = assign(&mut xm_map, second);
                            sites.extend([
                                Site { offset: offset | FIRST_TARGET, target: first_id, construct: false },
                                Site { offset: offset | SECOND_TARGET, target: second_id, construct: false },
                            ]);
                        }
                    }
                    // An unusable second target leaves the site polymorphic.
                    _ if pair.is_some() => {}
                    _ => {
                        let fits = match target {
                            ObservedTarget::Local(_) => true,
                            ObservedTarget::CrossModule(xm) => xm_map.contains_key(xm) || xm_map.len() < MAX_XM_TARGETS,
                        };
                        if fits {
                            let target_id = assign(&mut xm_map, *target);
                            sites.push(Site { offset, target: target_id, construct: matches!(opcode, 63 | 89) });
                        }
                    }
                }
                named |= sites.len() != before;
            }
            if !named && raw != 0 && let (Some(sites), Some(offset)) = (saturated.as_deref_mut(), offset) {
                sites.push((id, offset));
            }
        }
    }
    if xm_map.is_empty() {
        return (out, Vec::new());
    }
    // Canonicalize cross-module slots in deterministic sorted order so cache
    // digests do not depend on traversal order.
    let mut xm_targets = Vec::with_capacity(xm_map.len());
    let mut remap = vec![0usize; xm_map.len()];
    for (sorted_slot, (xm, tmp_slot)) in xm_map.into_iter().enumerate() {
        xm_targets.push(xm);
        remap[tmp_slot] = sorted_slot;
    }
    for sites in out.values_mut() {
        for site in sites {
            if let Some(tmp_slot) = xm_slot(site.target) {
                site.target = xm_tag(remap[tmp_slot]);
            }
        }
    }
    (out, xm_targets)
}

/// One non-rooting code index per distinct external target used by a batch.
/// Link initializers resolve these through the existing typed scalar table.
pub(crate) fn external_entries(module: &mut tarnik_ast::WatModule, feedback: &Bodies) {
    use tarnik_ast::{WatInstruction as W, WasmType as T, Global};
    let ids: std::collections::BTreeSet<u32> = feedback.values().flat_map(|sites| sites.values())
        .filter_map(|name| match name.clone_of {
            Some(id) => u32::try_from(id).ok(),
            None => name.body.strip_prefix("fs_external_body_")?.parse().ok(),
        }).collect();
    for id in ids {
        let global = format!("$fs_external_code_{id}");
        module.globals.insert(global.clone().into(), Global { name: global.into(), ty: T::I32, mutable: true, init: vec![W::i32_const(-1)] });
    }
    let xm_slots: std::collections::BTreeSet<usize> = feedback.values().flat_map(|sites| sites.values())
        .filter_map(|name| xm_target(&name.body))
        .collect();
    for slot in xm_slots {
        let global = format!("$fs_external_code_xm_{slot}");
        module.globals.insert(global.clone().into(), Global { name: global.into(), ty: T::I32, mutable: true, init: vec![W::i32_const(-1)] });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::testing;

    #[test]
    fn pair_cells_are_disjoint_from_every_other_cell_state() {
        for address in [0usize, 8, 0x1_0000, 0x7fff_fff8, 0xffff_fff8] {
            let cell = PAIR_TAG | (address >> 3) as u32;
            assert_eq!(pair_address(cell), Some(address));
            assert!(native_code(cell).is_none() && !wasm_source(cell) && cell != u32::MAX);
            assert!(cell >= 0x8000_0000, "never a source descriptor address");
        }
        for raw in [0, 1, 0x7fff_ffff, 0x8000_0000, 0x8000_1234, PAIR_TAG - 1, WASM_SOURCE_MIN, u32::MAX] {
            assert!(pair_address(raw).is_none(), "{raw:#x}");
        }
        assert_eq!(native_code(0x8000_1234), Some(0x1234));
        assert_eq!(native_target(&native_body(0x1234, "Array_find")), Some((0x1234, "Array_find")));
        assert_eq!(native_target("fs_external_body_12"), None);
        assert_eq!(PAIR_KEYS, 0xc000_0000, "two key bits above every real offset");
        for slot in [0usize, 1, MAX_XM_TARGETS - 1] {
            let tagged = xm_tag(slot);
            assert_eq!(xm_slot(tagged), Some(slot));
            assert!(native_code(tagged).is_none() && pair_address(tagged).is_none() && !wasm_source(tagged) && tagged != u32::MAX);
            assert!(tagged >= 0x8000_0000, "never a local function id");
            assert_eq!(xm_target(&xm_body(slot)), Some(slot));
        }
        for raw in [0, 1, 0x7fff_ffff, 0x8000_0000, PAIR_TAG, XM_END, WASM_SOURCE_MIN, u32::MAX] {
            assert!(xm_slot(raw).is_none(), "{raw:#x}");
        }
    }

    /// A site that sees two targets before tier-up snapshots both, the
    /// compiler calls both directly, and a third target, another closure or
    /// a non-callable value afterwards takes the ordinary call. Mirrors
    /// dynamic::background's monomorphic test.
    #[test]
    fn unnamed_call_targets_are_distinct_from_unseen_sites() {
        if !enabled() { return; }
        let snapshot = crate::dynamic::LazyScriptSnapshot::independent(
            crate::units::Variant::Script, Default::default(), "function invoke(f) { return f(); }".to_owned(), 0,
            crate::lazy::LazyOptions { tier_threshold: Some(4), ..Default::default() },
        );
        let program = crate::dynamic::compile_lazy_script_snapshot(&snapshot).unwrap().program.clone();
        let (start, end) = program.function_span(0).unwrap();
        // One call with source offset 4, PC at header + 32, and an unknown
        // source descriptor. No target can be published for that cell.
        let mut data = [0u8; 128];
        for (at, value) in [(4, 16), (16 + 24, 112), (92, end - start),
            (96, 32), (100, 4), (104, 1), (108, crate::tier0::CALL_SITES_MAGIC)] {
            data[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        for raw in [0u32, 512, u32::MAX] {
            data[56..60].copy_from_slice(&raw.to_le_bytes());
            let mut unknown = Vec::new();
            let calls = snapshot_with_saturated(&data, 4, 0, &program, &[0], &mut unknown);
            assert!(calls.is_empty());
            if raw == 0 { assert!(unknown.is_empty()); } else { assert_eq!(unknown, [(0, 4)]); }
        }
    }

    #[test]
    fn bimorphic_sites_snapshot_both_targets_and_get_a_two_target_dispatch() {
        let options = crate::JavascriptOptions::default();
        let source = concat!("var __bgHarness = true;\n", include_str!("../tests/js/tier0-background.js"));
        let artifact = crate::units::on_compiler_thread(|| {
            crate::units::runtime(crate::units::Variant::Script, options)?.compile_lazy_program(
                &[source, "__fsDrain();"],
                &crate::lazy::LazyOptions { tier_threshold: Some(2), batch_bytes: 1, ..Default::default() },
            )
        }).unwrap();
        let (mut store, _, result) = testing::start(options, &artifact.wasm, true);
        assert_eq!(result.unwrap(), 0);
        crate::dynamic::enable_background_tier_up(&mut store, 64).unwrap();
        let source = "function pairInc(x) { return x + 1; }
function pairDbl(x) { return x * 2; }
function pairNeg(x) { return -x; }
function pairCaller(f, x) { return f(x); }
var pairTotal = 0;
for (var i = 0; i < 30; i++) pairTotal += pairCaller(i & 1 ? pairInc : pairDbl, i);";
        // A threshold of at most 64 records from the first call until the
        // threshold's entry: i = 0 (pairDbl), 1 (pairInc) and 2.
        let policy = crate::lazy::LazyOptions { tier_threshold: Some(4), batch_bytes: 4096, ..Default::default() };
        let unit = crate::embedding::compile_lazy_script_unit(&mut store, source, 1, &policy).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.unit.wasm).unwrap();
        let entry = crate::embedding::link_lazy_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        let requests = crate::dynamic::take_tier_up_requests(&mut store).unwrap();
        assert!(!requests.is_empty());
        let mut saw_pair = false;
        for request in requests {
            let compiled = request.compile(testing::engine(), |engine, wasm, full| {
                let wat = wasmprinter::print_bytes(wasm)?;
                saw_pair |= wat.split("\n  (func ").any(|body|
                    body.lines().next().is_some_and(|name| name.contains("pairCaller"))
                        && body.matches("call $fs_scalar_body_").count() >= 2);
                crate::units::script_module(engine, wasm, full)
            }).unwrap();
            assert!(crate::dynamic::install_tier_up(&mut store, compiled).unwrap());
        }
        assert!(saw_pair, "a bimorphic site calls both of its targets directly");
        let unit = crate::dynamic::compile_script_unit(&mut store,
            "var checks = [pairCaller(pairInc, 4), pairCaller(pairDbl, 4), pairCaller(pairNeg, 4), pairCaller(function (x) { return x + 'z'; }, 4)];
             var thrown = ''; try { pairCaller(7, 1); } catch (e) { thrown = e.constructor.name; }
             print(checks.join() + ' ' + thrown + ' ' + pairTotal);").unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.wasm).unwrap();
        let entry = crate::dynamic::link_script_unit(&mut store, &unit, &module).unwrap();
        entry.call(&mut store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
        assert_eq!(String::from_utf8_lossy(&store.data().stdout), "5,8,-4,4z TypeError 660\n");
    }
}
