//! Store-owned, non-rooting call feedback. A cell is zero (unseen), a source
//! descriptor address or high-bit-tagged runtime code (monomorphic), or
//! u32::MAX (polymorphic/non-callable).
//! Workers receive only namespace-relative function ids and source offsets.
use std::collections::BTreeMap;

pub(crate) mod script;

// Private native function source encodes -(external-slot + 1) * 8.
// Three low bits are reserved for typed Wasm signature kinds. Ordinary
// native code feedback is tagged near 0x80000000 and never enters this range.
pub(crate) const WASM_SOURCE_MIN: u32 = 0xfff8_0000;
pub(crate) fn native_code(raw: u32) -> Option<i32> {
    (0x8000_0000..WASM_SOURCE_MIN).contains(&raw).then_some((raw & 0x7fff_ffff) as i32)
}

pub(crate) fn wasm_source(raw: u32) -> bool {
    raw >= WASM_SOURCE_MIN && raw != u32::MAX && raw & 7 <= 3
}

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FERROSCRIPT_DIRECT_CALLS").is_none_or(|v| v != "0"))
}

/// Diagnostic reference mode; production records only the last 64 heat ticks.
pub(crate) fn full_recording() -> bool {
    static FULL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FULL.get_or_init(|| std::env::var_os("FERROSCRIPT_DIRECT_CALL_FULL").is_some())
}

/// An infinity-threshold CLI cannot consume feedback. Keep its interpreter
/// dispatch identical to the switched-off runtime, including code layout.
/// Full mode explicitly overrides this for diagnostic reference recordings.
pub(crate) fn collecting() -> bool {
    static COLLECTING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *COLLECTING.get_or_init(|| enabled() && (full_recording() || std::env::var_os("FERROSCRIPT_TIER_THRESHOLD").is_none_or(|v| v != "inf")))
}

pub(crate) fn stats() -> bool {
    static STATS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STATS.get_or_init(|| std::env::var_os("FERROSCRIPT_DIRECT_CALL_STATS").is_some())
}

/// Runtime WAT as well as tier-up code depends on these process settings.
pub(crate) fn cache_tag() -> &'static str {
    if enabled() && !collecting() { return if stats() { "-direct-dormant-stats" } else { "-direct-dormant" }; }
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
    *ENABLED.get_or_init(|| std::env::var_os("FERROSCRIPT_DIRECT_CALL_CONSTRUCT_OUTLINE").is_none_or(|v| v != "0"))
}

pub(crate) fn constructs() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("FERROSCRIPT_DIRECT_CALL_CONSTRUCT").is_none_or(|v| v != "0"))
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
}
pub(crate) type Bodies = BTreeMap<String, BTreeMap<u32, Target>>;

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

pub(crate) fn snapshot(data: &[u8], directory: usize, base: u32, program: &crate::lazy::Program, ids: &[u32]) -> Snapshot {
    snapshot_calls(data, directory, base, program, ids.iter().copied(), false, None)
}

/// The synchronous compiler only consumes native intrinsic hints. The taken
/// scalar call already recorded its code index; no additional sampling sites.
pub(crate) fn native_calls(data: &[u8], directory: usize, base: u32, program: &crate::lazy::Program, ids: impl Iterator<Item=u32>) -> Snapshot {
    snapshot_calls(data, directory, base, program, ids, true, None)
}

pub(crate) fn snapshot_with_script(
    data: &[u8], directory: usize, base: u32, program: &crate::lazy::Program,
    ids: &[u32], observations: &mut script::Capture,
) -> Snapshot {
    snapshot_calls(data, directory, base, program, ids.iter().copied(), false, Some(observations))
}

fn snapshot_calls(data: &[u8], directory: usize, base: u32, program: &crate::lazy::Program, ids: impl Iterator<Item=u32>, native_only: bool, mut observations: Option<&mut script::Capture>) -> Snapshot {
    if !enabled() { return Snapshot::new(); }
    let mut out = Snapshot::new();
    let profile = std::env::var_os("FERROSCRIPT_DIRECT_CALL_PROFILE").is_some();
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
            let raw = word(data, pc + 8).unwrap_or(0);
            if raw == 0 && !profile { continue; }
            let native = native_code(raw).is_some();
            if native_only && !native { continue; }
            let offset = word(data, at + 4).and_then(|offset| anchor.checked_add(offset))
                .and_then(|absolute| absolute.checked_sub(caller.candidate.start));
            let observed = (|| {
                let source = (raw != 0 && raw < 0x8000_0000).then_some(raw as usize)?;
                // An eager descriptor has no lazy-id word. Validate the whole
                // descriptor before interpreting its following data as an id.
                let target = word(data, source + 16)?.checked_sub(base)?;
                let function = program.function(target as usize)?;
                let record = word(data, directory + (base + target) as usize * 4).filter(|p| *p != 0)?;
                let flags = word(data, record as usize + 20)?;
                let script = program.scripts.get(function.candidate.script as usize)?;
                let script_header = word(data, source + 8).and_then(|back| source.checked_sub(back as usize))?;
                if word(data, source) != Some(function.candidate.start_unit)
                    || word(data, script_header) != Some(script.identity.0 as u32)
                    || word(data, script_header + 4) != Some((script.identity.0 >> 32) as u32)
                    || word(data, script_header + 8) != Some(script.identity.1) { return None; }
                let span = (function.candidate.script == 0)
                    .then_some((function.candidate.start, function.candidate.end));
                Some((target, flags, function.candidate.kind.clone(), function.expected_arguments, span))
            })();
            let selected = observed.as_ref().filter(|(_, flags, _, _, _)| flags & 0x300 == 0).filter(|_| offset.is_some());
            let opcode = data.get(pc).copied().map(|op| op.checked_sub(crate::tier0::FEEDBACK_CALL)
                .and_then(|i| crate::tier0::CALL_OPS.get(i as usize).copied()).unwrap_or(op));
            if script_caller && raw != 0
                && matches!(opcode, Some(op) if crate::tier0::ordinary_feedback_call(op))
                && let Some(offset) = offset.filter(|offset| *offset < caller.candidate.end - caller.candidate.start)
            {
                let target = selected.and_then(|(_, _, kind, _, span)| {
                    // An arrow is a target when its body does not read its
                    // receiver, which the compiler checks at each site.
                    use jawsm::lazy::LazyKind::{Arrow, Declaration, Expression, Method};
                    matches!(kind, Arrow | Declaration | Expression | Method).then_some(*span).flatten()
                });
                observations.as_deref_mut().unwrap().observe(
                    (caller.candidate.start, caller.candidate.end, offset), target);
            }
            if profile {
                eprintln!("ferroscript-call-profile: {}", serde_json::json!({"caller": id, "site": offset,
                    "opcode": opcode, "state": if raw == 0 { "unseen" } else if raw == u32::MAX { "poly" } else if raw >= 0x8000_0000 { "native" } else { "mono" },
                    "target": selected.map(|(target, _, _, _, _)| target), "observed_target": observed.as_ref().map(|(target, _, _, _, _)| target),
                    "kind": observed.as_ref().map(|(_, _, kind, _, _)| format!("{kind:?}")),
                    "arity": observed.as_ref().map(|(_, _, _, arity, _)| arity), "suspended": observed.as_ref().is_some_and(|(_, flags, _, _, _)| flags & 0x300 != 0)}));
            }
            if let Some(offset)=offset.filter(|_|wasm_source(raw) || native) {
                if matches!(opcode, Some(op) if !matches!(op, 63 | 89)) {
                    out.entry(id).or_insert_with(Vec::new).push(Site { offset, target: raw, construct: false });
                }
            }
            if let (Some(offset), Some((target, _, _, _, _)), Some(opcode)) = (offset, selected, opcode) {
                out.entry(id).or_insert_with(Vec::new).push(Site { offset, target: *target, construct: matches!(opcode, 63 | 89) });
            }
        }
    }
    out
}

/// One non-rooting code index per distinct external target used by a batch.
/// Link initializers resolve these through the existing typed scalar table.
pub(crate) fn external_entries(module: &mut tarnik_ast::WatModule, feedback: &Bodies) {
    use tarnik_ast::{WatInstruction as W, WasmType as T, Global};
    let ids: std::collections::BTreeSet<u32> = feedback.values().flat_map(|sites| sites.values())
        .filter_map(|name| name.body.strip_prefix("fs_external_body_")?.parse().ok()).collect();
    for id in ids {
        let global = format!("$fs_external_code_{id}");
        module.globals.insert(global.clone().into(), Global { name: global.into(), ty: T::I32, mutable: true, init: vec![W::i32_const(-1)] });
    }
}
