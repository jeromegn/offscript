//! Guarded small-leaf inlining at direct call sites.
//!
//! When a direct call site targets a small, same-module, plain leaf scalar body
//! (`call_protocol::PLAIN | call_protocol::LEAF`), inline its fast path under
//! the existing code-identity / realm / strictness guard (`inline_target`).
//!
//! ## Evaluator Soundness Invariant
//!
//! The symbolic evaluator holds deferred state on `stack: Vec<SVal>` (each value
//! may carry unevaluated Wasm instructions `ops` containing runtime bail-out
//! branches `br $fs_inl_bail`, property-cache checks, or pure helper calls) and
//! aliases in `vars`. Every arm of `Lowerer` upholds five rules:
//!
//! 1. **No deferred state is ever dropped:** Every popped `SVal` that carries
//!    `ops` MUST have its `ops` emitted into the resulting expression or `out`
//!    in exact source order. In particular, constant-folding a type test
//!    (`W::RefTest` on `SVal::Num` / `SVal::Bool`) emits `[ops..., Drop, I32Const]`,
//!    never discards `ops`; property-read calls require the property-name operand
//!    to be a pure `SVal::SiteOp`, never silently dropping an arbitrary expression.
//! 2. **No reordering across deferred operands:** Any arm that emits directly
//!    into `out` (`W::LocalSet`, `W::Drop` of a non-pure value, `W::Return`,
//!    `W::If`, `W::Block`, `W::Br`, `W::BrIf`) requires `stack.is_empty()` after
//!    popping its own operands (rejecting with `None` otherwise). With
//!    `OFFSCRIPT_CHAIN_OPT`, `settle` first evaluates what remains into scratch
//!    slots, in order; `W::Return` and `W::Br` still reject.
//! 3. **No aliasing to mutable storage or guarded expressions:** Single-write
//!    local aliasing in `W::LocalSet` is permitted ONLY for a pure, unguarded
//!    read of an immutable caller local (`is_immutable_caller_local`), an
//!    immutable constant global, `F64Const`, `RefNull(Anyref)`, or a caller
//!    `$fs_pair_local_box` of immutable caller locals. Reads of callee scratch
//!    locals (`$fs_inl_*`) and any expression with computation or bail-out checks
//!    MUST be materialized into a fresh scratch slot immediately.
//! 4. **Portable parity & strict typing:** `data_identity()` (`I32Const` and
//!    portable `GlobalGet("$fs_unit_data_*" | "$fs_unit_source_*")`) is matched
//!    before `W::GlobalGet` so fixed-address and position-independent portable
//!    compilations inline identically. `W::I31GetU`/`I31GetS` accept only
//!    `SVal::I31`/`SVal::Bool` (never `SVal::Any`), `W::Br`/`BrIf` target only
//!    labels declared by an enclosing lowered `W::Block`, and any unrecognized
//!    instruction, call, type, or operand shape rejects inlining (`None`).
//! 5. **Exact `Error.stack` & Wasmtime budget:** Body bail-outs branch to
//!    `BAIL_LABEL` (`$fs_inl_bail`) inside `inline_target` and call the proven
//!    `$scalar` body directly (keeping the direct call before the call-site
//!    marker so `Error.stack` retains the caller's line:column under `--link whole`).
//!    Caller size stays strictly below `MAX_CALLER_INSNS = 450` (including the
//!    fallback call) so callers retain headroom under Wasmtime's 2,000-value
//!    helper-inlining sum threshold. A caller already far past it
//!    (`large_caller`) takes only tiny leaves, with bounded total growth.
use std::collections::{BTreeSet, HashMap};
use tarnik_ast::{Name, Nullable, Signature, WasmType as T, WatFunction, WatInstruction as W, WatModule};

use crate::call_protocol::{DIRECT_CALLEE, DIRECT_NUMBER, DIRECT_RESULT};

pub(crate) mod chain;
mod primitive_exits;

/// Maximum Wasm AST instructions in a callee scalar body (after prologue stripping)
/// eligible for inlining.
pub(crate) const MAX_CALLEE_INSNS: usize = 128;
/// Maximum Wasm AST instructions in a caller for non-loop call sites.
pub(crate) const NON_LOOP_CALLER_INSNS: usize = 360;
/// Maximum Wasm AST instructions in a caller after inlining a leaf site.
/// Kept well below `global_records::INLINE_CALLER_SIZE` (700) so callers retain
/// headroom under Wasmtime's 2,000-value inlining sum threshold.
pub(crate) const MAX_CALLER_INSNS: usize = 560;
/// Accounting allowance for the cold direct fallback call emitted after `$fs_inl_bail`.
pub(crate) const FALLBACK_INSNS: usize = 12;
/// A caller this large is already far past Wasmtime's inlining sum threshold,
/// so growing it cannot cost it a runtime helper's inlining: it may still
/// take tiny leaves (`TINY_CALLEE_INSNS`, such as a predicate
/// `null != x && x.k === void 0`), up to `LARGE_CALLER_GROWTH` instructions
/// in all, while it stays below `LARGE_CALLER_MAX_INSNS`.
pub(crate) const LARGE_CALLER_MIN_INSNS: usize = 1200;
pub(crate) const LARGE_CALLER_MAX_INSNS: usize = 16000;
pub(crate) const LARGE_CALLER_GROWTH: usize = 320;
pub(crate) const TINY_CALLEE_INSNS: usize = 48;

/// Whether a caller of `caller_insns` may take tiny leaves (call sites
/// outside loops included).
pub(crate) fn large_caller(caller_insns: usize) -> bool {
    (LARGE_CALLER_MIN_INSNS..LARGE_CALLER_MAX_INSNS).contains(&caller_insns)
}

/// Whether a caller now of `caller_insns`, `grown` of them already added by
/// inlining, admits a callee of `callee_insns` (before or after lowering).
fn admits(caller_insns: usize, grown: usize, callee_insns: usize, tiny_limit: usize) -> bool {
    caller_insns + callee_insns + FALLBACK_INSNS <= MAX_CALLER_INSNS
        || (large_caller(caller_insns) && callee_insns <= tiny_limit
            && grown + callee_insns + FALLBACK_INSNS <= LARGE_CALLER_GROWTH)
}

pub(crate) const BAIL_LABEL: &str = "$fs_inl_bail";
pub(crate) const DONE_LABEL: &str = "$fs_target_checked";

const INL_THIS: &str = "$fs_inl_this";
const INL_VAL: &str = "$fs_inl_val";
const INL_OBJ: &str = "$fs_inl_obj";
const INL_ARRAY: &str = "$fs_inl_array";
const INL_SITE: &str = "$fs_inl_site";
const INL_F: [&str; 6] = ["$fs_inl_f0", "$fs_inl_f1", "$fs_inl_f2", "$fs_inl_f3", "$fs_inl_f4", "$fs_inl_f5"];
const INL_R: [&str; 12] = [
    "$fs_inl_r0", "$fs_inl_r1", "$fs_inl_r2", "$fs_inl_r3", "$fs_inl_r4", "$fs_inl_r5",
    "$fs_inl_r6", "$fs_inl_r7", "$fs_inl_r8", "$fs_inl_r9", "$fs_inl_r10", "$fs_inl_r11",
];
const INL_I: [&str; 6] = ["$fs_inl_i0", "$fs_inl_i1", "$fs_inl_i2", "$fs_inl_i3", "$fs_inl_i4", "$fs_inl_i5"];

pub(crate) fn enabled() -> bool {
    std::env::var_os("OFFSCRIPT_SPEC_INLINE").as_deref() != Some(std::ffi::OsStr::new("0"))
}

pub(crate) fn xm_inline_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        enabled()
            && std::env::var_os("OFFSCRIPT_XM_INLINE").as_deref()
                != Some(std::ffi::OsStr::new("0"))
    })
}

pub(crate) const MAX_XM_INLINE_CANDIDATES: usize = 24;
pub(crate) const MAX_XM_INLINE_SOURCE_BYTES: usize = 600;
pub(crate) const MAX_XM_INLINE_TOTAL_BYTES: usize = 8192;

const XM_READ_MISS: &str = "$fs_unit_xm_read_miss";
const XM_READ_OK: &str = "$fs_xm_read_ok";

/// Self-contained source descriptor for a small, capture-free function in
/// another linked ES module namespace, attached to `TierUpRequest` so the
/// caller unit can speculatively inline its body inside `$fs_external_code_xm_*`
/// guarded direct-call sites without holding any Store-local `base` or GC root.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct CrossModuleInlineSource {
    pub slot: usize,
    pub script_identity: (u64, u32),
    pub local_id: u32,
    pub source: String,
    pub kind: jawsm::lazy::LazyKind,
    pub strict: bool,
    pub expected_arguments: i32,
    pub undefined_constant: bool,
    pub module: bool,
    pub function: crate::lazy::Function,
}

/// Inspect a cross-module target against its foreign `lazy::Program` on the
/// Store thread and extract a self-contained `CrossModuleInlineSource` when it
/// is a small (`<= 600` B), non-construct, non-generator/async, capture-free
/// candidate (`script.nested && program.free(local_id).is_empty()`).
pub(crate) fn select_xm_inline_candidate(
    slot: usize,
    xm: &crate::call_feedback::CrossModuleTarget,
    program: &crate::lazy::Program,
) -> Option<CrossModuleInlineSource> {
    use jawsm::lazy::LazyKind::{Arrow, Declaration, Expression, Method};
    if !xm_inline_enabled() || xm.construct || !(0..=4).contains(&xm.expected_arguments) {
        return None;
    }
    let function = program.function(xm.local_id as usize)?;
    if function.dynamic_scope
        || !matches!(function.candidate.kind, Arrow | Declaration | Expression | Method)
        || program.contexts.get(&xm.local_id).is_some_and(|c| c.lexical_context() || c.preparation.is_some())
    {
        return None;
    }
    let script = program.scripts.get(function.candidate.script as usize)?;
    if script.identity != xm.script_identity
        || !script.nested
        || program.free(xm.local_id).iter().next().is_some()
    {
        return None;
    }
    let (start, end) = (function.candidate.start, function.candidate.end);
    let size = end.checked_sub(start)? as usize;
    if size == 0 || size > MAX_XM_INLINE_SOURCE_BYTES {
        return None;
    }
    let text = script.text.get(start as usize..end as usize)?;
    const REJECTED: [&str; 14] = [
        "for(", "for (", "while(", "while (", "do{", "do {", "try{", "try {",
        "arguments", "eval", "yield", "await", "super", "import",
    ];
    if REJECTED.iter().any(|word| text.contains(word))
        || (function.candidate.kind == Arrow && text.contains("this"))
    {
        return None;
    }
    if function.candidate.kind == Method {
        let paren = text.find('(')?;
        if text[..paren].contains('[') || text[..paren].contains('#') {
            return None;
        }
    }
    let (arrows, functions) = (text.matches("=>").count(), text.matches("function").count());
    let own = match function.candidate.kind {
        Arrow => (1, 0),
        Method => (0, 0),
        _ => (0, 1),
    };
    if arrows > own.0 || functions > own.1 {
        return None;
    }
    Some(CrossModuleInlineSource {
        slot,
        script_identity: xm.script_identity,
        local_id: xm.local_id,
        source: text.to_owned(),
        kind: function.candidate.kind,
        strict: function.strict,
        expected_arguments: function.expected_arguments,
        undefined_constant: script.undefined_constant,
        module: script.module,
        function: function.into_owned(),
    })
}

pub(crate) fn cache_tag() -> &'static str {
    if enabled() { "" } else { "-no-spec-inline" }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct ScratchLocals {
    pub this: bool,
    pub val: bool,
    pub obj: bool,
    pub array: bool,
    pub site: bool,
    pub f_count: u8,
    pub r_count: u8,
    pub i_count: u8,
}

impl ScratchLocals {
    pub(crate) fn merge(&mut self, other: Self) {
        self.this |= other.this;
        self.val |= other.val;
        self.obj |= other.obj;
        self.array |= other.array;
        self.site |= other.site;
        self.f_count = self.f_count.max(other.f_count);
        self.r_count = self.r_count.max(other.r_count);
        self.i_count = self.i_count.max(other.i_count);
    }

    pub(crate) fn install(self, function: &mut WatFunction) {
        if self.this { function.add_local_exact(INL_THIS, T::Anyref); }
        if self.val { function.add_local_exact(INL_VAL, T::Anyref); }
        if self.obj { function.add_local_exact(INL_OBJ, T::ref_null("$Object")); }
        if self.array { function.add_local_exact(INL_ARRAY, T::ref_null("$Array")); }
        if self.site { function.add_local_exact(INL_SITE, T::I32); }
        for i in 0..usize::from(self.f_count) {
            function.add_local_exact(INL_F[i], T::F64);
        }
        for i in 0..usize::from(self.r_count) {
            function.add_local_exact(INL_R[i], T::Anyref);
        }
        for i in 0..usize::from(self.i_count) {
            function.add_local_exact(INL_I[i], T::I32);
        }
    }
}

pub(crate) struct Inlined {
    pub body: Vec<W>,
    pub added_insns: usize,
    pub locals: ScratchLocals,
    pub check_budget: bool,
}

#[derive(Clone)]
enum Arg {
    NumLocal(Name),
    NumConst(f64),
    BoolConst(bool),
    I31Const(i32),
    PairLocal(Name, Name),
    Any(Vec<W>),
}

#[derive(Clone)]
enum Var {
    Arg(Arg),
    LocalF64(Name),
    LocalAny(Name),
    LocalRef(Name, Name),
    LocalI32(Name),
    ConstNull,
    GlobalThis,
    Scope,
    Count(i32),
}

#[derive(Clone)]
enum SVal {
    Num(Vec<W>),
    Bool(Vec<W>),
    I32(Vec<W>),
    /// Typed `i31ref` (subtype of `anyref`), produced only by `W::RefI31` or
    /// `$strict_equal`/`$strict_not_equal`.
    I31(Vec<W>),
    Any(Vec<W>),
    /// Typed GC ref (`$Scope`, `$EntriesArray`, `$Cell`) preserving exact Wasm type.
    Ref(Name, Vec<W>),
    /// Pure constant / data-relocation `i32` operand preserved verbatim so unit relocations see it.
    SiteOp(W),
    /// Virtual null companion of a guaranteed-Number split pair.
    PairNull,
}

/// Unit-local predicates keep the entire runtime helper name after the
/// local prefix. Normalize only helpers with equivalent value semantics.
/// Direct fallback calls continue to target the actual unit entry.
pub(crate) fn predicate_name(name: &str) -> &str {
    match name {
        "$fs_local_fs_typeof_is" => "$fs_typeof_is",
        "$fs_local_fs_typeof_is_object" => "$fs_typeof_is_object",
        "$fs_local_fs_typeof_is_function" => "$fs_typeof_is_function",
        "$fs_local_fs_typeof_is_undefined" => "$fs_typeof_is_undefined",
        "$fs_local_fs_loose_nullish" => "$fs_loose_nullish",
        "$fs_local_fs_is_immediate" => "$fs_is_immediate",
        "$fs_local_fs_equal_literal" => "$fs_equal_literal",
        _ => name,
    }
}

/// Use the caller's argument representation inside a guarded leaf. Preserve
/// evaluation of the underlying expression, including every bail-out check.
/// In particular, testing a Number need not allocate a Number box first.
fn primitive_test(value: SVal, predicate: &str, expected: Option<i32>) -> Result<Vec<W>, SVal> {
    // The three non-null primitive tags from fs_typeof_kind.
    let kind = match &value {
        SVal::Bool(_) => 2,
        SVal::Num(_) => 3,
        SVal::Any(code) if matches!(code.as_slice(), [W::GlobalGet(g)] if g.starts_with("$fs_constant_string_")) => 4,
        _ => return Err(value),
    };
    let answer = match predicate_name(predicate) {
        "$fs_typeof_is" | "$fs_local_typeof_is" => expected == Some(kind),
        "$is_boolean" => kind == 2,
        "$is_string" | "$fs_local_is_string" => kind == 4,
        "$fs_loose_nullish" | "$fs_local_loose_nullish" | "$is_null" | "$is_null_or_undefined"
        | "$fs_typeof_is_function" | "$fs_local_typeof_is_function"
        | "$fs_typeof_is_object" | "$fs_local_typeof_is_object"
        | "$fs_typeof_is_undefined" | "$fs_local_typeof_is_undefined" => false,
        _ => return Err(value),
    };
    let (SVal::Num(mut ops) | SVal::Bool(mut ops) | SVal::Any(mut ops)) = value else { unreachable!() };
    ops.extend([W::Drop, W::I32Const(i32::from(answer))]);
    Ok(ops)
}

fn is_immutable_caller_local(name: &str) -> bool {
    !name.starts_with("$fs_inl_")
        && name != DIRECT_CALLEE
        && name != DIRECT_RESULT
        && name != DIRECT_NUMBER
}

fn classify_arg(operand: &[W]) -> Option<Arg> {
    match operand {
        [W::LocalGet(n), W::Call(f)]
            if (f == "$fs_box_number" || f == "$new_number") && is_immutable_caller_local(n) =>
        {
            Some(Arg::NumLocal(n.clone()))
        }
        [W::LocalGet(n), W::StructNew(ty)] if ty == "$Number" && is_immutable_caller_local(n) => {
            Some(Arg::NumLocal(n.clone()))
        }
        [W::F64Const(v), W::Call(f)] if (f == "$fs_box_number" || f == "$new_number") && v.is_finite() => {
            Some(Arg::NumConst(*v))
        }
        [W::F64Const(v), W::StructNew(ty)] if ty == "$Number" && v.is_finite() => Some(Arg::NumConst(*v)),
        [W::I32Const(v), W::RefI31] => {
            if *v == 0 || *v == 1 {
                Some(Arg::BoolConst(*v != 0))
            } else {
                Some(Arg::I31Const(*v))
            }
        }
        [W::GlobalGet(name)] => {
            if let Some(hex) = name.strip_prefix("$fs_constant_number_")
                && let Ok(bits) = u64::from_str_radix(hex, 16)
            {
                let v = f64::from_bits(bits);
                if v.is_finite() {
                    return Some(Arg::NumConst(v));
                }
            }
            Some(Arg::Any(operand.to_vec()))
        }
        [W::LocalGet(n)] if is_immutable_caller_local(n) => Some(Arg::Any(operand.to_vec())),
        [W::RefNull(_)] => Some(Arg::Any(operand.to_vec())),
        [W::LocalGet(n), W::LocalGet(other), W::Call(f)]
            if f == "$fs_pair_local_box"
                && is_immutable_caller_local(n)
                && is_immutable_caller_local(other) =>
        {
            Some(Arg::PairLocal(n.clone(), other.clone()))
        }
        _ => None,
    }
}

pub(crate) fn parse_const_number(name: &str) -> Option<f64> {
    let hex = name.strip_prefix("$fs_constant_number_")?;
    let bits = u64::from_str_radix(hex, 16).ok()?;
    let v = f64::from_bits(bits);
    v.is_finite().then_some(v)
}

fn bail_if_zero() -> Vec<W> {
    vec![W::I32Eqz, W::r#if(vec![W::br(BAIL_LABEL)], None)]
}

fn bail_if_nonzero() -> Vec<W> {
    vec![W::r#if(vec![W::br(BAIL_LABEL)], None)]
}

/// Detect the sloppy-receiver prologue prepended by `call_protocol::mark_with_feedback`.
fn is_sloppy_receiver_prologue(code: &[W], this_name: &str) -> bool {
    let [W::LocalGet(l0), W::RefTest(T::NullRef), W::If { then, r#else: Some(otherwise) }] = code else {
        return false;
    };
    if l0.as_str() != this_name {
        return false;
    }
    let then = then.borrow();
    if *then != [W::global_get("$global_this"), W::local_set(this_name)] {
        return false;
    }
    let otherwise = otherwise.borrow();
    matches!(
        otherwise.as_slice(),
        [W::LocalGet(l1), W::RefTest(T::Ref(ty, Nullable::False)), W::I32Eqz, W::If { r#else: None, .. }]
            if l1.as_str() == this_name && ty == "$Object"
    )
}

/// Detect the `new.target` prologue emitted at the top of JS functions before
/// `late_cleanup` removes unused ones.
fn is_new_target_prologue(code: &[W], meta_name: &str) -> Option<Name> {
    let [W::LocalGet(meta), W::RefTest(T::NullRef), W::If { then, r#else: Some(otherwise) }] = code else {
        return None;
    };
    if meta.as_str() != meta_name {
        return None;
    }
    let then = then.borrow();
    let [W::RefNull(T::Anyref), W::LocalSet(target)] = then.as_slice() else {
        return None;
    };
    let otherwise = otherwise.borrow();
    let ok = matches!(
        otherwise.as_slice(),
        [
            W::LocalGet(m),
            W::RefCast(T::Ref(ty, Nullable::False)),
            W::StructGet(sty, field),
            W::LocalSet(target2),
        ] if m.as_str() == meta_name && ty == "$FunctionMetadata" && sty == "$FunctionMetadata" && field == "$new_target" && target2 == target
    );
    ok.then(|| target.clone())
}

/// Collect write counts for every local in `list` and reject loops, `try`,
/// non-void block signatures, or top-level side effects up front. Unsupported
/// operations nested inside one arm of an `If` are still scanned for local
/// writes so `Lowerer` can safely replace a cold/throwing arm with `br $fs_inl_bail`.
fn scan_writes(
    list: &[W],
    depth: usize,
    writes: &mut HashMap<Name, (usize, usize)>, // (total_writes, nested_writes)
) -> bool {
    for w in list {
        match w {
            W::Loop { .. } | W::Try { .. } => return false,
            W::ReturnCall(_)
            | W::CallIndirect { .. }
            | W::CallRef(_)
            | W::Throw(_)
            | W::Identifier(_)
            | W::StructSet(_, _)
            | W::ArraySet(_)
            | W::I32Store(_)
            | W::I64Store(_)
            | W::F64Store(_)
                if depth == 0 =>
            {
                return false;
            }
            W::GlobalSet(name) if depth == 0 && !name.starts_with("$fs_new_site_") && !diagnostic(name) => return false,
            W::Br(label) | W::BrIf(label) if label.parse::<u32>().is_ok() => return false,
            W::LocalSet(name) | W::LocalTee(name) => {
                let entry = writes.entry(name.clone()).or_insert((0, 0));
                entry.0 += 1;
                if depth > 0 {
                    entry.1 += 1;
                }
            }
            W::Block { signature, instructions, .. } => {
                if !signature.params.is_empty() || signature.result.is_some() {
                    return false;
                }
                if !scan_writes(&instructions.borrow(), depth + 1, writes) {
                    return false;
                }
            }
            W::If { then, r#else } => {
                if !scan_writes(&then.borrow(), depth + 1, writes) {
                    return false;
                }
                if let Some(other) = r#else
                    && !scan_writes(&other.borrow(), depth + 1, writes)
                {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// A diagnostic counter of `guard_stats` or `call_feedback`. With
/// `OFFSCRIPT_CHAIN_OPT` a nested site keeps its counters, so that counting
/// does not change which chains are inlined.
fn diagnostic(global: &str) -> bool {
    chain::enabled() && (global.starts_with("$fs_guard_") || global.starts_with("$fs_feedback_"))
}

#[derive(Clone)]
struct LowererSnapshot {
    vars: HashMap<Name, Var>,
    locals: ScratchLocals,
    initialized: BTreeSet<Name>,
    init_code_len: usize,
    label_map: HashMap<Name, Name>,
    dense_reads: usize,
    nested_id: usize,
    used_xm_read_miss: bool,
}

struct Lowerer<'a> {
    module: &'a WatModule,
    box_number: &'static str,
    split: bool,
    prime_reads: bool,
    used_xm_read_miss: bool,
    site_id: usize,
    vars: HashMap<Name, Var>,
    callee: &'a WatFunction,
    writes: HashMap<Name, (usize, usize)>,
    locals: ScratchLocals,
    initialized: BTreeSet<Name>,
    init_code: Vec<W>,
    label_map: HashMap<Name, Name>,
    dense_reads: usize,
    nested_id: usize,
}

impl<'a> Lowerer<'a> {
    fn snapshot(&self) -> LowererSnapshot {
        LowererSnapshot {
            vars: self.vars.clone(),
            locals: self.locals,
            initialized: self.initialized.clone(),
            init_code_len: self.init_code.len(),
            label_map: self.label_map.clone(),
            dense_reads: self.dense_reads,
            nested_id: self.nested_id,
            used_xm_read_miss: self.used_xm_read_miss,
        }
    }

    fn restore(&mut self, snap: LowererSnapshot) {
        self.vars = snap.vars;
        self.locals = snap.locals;
        self.initialized = snap.initialized;
        self.init_code.truncate(snap.init_code_len);
        self.label_map = snap.label_map;
        self.dense_reads = snap.dense_reads;
        self.nested_id = snap.nested_id;
        self.used_xm_read_miss = snap.used_xm_read_miss;
    }

    fn alloc_f64(&mut self) -> Option<Name> {
        let idx = usize::from(self.locals.f_count);
        if idx >= INL_F.len() {
            return None;
        }
        self.locals.f_count += 1;
        Some(INL_F[idx].into())
    }

    fn alloc_any(&mut self) -> Option<Name> {
        let idx = usize::from(self.locals.r_count);
        if idx >= INL_R.len() {
            return None;
        }
        self.locals.r_count += 1;
        Some(INL_R[idx].into())
    }

    fn alloc_i32(&mut self) -> Option<Name> {
        let idx = usize::from(self.locals.i_count);
        if idx >= INL_I.len() {
            return None;
        }
        self.locals.i_count += 1;
        Some(INL_I[idx].into())
    }

    fn ensure_var_for_local(&mut self, name: &Name, init_if_unread: bool) -> Option<Var> {
        if let Some(v) = self.vars.get(name) {
            return Some(v.clone());
        }
        let ty = self.callee.locals.get(name)?;
        let var = match ty {
            T::F64 => {
                let slot = self.alloc_f64()?;
                if init_if_unread && self.initialized.insert(slot.clone()) {
                    self.init_code.extend([W::F64Const(0.0), W::local_set(&slot)]);
                }
                Var::LocalF64(slot)
            }
            T::Anyref => {
                let slot = self.alloc_any()?;
                if init_if_unread && self.initialized.insert(slot.clone()) {
                    self.init_code.extend([W::ref_null_any(), W::local_set(&slot)]);
                }
                Var::LocalAny(slot)
            }
            T::I32 => {
                let slot = self.alloc_i32()?;
                if init_if_unread && self.initialized.insert(slot.clone()) {
                    self.init_code.extend([W::I32Const(0), W::local_set(&slot)]);
                }
                Var::LocalI32(slot)
            }
            T::Ref(ty_name, Nullable::True)
                if matches!(
                    ty_name.as_str(),
                    "$Object"
                        | "$Function"
                        | "$PropertyValuesArray"
                        | "$PropertyShape"
                        | "$Array"
                        | "$AnyrefArray"
                        | "$Scope"
                        | "$Cell"
                        | "$EntriesArray"
                ) =>
            {
                let slot = self.alloc_any()?;
                if init_if_unread && self.initialized.insert(slot.clone()) {
                    self.init_code.extend([W::ref_null_any(), W::local_set(&slot)]);
                }
                Var::LocalRef(slot, ty_name.clone())
            }
            _ => return None,
        };
        self.vars.insert(name.clone(), var.clone());
        Some(var)
    }

    fn eval_var(&self, var: &Var) -> SVal {
        match var {
            Var::Arg(Arg::NumLocal(n)) => SVal::Num(vec![W::local_get(n)]),
            Var::Arg(Arg::NumConst(v)) => SVal::Num(vec![W::F64Const(*v)]),
            Var::Arg(Arg::BoolConst(b)) => SVal::Bool(vec![W::I32Const(i32::from(*b))]),
            Var::Arg(Arg::I31Const(v)) => SVal::I31(vec![W::I32Const(*v), W::RefI31]),
            Var::Arg(Arg::PairLocal(n, other)) => SVal::Any(vec![
                W::local_get(n),
                W::local_get(other),
                W::call("$fs_pair_local_box"),
            ]),
            Var::Arg(Arg::Any(ops)) => SVal::Any(ops.clone()),
            Var::LocalF64(n) => SVal::Num(vec![W::local_get(n)]),
            Var::LocalAny(n) => SVal::Any(vec![W::local_get(n)]),
            Var::LocalRef(n, ty) => SVal::Ref(ty.clone(), vec![W::local_get(n), W::RefCast(T::ref_null(ty.as_str()))]),
            Var::LocalI32(n) => SVal::I32(vec![W::local_get(n)]),
            Var::ConstNull => SVal::Any(vec![W::ref_null_any()]),
            Var::GlobalThis => SVal::Any(vec![W::global_get("$global_this")]),
            Var::Scope => SVal::Ref("$Scope".into(), vec![W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$scope")]),
            Var::Count(c) => SVal::I32(vec![W::I32Const(*c)]),
        }
    }

    fn to_num(&mut self, val: SVal) -> Option<Vec<W>> {
        match val {
            SVal::Num(ops) => Some(ops),
            SVal::Any(ops) => {
                // Fast path for a caller arithmetic pair local: `(num, other)`
                // is already a Number when `other == null`.
                if let [W::LocalGet(n), W::LocalGet(other), W::Call(f)] = ops.as_slice()
                    && f == "$fs_pair_local_box"
                {
                    let mut code = vec![W::local_get(other), W::ref_test(T::NullRef)];
                    code.extend(bail_if_zero());
                    code.push(W::local_get(n));
                    return Some(code);
                }
                self.locals.val = true;
                let mut code = ops;
                code.extend([W::local_tee(INL_VAL), W::ref_test(T::r#ref("$Number"))]);
                code.extend(bail_if_zero());
                code.extend([
                    W::local_get(INL_VAL),
                    W::ref_cast(T::r#ref("$Number")),
                    W::struct_get("$Number", "$value"),
                ]);
                Some(code)
            }
            _ => None,
        }
    }

    fn to_any(&self, val: SVal) -> Option<Vec<W>> {
        match val {
            SVal::Any(ops) | SVal::Ref(_, ops) | SVal::I31(ops) => Some(ops),
            SVal::Num(mut ops) => {
                ops.push(W::call(self.box_number));
                Some(ops)
            }
            SVal::Bool(mut ops) => {
                ops.push(W::RefI31);
                Some(ops)
            }
            _ => None,
        }
    }

    fn to_i32(&self, val: SVal) -> Option<Vec<W>> {
        match val {
            SVal::Bool(ops) | SVal::I32(ops) => Some(ops),
            SVal::SiteOp(op) => Some(vec![op]),
            _ => None,
        }
    }

    /// Convert a numeric `SVal` to JS `ToInt32` (`i32`), bailing on non-Number
    /// or out-of-int32-range (`NaN`, `±Infinity`, or outside `[-2^31, 2^31-1]`).
    fn to_js_i32(&mut self, val: SVal) -> Option<Vec<W>> {
        if let SVal::Num(ops) = &val
            && let [W::F64Const(c)] = ops.as_slice()
            && c.is_finite()
            && *c >= -2147483648.0
            && *c <= 2147483647.0
        {
            return Some(vec![W::I32Const(*c as i32)]);
        }
        let num = self.to_num(val)?;
        let tmp = self.alloc_f64()?;
        let mut code = num;
        code.extend([
            W::local_tee(&tmp),
            W::F64Const(-2147483648.0),
            W::F64Ge,
            W::local_get(&tmp),
            W::F64Const(2147483647.0),
            W::F64Le,
            W::I32And,
        ]);
        code.extend(bail_if_zero());
        code.extend([W::local_get(&tmp), W::I32TruncF64S]);
        Some(code)
    }

    fn emit_return(&mut self, val: SVal, out: &mut Vec<W>, branch_done: bool) -> Option<()> {
        if self.split {
            let num = self.to_num(val)?;
            out.extend(num);
            out.extend([W::local_set(DIRECT_NUMBER), W::ref_null_any(), W::local_set(DIRECT_RESULT)]);
        } else {
            let any = self.to_any(val)?;
            out.extend(any);
            out.push(W::local_set(DIRECT_RESULT));
        }
        if branch_done {
            out.push(W::br(DONE_LABEL));
        }
        Some(())
    }

    fn emit_compact_property_read(&mut self, target: SVal, key_op: W, site: W) -> Option<Vec<W>> {
        let target_ops = self.to_any(target)?;
        self.locals.val = true;
        self.locals.obj = true;
        self.locals.site = true;
        let mut code = target_ops;
        code.extend([W::local_tee(INL_VAL), W::ref_test(T::r#ref("$Object"))]);
        code.extend(bail_if_zero());
        code.extend([
            W::local_get(INL_VAL),
            W::ref_cast(T::r#ref("$Object")),
            W::local_tee(INL_OBJ),
            W::struct_get("$Object", "$value"),
            W::ref_test(T::NullRef),
        ]);
        code.extend(bail_if_zero());
        code.extend([
            W::local_get(INL_OBJ),
            W::struct_get("$PropertyMap", "$shape"),
            W::ref_test(T::r#ref("$PropertyShape")),
        ]);
        code.extend(bail_if_zero());
        // Preserve `key_op` as a pure constant drop marker so post-inlining
        // `js_scalar` can resolve the exact static property name `K`.
        if self.prime_reads {
            self.used_xm_read_miss = true;
            code.extend([
                key_op.clone(),
                W::Drop,
                site,
                W::local_set(INL_SITE),
                W::local_get(INL_OBJ),
                W::struct_get("$PropertyMap", "$shape"),
                W::struct_get("$PropertyShape", "$id"),
                W::I32Const(1),
                W::I32Add,
                W::local_get(INL_SITE),
                W::I32Const(24),
                W::I32Add,
                W::I32Load(None),
                W::I32Eq,
                W::r#if(
                    vec![
                        W::local_get(INL_OBJ),
                        W::struct_get("$PropertyMap", "$values"),
                        W::local_get(INL_SITE),
                        W::I32Const(28),
                        W::I32Add,
                        W::I32Load(None),
                        W::array_get("$PropertyValuesArray"),
                        W::local_set(INL_VAL),
                    ],
                    Some(vec![
                        W::local_get(INL_OBJ),
                        W::RefAsNonNull,
                        W::local_get(INL_OBJ),
                        W::struct_get("$PropertyMap", "$shape"),
                        W::RefAsNonNull,
                        key_op,
                        W::local_get(INL_SITE),
                        W::call(XM_READ_MISS),
                        W::local_set(INL_VAL),
                        W::global_get(XM_READ_OK),
                        W::I32Eqz,
                        W::br_if(BAIL_LABEL),
                    ]),
                ),
                W::local_get(INL_VAL),
            ]);
            return Some(code);
        }
        code.extend([
            key_op,
            W::Drop,
            site,
            W::local_set(INL_SITE),
            W::local_get(INL_OBJ),
            W::struct_get("$PropertyMap", "$shape"),
            W::struct_get("$PropertyShape", "$id"),
            W::I32Const(1),
            W::I32Add,
            W::local_get(INL_SITE),
            W::I32Const(24),
            W::I32Add,
            W::I32Load(None),
            W::I32Ne,
        ]);
        code.extend(bail_if_nonzero());
        code.extend([
            W::local_get(INL_OBJ),
            W::struct_get("$PropertyMap", "$values"),
            W::local_get(INL_SITE),
            W::I32Const(28),
            W::I32Add,
            W::I32Load(None),
            W::array_get("$PropertyValuesArray"),
        ]);
        Some(code)
    }

    /// Lower `call $get_property_value` (emitted by `oxc` for parameter/local
    /// `ObjectPattern` destructuring such as `function f({ a, b })`) to a
    /// guarded own-data-property compact slot read (`fs_compact_slot`), bailing
    /// out on missing keys, prototype properties, accessors, or Proxies.
    fn emit_direct_compact_slot_read(&mut self, target: SVal, key_op: W) -> Option<Vec<W>> {
        let target_ops = self.to_any(target)?;
        self.locals.val = true;
        self.locals.obj = true;
        self.locals.site = true;
        let mut code = target_ops;
        code.extend([W::local_tee(INL_VAL), W::ref_test(T::r#ref("$Object"))]);
        code.extend(bail_if_zero());
        code.extend([
            W::local_get(INL_VAL),
            W::ref_cast(T::r#ref("$Object")),
            W::local_tee(INL_OBJ),
            W::struct_get("$Object", "$value"),
            W::ref_test(T::NullRef),
        ]);
        code.extend(bail_if_zero());
        code.extend([
            W::local_get(INL_OBJ),
            W::struct_get("$PropertyMap", "$shape"),
            W::ref_test(T::r#ref("$PropertyShape")),
        ]);
        code.extend(bail_if_zero());
        code.extend([
            W::local_get(INL_OBJ),
            W::struct_get("$PropertyMap", "$shape"),
            W::struct_get("$PropertyShape", "$attributes"),
            W::ref_test(T::NullRef),
        ]);
        code.extend(bail_if_zero());
        code.extend([
            W::local_get(INL_OBJ),
            W::RefAsNonNull,
            key_op,
            W::call("$fs_compact_slot"),
            W::local_tee(INL_SITE),
            W::I32Const(0),
            W::I32LtS,
        ]);
        code.extend(bail_if_nonzero());
        code.extend([
            W::local_get(INL_OBJ),
            W::struct_get("$PropertyMap", "$values"),
            W::local_get(INL_SITE),
            W::array_get("$PropertyValuesArray"),
        ]);
        Some(code)
    }

    /// Guard an operand for `$fs_string_concat*` so `ToPrimitive`/`ToString`
    /// never throws (`Symbol`/`BigInt`/`RangeError`) or invokes user JS (`Object`).
    fn to_safe_string_operand(&mut self, val: SVal) -> Option<Vec<W>> {
        match val {
            SVal::Num(mut ops) => {
                ops.push(W::call(self.box_number));
                return Some(ops);
            }
            SVal::Bool(mut ops) => {
                ops.push(W::RefI31);
                return Some(ops);
            }
            SVal::I31(ops) => return Some(ops),
            _ => {}
        }
        let mut code = self.to_any(val)?;
        if matches!(code.as_slice(), [W::GlobalGet(g)] if g.starts_with("$fs_constant_string_"))
            || matches!(
                code.as_slice(),
                [.., W::I32Const(len), W::Call(c)]
                    if c == "$new_static_string" && *len >= 0 && *len < (1 << 27)
            )
        {
            return Some(code);
        }
        let slot = self.alloc_any()?;
        code.extend([
            W::local_tee(&slot),
            W::ref_test(T::r#ref("$String")),
            W::r#if(
                vec![
                    W::local_get(&slot),
                    W::ref_cast(T::r#ref("$String")),
                    W::struct_get("$String", "$length"),
                    W::I32Const(1 << 27),
                    W::I32GeS,
                    W::br_if(BAIL_LABEL),
                ],
                Some(vec![
                    W::local_get(&slot),
                    W::ref_test(T::r#ref("$StaticString")),
                    W::r#if(
                        vec![
                            W::local_get(&slot),
                            W::ref_cast(T::r#ref("$StaticString")),
                            W::struct_get("$StaticString", "$length"),
                            W::I32Const(1 << 27),
                            W::I32GeS,
                            W::br_if(BAIL_LABEL),
                        ],
                        Some(vec![
                            W::local_get(&slot),
                            W::ref_test(T::r#ref("$Number")),
                            W::local_get(&slot),
                            W::ref_test(T::NullRef),
                            W::I32Or,
                            W::local_get(&slot),
                            W::ref_test(T::r#ref("i31")),
                            W::I32Or,
                            W::I32Eqz,
                            W::br_if(BAIL_LABEL),
                        ]),
                    ),
                ]),
            ),
            W::local_get(&slot),
        ]);
        Some(code)
    }

    /// A fixed index of a dense array can produce a split Number directly.
    /// Holes, indexed accessors and other receivers take the original leaf.
    fn dense_number_read(&mut self, target: SVal, key: SVal) -> Option<Vec<W>> {
        let SVal::Num(ops) = key else { return None };
        let [W::F64Const(number)] = ops.as_slice() else { return None };
        let index = *number as i32;
        if !self.split || index < 0 || f64::from(index) != *number { return None; }

        const ELEMENT: &str = "$fs_inl_element";
        // The runtime canonicalizes stored NaNs away from FS_ARRAY_HOLE.
        const ARRAY_HOLE: i64 = 0x7ff4_0000_0000_0001;
        self.locals.array = true;
        self.dense_reads += 1;
        let value = self.alloc_f64()?;
        let mut code = self.to_any(target)?;
        code.extend([
            W::Identifier(crate::allocator::flat_body(
                "block $array (param anyref) (result (ref $Array))
                   br_on_cast $array anyref (ref $Array) drop br $fs_inl_bail
                 end"
            )),
            W::local_tee(INL_ARRAY), W::struct_get("$Array", "$length"),
            W::i32_const(index), W::I32LeS, W::br_if(BAIL_LABEL),
        ]);
        let mut element = vec![W::block("$fs_inl_boxed", Signature::default(), vec![
            W::local_get(INL_ARRAY), W::struct_get("$Array", "$numbers"),
            W::Identifier("br_on_null $fs_inl_boxed".into()),
            W::i32_const(index), W::array_get("$F64Array"), W::local_tee(&value),
            W::I64ReinterpretF64, W::I64Const(ARRAY_HOLE), W::I64Eq, W::br_if(BAIL_LABEL),
            W::br(ELEMENT),
        ])];
        element.extend(self.to_num(SVal::Any(vec![
            W::local_get(INL_ARRAY), W::struct_get("$Array", "$array"),
            W::i32_const(index), W::array_get("$AnyrefArray"),
        ]))?);
        element.push(W::local_set(&value));
        code.extend([W::block(ELEMENT, Signature::default(), element), W::local_get(&value)]);
        Some(code)
    }

    fn pop_pair_operand(&mut self, stack: &mut Vec<SVal>, repr: char) -> Option<Vec<W>> {
        match repr {
            'n' => {
                let v = stack.pop()?;
                self.to_num(v)
            }
            'r' => {
                let v = stack.pop()?;
                self.to_num(v)
            }
            's' | 'e' | 't' | 'l' => {
                let other = stack.pop()?;
                let mut code = self.to_num(stack.pop()?)?;
                match other {
                    SVal::PairNull => {}
                    // An inlined call stores its pair in two locals. Once
                    // reloaded, the value half no longer carries PairNull.
                    // Check the actual marker before using the f64 half.
                    SVal::Any(ops) if repr != 't' && chain::enabled() => {
                        code.extend(ops);
                        code.push(W::ref_test(T::NullRef));
                        code.extend(bail_if_zero());
                    }
                    _ => return None,
                }
                Some(code)
            }
            _ => None,
        }
    }

    /// Evaluate the operands that are still deferred on `stack` into scratch
    /// slots, in their order, so that `out` can take an operation that Wasm
    /// evaluates after them. Without `OFFSCRIPT_CHAIN_OPT`, reject instead.
    fn settle(&mut self, stack: &mut [SVal], out: &mut Vec<W>) -> Option<()> {
        if stack.is_empty() {
            return Some(());
        }
        if !chain::enabled() {
            return None;
        }
        for value in stack {
            let pure = match value {
                SVal::SiteOp(_) | SVal::PairNull => true,
                SVal::Num(ops) | SVal::Bool(ops) | SVal::I32(ops) | SVal::I31(ops) | SVal::Any(ops) => match ops.as_slice() {
                    [W::LocalGet(local)] => is_immutable_caller_local(local),
                    [W::F64Const(_) | W::I32Const(_) | W::RefNull(_)] => true,
                    [W::GlobalGet(name)] => name.starts_with("$fs_constant_"),
                    _ => false,
                },
                SVal::Ref(ty, ops) => ty == "$Scope"
                    && *ops == [W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$scope")],
            };
            if pure {
                continue;
            }
            *value = match std::mem::replace(value, SVal::PairNull) {
                SVal::Num(ops) => {
                    let slot = self.alloc_f64()?;
                    out.extend(ops);
                    out.push(W::local_set(&slot));
                    SVal::Num(vec![W::local_get(&slot)])
                }
                kept @ (SVal::Bool(_) | SVal::I32(_)) => {
                    let boolean = matches!(kept, SVal::Bool(_));
                    let slot = self.alloc_i32()?;
                    out.extend(self.to_i32(kept)?);
                    out.push(W::local_set(&slot));
                    let read = vec![W::local_get(&slot)];
                    if boolean { SVal::Bool(read) } else { SVal::I32(read) }
                }
                SVal::Any(ops) => {
                    let slot = self.alloc_any()?;
                    out.extend(ops);
                    out.push(W::local_set(&slot));
                    SVal::Any(vec![W::local_get(&slot)])
                }
                SVal::I31(ops) => {
                    let slot = self.alloc_any()?;
                    out.extend(ops);
                    out.push(W::local_set(&slot));
                    SVal::I31(vec![W::local_get(&slot), W::ref_cast(T::r#ref("i31"))])
                }
                // A slot would lose the exact reference type.
                SVal::Ref(..) | SVal::SiteOp(_) | SVal::PairNull => return None,
            };
        }
        Some(())
    }

    /// A module binding's value from `reader` (`chain::install_reads`), whose
    /// operands `[scope, name, cell]` are on `stack`. A binding it cannot read
    /// without the runtime, or an uninitialized one, bails out.
    fn module_read(&mut self, reader: &str, stack: &mut Vec<SVal>) -> Option<()> {
        if self.prime_reads {
            return None;
        }
        let (Some(SVal::SiteOp(cell)), Some(SVal::SiteOp(key))) = (stack.pop(), stack.pop()) else {
            return None;
        };
        let SVal::Ref(ty, mut ops) = stack.pop()? else { return None; };
        if ty != "$Scope" {
            return None;
        }
        self.locals.val = true;
        if !matches!(ops.last(), Some(W::RefAsNonNull)) {
            ops.push(W::RefAsNonNull);
        }
        ops.extend([key, cell, W::call(reader)]);
        ops.extend(chain::read_check(INL_VAL, BAIL_LABEL));
        stack.push(SVal::Any(ops));
        Some(())
    }

    fn lower_call(&mut self, name: &str, stack: &mut Vec<SVal>) -> Option<()> {
        if let Some(reader) = chain::reader(self.module, name) {
            return self.module_read(&reader, stack);
        }
        match predicate_name(name) {
            "$arguments_declared" => return Some(()),
            "$fs_box_number" | "$new_number" => {
                let v = stack.pop()?;
                let n = self.to_num(v)?;
                stack.push(SVal::Num(n));
                return Some(());
            }
            "$new_boolean" => {
                let v = stack.pop()?;
                let b = self.to_i32(v)?;
                stack.push(SVal::Bool(b));
                return Some(());
            }
            "$fs_pair_local_box" => {
                match stack.pop()? {
                    SVal::PairNull => {}
                    _ => return None,
                }
                let v = stack.pop()?;
                let n = self.to_num(v)?;
                stack.push(SVal::Num(n));
                return Some(());
            }
            "$cast_ref_to_i32_bool" | "$fs_local_cast_ref_to_i32_bool" => {
                let v = stack.pop()?;
                match v {
                    SVal::Bool(b) => stack.push(SVal::Bool(b)),
                    SVal::Num(n) => {
                        let tmp = self.alloc_f64()?;
                        let mut code = n;
                        code.extend([
                            W::local_tee(&tmp),
                            W::local_get(&tmp),
                            W::F64Eq,
                            W::local_get(&tmp),
                            W::F64Const(0.0),
                            W::F64Ne,
                            W::I32And,
                        ]);
                        stack.push(SVal::Bool(code));
                    }
                    SVal::Any(mut e) | SVal::I31(mut e) => {
                        e.push(W::call(name));
                        stack.push(SVal::Bool(e));
                    }
                    _ => return None,
                }
                return Some(());
            }
            "$logical_not" | "$fs_local_logical_not" => {
                let v = stack.pop()?;
                match v {
                    SVal::Bool(mut b) => {
                        b.push(W::I32Eqz);
                        stack.push(SVal::Bool(b));
                    }
                    SVal::Any(mut e) | SVal::I31(mut e) => {
                        let truthy = if name == "$fs_local_logical_not" {
                            "$fs_local_cast_ref_to_i32_bool"
                        } else {
                            "$cast_ref_to_i32_bool"
                        };
                        e.extend([W::call(truthy), W::I32Eqz]);
                        stack.push(SVal::Bool(e));
                    }
                    SVal::Num(n) => {
                        let tmp = self.alloc_f64()?;
                        let mut code = n;
                        code.extend([
                            W::local_tee(&tmp),
                            W::local_get(&tmp),
                            W::F64Eq,
                            W::local_get(&tmp),
                            W::F64Const(0.0),
                            W::F64Ne,
                            W::I32And,
                            W::I32Eqz,
                        ]);
                        stack.push(SVal::Bool(code));
                    }
                    _ => return None,
                }
                return Some(());
            }
            "$unary_minus" => {
                let v = stack.pop()?;
                let mut n = self.to_num(v)?;
                n.push(W::F64Neg);
                stack.push(SVal::Num(n));
                return Some(());
            }
            "$add" | "$sub" | "$mul" | "$div" => {
                let b = stack.pop()?;
                let a = stack.pop()?;
                let mut code = self.to_num(a)?;
                code.extend(self.to_num(b)?);
                code.push(match name {
                    "$add" => W::F64Add,
                    "$sub" => W::F64Sub,
                    "$mul" => W::F64Mul,
                    "$div" => W::F64Div,
                    _ => unreachable!(),
                });
                stack.push(SVal::Num(code));
                return Some(());
            }
            "$fs_bit_and" | "$fs_bit_or" | "$fs_bit_xor" | "$fs_bit_shl" | "$fs_bit_shr" | "$fs_bit_ushr" => {
                let b = stack.pop()?;
                let a = stack.pop()?;
                let mut code = self.to_js_i32(a)?;
                code.extend(self.to_js_i32(b)?);
                let (op, conv) = match name {
                    "$fs_bit_and" => (W::I32And, W::F64ConvertI32S),
                    "$fs_bit_or" => (W::I32Or, W::F64ConvertI32S),
                    "$fs_bit_xor" => (W::I32Xor, W::F64ConvertI32S),
                    "$fs_bit_shl" => (W::I32Shl, W::F64ConvertI32S),
                    "$fs_bit_shr" => (W::I32ShrS, W::F64ConvertI32S),
                    "$fs_bit_ushr" => (W::I32ShrU, W::F64ConvertI32U),
                    _ => unreachable!(),
                };
                code.extend([op, conv]);
                stack.push(SVal::Num(code));
                return Some(());
            }
            "$fs_bit_not" => {
                let a = stack.pop()?;
                let mut code = self.to_js_i32(a)?;
                code.extend([W::I32Const(-1), W::I32Xor, W::F64ConvertI32S]);
                stack.push(SVal::Num(code));
                return Some(());
            }
            "$fs_number_to_int32" => {
                let a = stack.pop()?;
                let code = self.to_js_i32(a)?;
                stack.push(SVal::I32(code));
                return Some(());
            }
            "$less_than" | "$less_than_or_equal" | "$greater_than" | "$greater_than_or_equal" => {
                let b = stack.pop()?;
                let a = stack.pop()?;
                let mut code = self.to_num(a)?;
                code.extend(self.to_num(b)?);
                code.push(match name {
                    "$less_than" => W::F64Lt,
                    "$less_than_or_equal" => W::F64Le,
                    "$greater_than" => W::F64Gt,
                    "$greater_than_or_equal" => W::F64Ge,
                    _ => unreachable!(),
                });
                stack.push(SVal::Bool(code));
                return Some(());
            }
            "$strict_equal" | "$strict_not_equal" | "$fs_local_strict_equal" | "$fs_local_strict_not_equal" => {
                let b = stack.pop()?;
                let a = stack.pop()?;
                if matches!((&a, &b), (SVal::Num(_), SVal::Num(_))) {
                    let mut code = self.to_num(a)?;
                    code.extend(self.to_num(b)?);
                    code.push(if matches!(name, "$strict_equal" | "$fs_local_strict_equal") { W::F64Eq } else { W::F64Ne });
                    stack.push(SVal::Bool(code));
                } else {
                    let mut code = self.to_any(a)?;
                    code.extend(self.to_any(b)?);
                    code.push(W::call(name));
                    stack.push(SVal::I31(code));
                }
                return Some(());
            }
            // Pure, non-throwing predicates of one value: no user code, no
            // allocation (`x == null`, `typeof x === "object"`, ...).
            "$fs_loose_nullish"
            | "$fs_local_loose_nullish"
            | "$fs_typeof_is_function"
            | "$fs_local_typeof_is_function"
            | "$fs_typeof_is_object"
            | "$fs_local_typeof_is_object"
            | "$fs_typeof_is_undefined"
            | "$fs_local_typeof_is_undefined"
            | "$is_string"
            | "$fs_local_is_string"
            | "$is_null"
            | "$is_null_or_undefined"
            | "$is_boolean" => {
                let code = match primitive_test(stack.pop()?, name, None) {
                    Ok(code) => code,
                    Err(v) => {
                        let mut ops = self.to_any(v)?;
                        ops.push(W::call(name));
                        ops
                    }
                };
                stack.push(SVal::Bool(code));
                return Some(());
            }
            "$ToBoolean" => {
                let v = stack.pop()?;
                let mut code = self.to_any(v)?;
                code.push(W::call(name));
                stack.push(SVal::I31(code));
                return Some(());
            }
            "$typeof" | "$type_of" => {
                let v = stack.pop()?;
                let mut code = self.to_any(v)?;
                code.push(W::call(name));
                stack.push(SVal::Any(code));
                return Some(());
            }
            "$new_static_string" => {
                let len_op = match stack.pop()? {
                    SVal::SiteOp(op @ W::I32Const(_)) => op,
                    _ => return None,
                };
                let off_op = match stack.pop()? {
                    SVal::SiteOp(op) => op,
                    _ => return None,
                };
                stack.push(SVal::Any(vec![off_op, len_op, W::call("$new_static_string")]));
                return Some(());
            }
            "$fs_equal_literal" => {
                let len_op = match stack.pop()? {
                    SVal::SiteOp(op @ W::I32Const(_)) => op,
                    _ => return None,
                };
                let off_op = match stack.pop()? {
                    SVal::SiteOp(op) => op,
                    _ => return None,
                };
                let v = stack.pop()?;
                let mut code = self.to_any(v)?;
                code.extend([off_op, len_op, W::call(name)]);
                stack.push(SVal::Bool(code));
                return Some(());
            }
            "$fs_add_empty_string" | "$fs_concat_string" => {
                let a = stack.pop()?;
                let mut code = self.to_safe_string_operand(a)?;
                code.push(W::call(name));
                stack.push(SVal::Any(code));
                return Some(());
            }
            "$fs_string_concat" | "$fs_string_concat2" | "$fs_concat_string_values" => {
                let b = stack.pop()?;
                let a = stack.pop()?;
                let mut code = self.to_safe_string_operand(a)?;
                code.extend(self.to_safe_string_operand(b)?);
                code.push(W::call(name));
                stack.push(SVal::Any(code));
                return Some(());
            }
            "$fs_string_concat_parts" => {
                let count = match stack.pop()? {
                    SVal::SiteOp(W::I32Const(c)) if (2..=5).contains(&c) => c,
                    _ => return None,
                };
                let mut parts = Vec::with_capacity(5);
                for _ in 0..5 {
                    parts.push(stack.pop()?);
                }
                parts.reverse();
                let mut code = Vec::new();
                for (idx, part) in parts.into_iter().enumerate() {
                    if idx < count as usize {
                        code.extend(self.to_safe_string_operand(part)?);
                    } else {
                        code.extend(self.to_any(part)?);
                    }
                }
                code.extend([W::I32Const(count), W::call("$fs_string_concat_parts")]);
                stack.push(SVal::Any(code));
                return Some(());
            }
            "$create_object" => {
                stack.push(SVal::Ref("$Object".into(), vec![W::call("$create_object")]));
                return Some(());
            }
            "$create_object_literal" => {
                let cap = stack.pop()?;
                let mut code = self.to_i32(cap)?;
                code.push(W::call("$create_object_literal"));
                stack.push(SVal::Ref("$Object".into(), code));
                return Some(());
            }
            "$create_array" => {
                let len = stack.pop()?;
                let mut code = self.to_i32(len)?;
                code.push(W::call("$create_array"));
                stack.push(SVal::Ref("$Array".into(), code));
                return Some(());
            }
            "$fs_array_from_literal" => {
                let len = stack.pop()?;
                let len_ops = self.to_i32(len)?;
                let SVal::Ref(have, mut ops) = stack.pop()? else {
                    return None;
                };
                if have != "$AnyrefArray" {
                    return None;
                }
                ops.extend(len_ops);
                ops.push(W::call("$fs_array_from_literal"));
                stack.push(SVal::Ref("$Array".into(), ops));
                return Some(());
            }
            "$fs_object_with_site_shape" | "$fs_object_with_literal_values" => {
                let count = stack.pop()?;
                let count_ops = self.to_i32(count)?;
                let SVal::Ref(shape_ty, shape_ops) = stack.pop()? else {
                    return None;
                };
                let SVal::Ref(vals_ty, mut ops) = stack.pop()? else {
                    return None;
                };
                if shape_ty != "$PropertyShape" || vals_ty != "$PropertyValuesArray" {
                    return None;
                }
                ops.extend(shape_ops);
                ops.extend(count_ops);
                ops.push(W::call(name));
                stack.push(SVal::Ref("$Object".into(), ops));
                return Some(());
            }
            "$fs_new_literal" => {
                let mut key_ops = Vec::with_capacity(6);
                for _ in 0..6 {
                    match stack.pop()? {
                        SVal::SiteOp(op) => key_ops.push(op),
                        _ => return None,
                    }
                }
                key_ops.reverse();
                let layout = match stack.pop()? {
                    SVal::SiteOp(op @ W::I32Const(_)) => op,
                    _ => return None,
                };
                let SVal::Ref(vals_ty, mut ops) = stack.pop()? else {
                    return None;
                };
                if vals_ty != "$PropertyValuesArray" {
                    return None;
                }
                ops.push(layout);
                ops.extend(key_ops);
                ops.push(W::call("$fs_new_literal"));
                stack.push(SVal::Ref("$Object".into(), ops));
                return Some(());
            }
            "$fs_new_wide_literal" => {
                let SVal::Ref(keys_ty, keys_ops) = stack.pop()? else {
                    return None;
                };
                let SVal::Ref(vals_ty, mut ops) = stack.pop()? else {
                    return None;
                };
                if keys_ty != "$I32Array" || vals_ty != "$PropertyValuesArray" {
                    return None;
                }
                ops.extend(keys_ops);
                ops.push(W::call("$fs_new_wide_literal"));
                stack.push(SVal::Ref("$Object".into(), ops));
                return Some(());
            }
            "$fs_wide_literal_shape" => {
                let count = stack.pop()?;
                let count_ops = self.to_i32(count)?;
                let SVal::Ref(obj_ty, mut ops) = stack.pop()? else {
                    return None;
                };
                if obj_ty != "$Object" {
                    return None;
                }
                ops.extend(count_ops);
                ops.push(W::call("$fs_wide_literal_shape"));
                stack.push(SVal::Ref("$PropertyShape".into(), ops));
                return Some(());
            }
            "$fs_intrinsic_isArray_1" => {
                let expected = crate::intrinsics::array_is_array_code(self.module)?;
                let arg0 = stack.pop()?;
                let this = stack.pop()?;
                let callee = stack.pop()?;
                let callee_slot = self.alloc_any()?;
                let val_slot = self.alloc_any()?;
                let res_slot = self.alloc_i32()?;
                let mut code = self.to_any(callee)?;
                code.push(W::local_set(&callee_slot));
                code.extend(self.to_any(this)?);
                code.push(W::Drop);
                code.extend(self.to_any(arg0)?);
                code.push(W::local_set(&val_slot));
                code.extend(crate::intrinsics::array_predicate(
                    &callee_slot, &val_slot, expected, BAIL_LABEL, &res_slot,
                ));
                code.push(W::local_get(&res_slot));
                stack.push(SVal::Bool(code));
                return Some(());
            }
            // The same with a constant kind (`typeof x === "string"`,
            // `x === true`).
            "$fs_is_immediate" | "$fs_local_is_immediate" | "$fs_typeof_is" | "$fs_local_typeof_is" => {
                let SVal::SiteOp(W::I32Const(kind)) = stack.pop()? else { return None };
                let code = match primitive_test(stack.pop()?, name, Some(kind)) {
                    Ok(code) => code,
                    Err(v) => {
                        let mut ops = self.to_any(v)?;
                        ops.extend([W::I32Const(kind), W::call(name)]);
                        ops
                    }
                };
                stack.push(SVal::Bool(code));
                return Some(());
            }
            "$loose_equal" | "$loose_not_equal" => {
                let b = stack.pop()?;
                let a = stack.pop()?;
                let mut code = self.to_num(a)?;
                code.extend(self.to_num(b)?);
                code.push(if name == "$loose_equal" { W::F64Eq } else { W::F64Ne });
                stack.push(SVal::Bool(code));
                return Some(());
            }
            "$get_property_or_array_value" | "$fs_get_numeric_index" | "$fs_unit_dense_key" | "$fs_unit_dense_number" => {
                let key = stack.pop()?;
                let target = stack.pop()?;
                let code = self.dense_number_read(target, key)?;
                stack.push(SVal::Num(code));
                return Some(());
            }
            "$get_property_value" => {
                let key_op = match stack.pop()? {
                    SVal::SiteOp(op) => op,
                    _ => return None,
                };
                let target = stack.pop()?;
                let code = self.emit_direct_compact_slot_read(target, key_op)?;
                stack.push(SVal::Any(code));
                return Some(());
            }
            "$fs_read_named_property_at" | "$fs_unit_read_at" => {
                let site = match stack.pop()? {
                    SVal::SiteOp(op) => op,
                    _ => return None,
                };
                let key_op = match stack.pop()? {
                    SVal::SiteOp(op) => op,
                    _ => return None,
                };
                let target = stack.pop()?;
                let code = self.emit_compact_property_read(target, key_op, site)?;
                stack.push(SVal::Any(code));
                return Some(());
            }
            "$fs_property_split_at" | "$fs_unit_split_at" => {
                let site = match stack.pop()? {
                    SVal::SiteOp(op) => op,
                    _ => return None,
                };
                let key_op = match stack.pop()? {
                    SVal::SiteOp(op) => op,
                    _ => return None,
                };
                let target = stack.pop()?;
                let any_code = self.emit_compact_property_read(target, key_op, site)?;
                let num_code = self.to_num(SVal::Any(any_code))?;
                stack.push(SVal::Num(num_code));
                stack.push(SVal::PairNull);
                return Some(());
            }
            "$fs_length_read_at" | "$fs_unit_length_read_at" | "$fs_length_split_at" | "$fs_unit_length_split_at" => {
                let is_split = name.ends_with("_split_at");
                let SVal::SiteOp(_) = stack.pop()? else { return None };
                let SVal::SiteOp(_) = stack.pop()? else { return None };
                let target = stack.pop()?;
                let mut code = self.to_any(target)?;
                self.locals.val = true;
                self.locals.array = true;
                let len_slot = self.alloc_f64()?;
                code.extend([
                    W::local_tee(INL_VAL),
                    W::ref_test(T::r#ref("$String")),
                    W::r#if(
                        vec![
                            W::local_get(INL_VAL),
                            W::ref_cast(T::r#ref("$String")),
                            W::struct_get("$String", "$length"),
                            W::F64ConvertI32S,
                            W::local_set(&len_slot),
                        ],
                        Some(vec![
                            W::local_get(INL_VAL),
                            W::ref_test(T::r#ref("$StaticString")),
                            W::r#if(
                                vec![
                                    W::local_get(INL_VAL),
                                    W::ref_cast(T::r#ref("$StaticString")),
                                    W::struct_get("$StaticString", "$length"),
                                    W::F64ConvertI32S,
                                    W::local_set(&len_slot),
                                ],
                                Some(vec![
                                    W::local_get(INL_VAL),
                                    W::ref_test(T::r#ref("$Array")),
                                    W::r#if(
                                        vec![
                                            W::local_get(INL_VAL),
                                            W::ref_cast(T::r#ref("$Array")),
                                            W::local_tee(INL_ARRAY),
                                            W::struct_get("$Array", "$length"),
                                            W::local_get(INL_ARRAY),
                                            W::struct_get("$Array", "$sparse_tail"),
                                            W::I32Add,
                                            W::F64ConvertI32U,
                                            W::local_set(&len_slot),
                                        ],
                                        Some(vec![W::br(BAIL_LABEL)]),
                                    ),
                                ]),
                            ),
                        ]),
                    ),
                    W::local_get(&len_slot),
                ]);
                stack.push(SVal::Num(code));
                if is_split {
                    stack.push(SVal::PairNull);
                }
                return Some(());
            }
            _ => {}
        }
        // `$fs_unboxed_fs_bit_<op>_<mask>` from numeric_locals.rs.
        if let Some(rest) = name.strip_prefix("$fs_unboxed_fs_bit_")
            && let Some((op_name, _mask)) = rest.rsplit_once('_')
        {
            if op_name == "not" {
                let a = stack.pop()?;
                let mut code = self.to_js_i32(a)?;
                code.extend([W::I32Const(-1), W::I32Xor, W::F64ConvertI32S]);
                stack.push(SVal::Num(code));
                return Some(());
            }
            let (op, conv) = match op_name {
                "and" => (W::I32And, W::F64ConvertI32S),
                "or" => (W::I32Or, W::F64ConvertI32S),
                "xor" => (W::I32Xor, W::F64ConvertI32S),
                "shl" => (W::I32Shl, W::F64ConvertI32S),
                "shr" => (W::I32ShrS, W::F64ConvertI32S),
                "ushr" => (W::I32ShrU, W::F64ConvertI32U),
                _ => return None,
            };
            let b = stack.pop()?;
            let a = stack.pop()?;
            let mut code = self.to_js_i32(a)?;
            code.extend(self.to_js_i32(b)?);
            code.extend([op, conv]);
            stack.push(SVal::Num(code));
            return Some(());
        }
        // `$fs_pair_<op>_<r0><r1>_<value|split>` from addition_pairs.rs.
        // Linked units localize these helpers before we see their bodies.
        // Their numeric result and the slow-path guards are identical.
        if let Some(rest) = name.strip_prefix("$fs_pair_").or_else(||
            name.strip_prefix("$fs_local_fs_pair_").filter(|_| chain::enabled()))
        {
            let (body, is_split) = if let Some(b) = rest.strip_suffix("_split") {
                (b, true)
            } else if let Some(b) = rest.strip_suffix("_value") {
                (b, false)
            } else {
                return None;
            };
            let (op_name, reprs) = body.rsplit_once('_')?;
            let mut chars = reprs.chars();
            let (r0, r1) = (chars.next()?, chars.next()?);
            if chars.next().is_some() {
                return None;
            }
            let (op, is_cmp) = match op_name {
                "add" => (W::F64Add, false),
                "sub" => (W::F64Sub, false),
                "mul" => (W::F64Mul, false),
                "div" => (W::F64Div, false),
                "less_than" => (W::F64Lt, true),
                "less_than_or_equal" => (W::F64Le, true),
                "greater_than" => (W::F64Gt, true),
                "greater_than_or_equal" => (W::F64Ge, true),
                "strict_equal" | "loose_equal" => (W::F64Eq, true),
                "strict_not_equal" | "loose_not_equal" => (W::F64Ne, true),
                _ => return None,
            };
            if is_split && is_cmp {
                return None;
            }
            let b = self.pop_pair_operand(stack, r1)?;
            let a = self.pop_pair_operand(stack, r0)?;
            let mut code = a;
            code.extend(b);
            code.push(op);
            if is_cmp {
                stack.push(SVal::Bool(code));
            } else {
                stack.push(SVal::Num(code));
                if is_split {
                    stack.push(SVal::PairNull);
                }
            }
            return Some(());
        }
        None
    }

    fn lower_list(&mut self, list: &[W], depth: usize, out: &mut Vec<W>) -> Option<bool> {
        let mut stack: Vec<SVal> = Vec::new();
        let mut i = 0;
        while i < list.len() {
            // Skip source site markers (`i32.const <marker>; drop`).
            if let W::I32Const(v) = list[i]
                && (v & !0x00FF_FFFF) == jawsm::SITE_MARKER
                && matches!(list.get(i + 1), Some(W::Drop))
            {
                i += 2;
                continue;
            }
            if let Some(count @ [W::GlobalGet(read), W::I64Const(_), W::I64Add, W::GlobalSet(written)]) = list.get(i..i + 4)
                && read == written && diagnostic(read)
            {
                self.settle(&mut stack, out)?;
                out.extend_from_slice(count);
                i += 4;
                continue;
            }
            // Re-inline an already lowered `module_read` (from a wrapper).
            if let W::Call(reader) = &list[i]
                && reader.starts_with(chain::READ_PREFIX)
            {
                let check = list.get(i + 1..i + 1 + chain::READ_CHECK)?;
                if check != chain::read_check(INL_VAL, BAIL_LABEL) {
                    return None;
                }
                self.module_read(reader, &mut stack)?;
                i += 1 + chain::READ_CHECK;
                continue;
            }
            // Per-site shaped object literal (`oxc_site_literal`), keeping the
            // `$PropertyValuesArray` on `stack` across the lazy `$fs_new_site_*` init `If`.
            if let Some([
                W::GlobalGet(site0),
                W::RefTest(T::NullRef),
                W::If { then: site_init, r#else: None },
                W::GlobalGet(site1),
                W::RefCast(shape_ty),
                W::I32Const(count),
                W::Call(create_call),
            ]) = list.get(i..i + 7)
                && site0.starts_with("$fs_new_site_")
                && site0 == site1
                && *shape_ty == T::r#ref("$PropertyShape")
                && (1..=6).contains(count)
                && create_call == "$fs_object_with_site_shape"
                && {
                    let init_slice = site_init.borrow();
                    let k = *count as usize;
                    init_slice.len() == k + 2
                        && init_slice[..k].iter().all(|w| w.data_identity().is_some())
                        && matches!(
                            &init_slice[k..],
                            [W::Call(init_fn), W::GlobalSet(site2)]
                                if *init_fn == format!("$fs_init_literal_site_{count}") && site2 == site0
                        )
                }
            {
                let SVal::Ref(vals_ty, mut ops) = stack.pop()? else {
                    return None;
                };
                if vals_ty != "$PropertyValuesArray" {
                    return None;
                }
                ops.extend_from_slice(&list[i..i + 7]);
                stack.push(SVal::Ref("$Object".into(), ops));
                i += 7;
                continue;
            }
            // Re-inline an already lowered `emit_compact_property_read` (from a
            // 1-level wrapper), preserving `key_op` and any operands on `stack`.
            if let Some([
                W::LocalTee(v0),
                W::RefTest(_),
                W::I32Eqz,
                W::If { .. },
                W::LocalGet(v1),
                W::RefCast(_),
                W::LocalTee(o0),
                W::StructGet(_, _),
                W::RefTest(_),
                W::I32Eqz,
                W::If { .. },
                W::LocalGet(o1),
                W::StructGet(_, _),
                W::RefTest(_),
                W::I32Eqz,
                W::If { .. },
                key_op,
                W::Drop,
                site_op,
                W::LocalSet(s0),
                ..,
                W::ArrayGet(arr_ty),
            ]) = list.get(i..i + 38)
                && v0 == INL_VAL
                && v1 == INL_VAL
                && o0 == INL_OBJ
                && o1 == INL_OBJ
                && s0 == INL_SITE
                && arr_ty == "$PropertyValuesArray"
                && key_op.data_identity().is_some()
                && site_op.data_identity().is_some()
            {
                let target = stack.pop()?;
                let code = self.emit_compact_property_read(target, key_op.clone(), site_op.clone())?;
                stack.push(SVal::Any(code));
                i += 38;
                continue;
            }
            // Re-inline an already lowered `emit_direct_compact_slot_read` (from a
            // 1-level destructuring wrapper).
            if let Some([
                W::LocalTee(v0),
                W::RefTest(_),
                W::I32Eqz,
                W::If { .. },
                W::LocalGet(v1),
                W::RefCast(_),
                W::LocalTee(o0),
                W::StructGet(_, _),
                W::RefTest(_),
                W::I32Eqz,
                W::If { .. },
                W::LocalGet(o1),
                W::StructGet(_, _),
                W::RefTest(_),
                W::I32Eqz,
                W::If { .. },
                W::LocalGet(o2),
                W::StructGet(_, _),
                W::StructGet(_, attr_f),
                W::RefTest(_),
                W::I32Eqz,
                W::If { .. },
                W::LocalGet(o3),
                W::RefAsNonNull,
                key_op,
                W::Call(slot_fn),
                W::LocalTee(s0),
                W::I32Const(0),
                W::I32LtS,
                W::If { .. },
                W::LocalGet(o4),
                W::StructGet(_, _),
                W::LocalGet(s1),
                W::ArrayGet(arr_ty),
            ]) = list.get(i..i + 34)
                && v0 == INL_VAL
                && v1 == INL_VAL
                && o0 == INL_OBJ
                && o1 == INL_OBJ
                && o2 == INL_OBJ
                && o3 == INL_OBJ
                && o4 == INL_OBJ
                && attr_f == "$attributes"
                && slot_fn == "$fs_compact_slot"
                && s0 == INL_SITE
                && s1 == INL_SITE
                && arr_ty == "$PropertyValuesArray"
                && key_op.data_identity().is_some()
            {
                let target = stack.pop()?;
                let code = self.emit_direct_compact_slot_read(target, key_op.clone())?;
                stack.push(SVal::Any(code));
                i += 34;
                continue;
            }
            // Re-inline an already lowered `to_num` unboxing guard (from a
            // 1-level wrapper), preserving any operands on `stack`.
            if let Some([
                W::LocalTee(v0),
                W::RefTest(num_ty0),
                W::I32Eqz,
                W::If { then: bail_then, r#else: None },
                W::LocalGet(v1),
                W::RefCast(num_ty1),
                W::StructGet(s_ty, s_field),
            ]) = list.get(i..i + 7)
                && v0 == INL_VAL
                && v1 == INL_VAL
                && *num_ty0 == T::r#ref("$Number")
                && *num_ty1 == T::r#ref("$Number")
                && s_ty == "$Number"
                && s_field == "$value"
                && matches!(bail_then.borrow().as_slice(), [W::Br(lbl)] if lbl == BAIL_LABEL)
            {
                let val = stack.pop()?;
                let num = self.to_num(val)?;
                stack.push(SVal::Num(num));
                i += 7;
                continue;
            }
            // Inline TDZ check emitted by `environments::check`:
            //   local.tee $chk; ref.test (ref i31);
            //   if { local.get $chk; ref.cast (ref i31); i31.get_u; i32.const 4; i32.eq;
            //        if { local.get $chk; <name>; call $fs_lexical_read; drop } }
            //   local.get $chk
            // Handling this 4-instruction sequence as an expression preserves any
            // operands already on `stack` underneath (e.g. `v & MASK`, `obj.a + bias`).
            if let Some([
                W::LocalTee(chk0),
                W::RefTest(ty0),
                W::If { then, r#else: None },
                W::LocalGet(chk1),
            ]) = list.get(i..i + 4)
                && chk0 == chk1
                && *ty0 == T::r#ref("i31")
                && matches!(
                    then.borrow().as_slice(),
                    [
                        W::LocalGet(c2),
                        W::RefCast(ty1),
                        W::I31GetU,
                        W::I32Const(4),
                        W::I32Eq,
                        W::If { then: inner, r#else: None },
                    ] if c2 == chk0
                        && *ty1 == T::r#ref("i31")
                        && matches!(
                            inner.borrow().as_slice(),
                            [W::LocalGet(c3), _, W::Call(read), W::Drop]
                                if c3 == chk0 && read == "$fs_lexical_read"
                        )
                )
            {
                let val = stack.pop()?;
                let slot = self.alloc_any()?;
                let mut ops = self.to_any(val)?;
                ops.extend([
                    W::local_tee(&slot),
                    W::ref_test(T::r#ref("i31")),
                    W::r#if(
                        vec![
                            W::local_get(&slot),
                            W::ref_cast(T::r#ref("i31")),
                            W::I31GetU,
                            W::I32Const(4),
                            W::I32Eq,
                            W::r#if(vec![W::br(BAIL_LABEL)], None),
                        ],
                        None,
                    ),
                    W::local_get(&slot),
                ]);
                stack.push(SVal::Any(ops));
                i += 4;
                continue;
            }
            match &list[i] {
                W::Nop => {}
                W::LocalGet(local) => {
                    let var = self.ensure_var_for_local(local, true)?;
                    stack.push(self.eval_var(&var));
                }
                W::LocalSet(local) => {
                    let val = stack.pop()?;
                    if !stack.is_empty() {
                        // `oxc` clears temporary GC locals (`ref.null any; local.set $tmp`)
                        // immediately after evaluating an object/array/call expression while
                        // the resulting value sits on top of the operand stack. Appending the
                        // nulling store to the top stack expression preserves exact evaluation
                        // order (after every earlier read of `$tmp` inside that expression).
                        let is_null_clear = matches!(
                            &val,
                            SVal::Any(ops) | SVal::Ref(_, ops) if matches!(ops.as_slice(), [W::RefNull(_)])
                        );
                        if is_null_clear {
                            let var = self.ensure_var_for_local(local, depth > 0)?;
                            let (Var::LocalAny(slot) | Var::LocalRef(slot, _)) = var else {
                                return None;
                            };
                            match stack.last_mut()? {
                                SVal::Num(ops)
                                | SVal::Bool(ops)
                                | SVal::I32(ops)
                                | SVal::I31(ops)
                                | SVal::Any(ops)
                                | SVal::Ref(_, ops) => {
                                    ops.extend([W::ref_null_any(), W::local_set(&slot)]);
                                    i += 1;
                                    continue;
                                }
                                _ => return None,
                            }
                        }
                        self.settle(&mut stack, out)?;
                    }
                    let (total_writes, nested_writes) = self.writes.get(local).copied().unwrap_or((0, 0));
                    // Single top-level assignment: alias ONLY pure, unguarded reads of
                    // immutable caller locals/constants; materialize anything else (including
                    // reads of mutable callee `$fs_inl_*` slots) into a fresh scratch slot.
                    if depth == 0 && total_writes == 1 && nested_writes == 0 && !self.vars.contains_key(local) {
                        match val {
                            SVal::Num(ops) => {
                                if let [W::LocalGet(src)] = ops.as_slice()
                                    && is_immutable_caller_local(src)
                                {
                                    self.vars.insert(local.clone(), Var::Arg(Arg::NumLocal(src.clone())));
                                } else if let [W::F64Const(c)] = ops.as_slice() {
                                    self.vars.insert(local.clone(), Var::Arg(Arg::NumConst(*c)));
                                } else {
                                    let slot = self.alloc_f64()?;
                                    self.initialized.insert(slot.clone());
                                    out.extend(ops);
                                    out.push(W::local_set(&slot));
                                    self.vars.insert(local.clone(), Var::LocalF64(slot));
                                }
                                i += 1;
                                continue;
                            }
                            SVal::Any(ops)
                                if match ops.as_slice() {
                                    [W::LocalGet(src)] => is_immutable_caller_local(src),
                                    [W::GlobalGet(_) | W::RefNull(_)] => true,
                                    _ => false,
                                } =>
                            {
                                self.vars.insert(local.clone(), Var::Arg(Arg::Any(ops)));
                                i += 1;
                                continue;
                            }
                            SVal::Any(ops)
                                if matches!(
                                    ops.as_slice(),
                                    [W::LocalGet(n), W::LocalGet(other), W::Call(f)]
                                        if f == "$fs_pair_local_box"
                                            && is_immutable_caller_local(n)
                                            && is_immutable_caller_local(other)
                                ) =>
                            {
                                if let [W::LocalGet(n), W::LocalGet(other), _] = ops.as_slice() {
                                    self.vars.insert(local.clone(), Var::Arg(Arg::PairLocal(n.clone(), other.clone())));
                                }
                                i += 1;
                                continue;
                            }
                            SVal::Any(ops) | SVal::I31(ops) => {
                                let slot = self.alloc_any()?;
                                self.initialized.insert(slot.clone());
                                out.extend(ops);
                                out.push(W::local_set(&slot));
                                self.vars.insert(local.clone(), Var::LocalAny(slot));
                                i += 1;
                                continue;
                            }
                            SVal::Ref(ty, ops) => {
                                if ty == "$Scope"
                                    && ops == [W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$scope")]
                                {
                                    self.vars.insert(local.clone(), Var::Scope);
                                } else {
                                    let slot = self.alloc_any()?;
                                    self.initialized.insert(slot.clone());
                                    out.extend(ops);
                                    out.push(W::local_set(&slot));
                                    self.vars.insert(local.clone(), Var::LocalRef(slot, ty));
                                }
                                i += 1;
                                continue;
                            }
                            SVal::Bool(ops) => {
                                if let [W::I32Const(v)] = ops.as_slice() {
                                    self.vars.insert(local.clone(), Var::Arg(Arg::BoolConst(*v != 0)));
                                } else {
                                    let slot = self.alloc_any()?;
                                    self.initialized.insert(slot.clone());
                                    out.extend(ops);
                                    out.push(W::RefI31);
                                    out.push(W::local_set(&slot));
                                    self.vars.insert(local.clone(), Var::LocalAny(slot));
                                }
                                i += 1;
                                continue;
                            }
                            SVal::I32(ops) => {
                                let slot = self.alloc_i32()?;
                                self.initialized.insert(slot.clone());
                                out.extend(ops);
                                out.push(W::local_set(&slot));
                                self.vars.insert(local.clone(), Var::LocalI32(slot));
                                i += 1;
                                continue;
                            }
                            _ => return None,
                        }
                    }
                    let var = self.ensure_var_for_local(local, depth > 0)?;
                    match var {
                        Var::LocalF64(slot) => {
                            let ops = self.to_num(val)?;
                            out.extend(ops);
                            out.push(W::local_set(&slot));
                        }
                        Var::LocalAny(slot) | Var::LocalRef(slot, _) => {
                            let ops = self.to_any(val)?;
                            out.extend(ops);
                            out.push(W::local_set(&slot));
                        }
                        Var::LocalI32(slot) => {
                            let ops = self.to_i32(val)?;
                            out.extend(ops);
                            out.push(W::local_set(&slot));
                        }
                        _ => return None,
                    }
                }
                W::LocalTee(local) => {
                    let val = stack.pop()?;
                    let var = self.ensure_var_for_local(local, true)?;
                    match var {
                        Var::LocalF64(slot) => {
                            let mut ops = self.to_num(val)?;
                            ops.push(W::local_tee(&slot));
                            stack.push(SVal::Num(ops));
                        }
                        Var::LocalAny(slot) => {
                            let mut ops = self.to_any(val)?;
                            ops.push(W::local_tee(&slot));
                            stack.push(SVal::Any(ops));
                        }
                        Var::LocalRef(slot, ty) => {
                            let mut ops = self.to_any(val)?;
                            ops.extend([W::local_tee(&slot), W::RefCast(T::ref_null(ty.as_str()))]);
                            stack.push(SVal::Ref(ty, ops));
                        }
                        Var::LocalI32(slot) => {
                            let mut ops = self.to_i32(val)?;
                            ops.push(W::local_tee(&slot));
                            stack.push(SVal::I32(ops));
                        }
                        _ => return None,
                    }
                }
                // Match data_identity() (I32Const and portable GlobalGet("$fs_unit_data_*" |
                // "$fs_unit_source_*")) BEFORE W::GlobalGet so fixed and portable builds match.
                w if w.data_identity().is_some() => stack.push(SVal::SiteOp(w.clone())),
                W::GlobalGet(name) => {
                    if let Some(v) = parse_const_number(name) {
                        stack.push(SVal::Num(vec![W::F64Const(v)]));
                    } else if name.starts_with("$fs_constant_string_")
                        || name.starts_with("$fs_new_site_")
                        || name == "$global_this"
                        || name == "$global_array_prototype"
                    {
                        stack.push(SVal::Any(vec![W::global_get(name)]));
                    } else if name == "$fs_realm_tag"
                        || name == "$global_strict_mode"
                        || name == "$fs_call_budget"
                        || name.starts_with("$fs_unit_code_")
                        || name.starts_with("$fs_external_code_") && chain::enabled()
                    {
                        stack.push(SVal::I32(vec![W::global_get(name)]));
                    } else {
                        return None;
                    }
                }
                W::GlobalSet(name) if name.starts_with("$fs_new_site_") => {
                    let val = stack.pop()?;
                    if !stack.is_empty() {
                        return None;
                    }
                    let ops = self.to_any(val)?;
                    out.extend(ops);
                    out.extend([
                        W::RefCast(T::ref_null("$PropertyShape")),
                        W::global_set(name),
                    ]);
                }
                W::RefNull(T::Anyref) => stack.push(SVal::Any(vec![W::ref_null_any()])),
                W::RefNull(T::Ref(ty_name, Nullable::True)) => {
                    stack.push(SVal::Ref(ty_name.clone(), vec![W::RefNull(T::ref_null(ty_name.as_str()))]));
                }
                W::F64Const(v) => stack.push(SVal::Num(vec![W::F64Const(*v)])),
                W::RefI31 => {
                    let v = stack.pop()?;
                    let mut ops = self.to_i32(v)?;
                    ops.push(W::RefI31);
                    stack.push(SVal::I31(ops));
                }
                W::I31GetU | W::I31GetS => {
                    let v = stack.pop()?;
                    match v {
                        SVal::Bool(b) => stack.push(SVal::Bool(b)),
                        SVal::I31(mut ops) => {
                            ops.push(list[i].clone());
                            stack.push(SVal::I32(ops));
                        }
                        _ => return None,
                    }
                }
                W::StructNew(ty) if ty == "$Number" => {
                    let v = stack.pop()?;
                    let n = self.to_num(v)?;
                    stack.push(SVal::Num(n));
                }
                W::StructNew(ty) if ty == "$StaticString" => {
                    let len = stack.pop()?;
                    let off = stack.pop()?;
                    let mut ops = self.to_i32(off)?;
                    ops.extend(self.to_i32(len)?);
                    ops.push(W::struct_new("$StaticString"));
                    stack.push(SVal::Any(ops));
                }
                W::ArrayNewFixed(ty, count)
                    if ty == "$PropertyValuesArray" || ty == "$AnyrefArray" =>
                {
                    let n = usize::from(*count);
                    let mut elems = Vec::with_capacity(n);
                    for _ in 0..n {
                        elems.push(stack.pop()?);
                    }
                    elems.reverse();
                    let mut ops = Vec::new();
                    for elem in elems {
                        ops.extend(self.to_any(elem)?);
                    }
                    ops.push(W::ArrayNewFixed(ty.clone(), *count));
                    stack.push(SVal::Ref(ty.clone(), ops));
                }
                W::ArrayNewFixed(ty, count) if ty == "$I32Array" => {
                    let n = usize::from(*count);
                    let mut elems = Vec::with_capacity(n);
                    for _ in 0..n {
                        elems.push(stack.pop()?);
                    }
                    elems.reverse();
                    let mut ops = Vec::new();
                    for elem in elems {
                        ops.extend(self.to_i32(elem)?);
                    }
                    ops.push(W::ArrayNewFixed(ty.clone(), *count));
                    stack.push(SVal::Ref(ty.clone(), ops));
                }
                W::StructGet(ty, field)
                    if matches!(
                        (ty.as_str(), field.as_str()),
                        ("$Scope", "$entries" | "$parent")
                            | ("$Cell", "$value")
                            | ("$Number", "$value")
                            | ("$Function", "$func" | "$builtin" | "$strict" | "$scope")
                            | ("$Object", "$value")
                            | ("$PropertyMap", "$shape" | "$values")
                            | ("$PropertyShape", "$id")
                            | ("$Array", "$length")
                            | ("$String", "$length")
                            | ("$StaticString", "$length")
                    ) =>
                {
                    let v = stack.pop()?;
                    if self.prime_reads
                        && (matches!(ty.as_str(), "$Scope" | "$Cell")
                            || (ty == "$Function" && field == "$scope"))
                    {
                        return None;
                    }
                    if ty == "$Number" && field == "$value" {
                        let n = self.to_num(v)?;
                        stack.push(SVal::Num(n));
                    } else {
                        let SVal::Ref(have, mut ops) = v else { return None; };
                        let type_ok = have == *ty || (ty == "$PropertyMap" && have == "$Object");
                        if !type_ok {
                            return None;
                        }
                        ops.push(W::struct_get(ty, field));
                        match (ty.as_str(), field.as_str()) {
                            ("$Scope", "$entries") => stack.push(SVal::Ref("$EntriesArray".into(), ops)),
                            ("$Scope", "$parent") | ("$Function", "$scope") => {
                                stack.push(SVal::Ref("$Scope".into(), ops));
                            }
                            ("$PropertyMap", "$shape") => {
                                stack.push(SVal::Ref("$PropertyShape".into(), ops));
                            }
                            ("$PropertyMap", "$values") => {
                                stack.push(SVal::Ref("$PropertyValuesArray".into(), ops));
                            }
                            ("$Function", "$func" | "$builtin" | "$strict")
                            | ("$PropertyShape", "$id")
                            | ("$Array", "$length")
                            | ("$String", "$length")
                            | ("$StaticString", "$length") => stack.push(SVal::I32(ops)),
                            _ => stack.push(SVal::Any(ops)),
                        }
                    }
                }
                W::ArrayGet(ty) if ty == "$EntriesArray" || ty == "$PropertyValuesArray" || ty == "$AnyrefArray" => {
                    let idx = stack.pop()?;
                    let arr = stack.pop()?;
                    let SVal::Ref(have, mut ops) = arr else { return None; };
                    if have != *ty {
                        return None;
                    }
                    ops.extend(self.to_i32(idx)?);
                    ops.push(W::array_get(ty));
                    stack.push(SVal::Any(ops));
                }
                W::I32Load(None) => {
                    let addr = stack.pop()?;
                    let mut ops = self.to_i32(addr)?;
                    ops.push(W::I32Load(None));
                    stack.push(SVal::I32(ops));
                }
                W::RefEq => {
                    let b = stack.pop()?;
                    let a = stack.pop()?;
                    let mut ops = self.to_any(a)?;
                    ops.extend(self.to_any(b)?);
                    ops.push(W::RefEq);
                    stack.push(SVal::Bool(ops));
                }
                W::RefAsNonNull => {
                    let v = stack.pop()?;
                    match v {
                        SVal::Ref(ty, mut ops) => {
                            ops.push(W::RefAsNonNull);
                            stack.push(SVal::Ref(ty, ops));
                        }
                        SVal::Any(mut ops) => {
                            ops.push(W::RefAsNonNull);
                            stack.push(SVal::Any(ops));
                        }
                        SVal::I31(ops) => stack.push(SVal::I31(ops)),
                        _ => return None,
                    }
                }
                W::RefCast(ty) => {
                    let v = stack.pop()?;
                    match ty {
                        T::Ref(name, Nullable::False) if name == "$Number" => {
                            let n = self.to_num(v)?;
                            stack.push(SVal::Num(n));
                        }
                        T::Ref(name, Nullable::False) if name == "i31" => {
                            let mut ops = self.to_any(v)?;
                            ops.push(W::RefCast(ty.clone()));
                            stack.push(SVal::I31(ops));
                        }
                        T::Ref(name, _)
                            if matches!(
                                name.as_str(),
                                "$Cell"
                                    | "$Scope"
                                    | "$EntriesArray"
                                    | "$Object"
                                    | "$Function"
                                    | "$PropertyShape"
                                    | "$PropertyValuesArray"
                                    | "$Array"
                                    | "$AnyrefArray"
                                    | "$String"
                                    | "$StaticString"
                            ) =>
                        {
                            let mut ops = self.to_any(v)?;
                            ops.push(W::RefCast(ty.clone()));
                            stack.push(SVal::Ref(name.clone(), ops));
                        }
                        _ => return None,
                    }
                }
                W::RefTest(ty) => {
                    let v = stack.pop()?;
                    match (ty, v) {
                        (T::NullRef, SVal::Any(mut ops) | SVal::I31(mut ops) | SVal::Ref(_, mut ops)) => {
                            ops.push(W::ref_test(T::NullRef));
                            stack.push(SVal::Bool(ops));
                        }
                        (T::NullRef, SVal::Num(mut ops) | SVal::Bool(mut ops)) => {
                            // Keep all deferred bail-out checks in `ops` before folding.
                            ops.extend([W::Drop, W::I32Const(0)]);
                            stack.push(SVal::Bool(ops));
                        }
                        (T::Ref(name, Nullable::False), SVal::Num(mut ops)) if name == "$Number" => {
                            // Keep all deferred bail-out checks in `ops` before folding.
                            ops.extend([W::Drop, W::I32Const(1)]);
                            stack.push(SVal::Bool(ops));
                        }
                        (ty, val) => {
                            let mut ops = self.to_any(val)?;
                            ops.push(W::ref_test(ty.clone()));
                            stack.push(SVal::Bool(ops));
                        }
                    }
                }
                W::F64Add | W::F64Sub | W::F64Mul | W::F64Div => {
                    let b = stack.pop()?;
                    let a = stack.pop()?;
                    let mut ops = self.to_num(a)?;
                    ops.extend(self.to_num(b)?);
                    ops.push(list[i].clone());
                    stack.push(SVal::Num(ops));
                }
                W::F64Neg => {
                    let a = stack.pop()?;
                    let mut ops = self.to_num(a)?;
                    ops.push(W::F64Neg);
                    stack.push(SVal::Num(ops));
                }
                W::F64Eq | W::F64Ne | W::F64Lt | W::F64Le | W::F64Gt | W::F64Ge => {
                    let b = stack.pop()?;
                    let a = stack.pop()?;
                    let mut ops = self.to_num(a)?;
                    ops.extend(self.to_num(b)?);
                    ops.push(list[i].clone());
                    stack.push(SVal::Bool(ops));
                }
                W::I32Eqz => {
                    let a = stack.pop()?;
                    let mut ops = self.to_i32(a)?;
                    ops.push(W::I32Eqz);
                    stack.push(SVal::Bool(ops));
                }
                W::I32Eq
                | W::I32Ne
                | W::I32LtS
                | W::I32GtS
                | W::I32LeS
                | W::I32GeS
                | W::I32And
                | W::I32Or
                | W::I32Xor
                | W::I32Add
                | W::I32Sub
                | W::I32Shl
                | W::I32ShrS
                | W::I32ShrU => {
                    let b = stack.pop()?;
                    let a = stack.pop()?;
                    let mut ops = self.to_i32(a)?;
                    ops.extend(self.to_i32(b)?);
                    ops.push(list[i].clone());
                    stack.push(SVal::I32(ops));
                }
                W::F64ConvertI32S | W::F64ConvertI32U => {
                    let a = stack.pop()?;
                    let mut ops = self.to_i32(a)?;
                    ops.push(list[i].clone());
                    stack.push(SVal::Num(ops));
                }
                W::Drop => {
                    let v = stack.pop()?;
                    match v {
                        SVal::PairNull => {
                            // A split pair is always dropped as PairNull then Num;
                            // the paired Num's Drop emits its ops and checks stack.is_empty().
                            if !matches!(list.get(i + 1), Some(W::Drop)) {
                                return None;
                            }
                        }
                        SVal::SiteOp(_) => {
                            // Pure constant / data-relocation operand; no deferred checks.
                        }
                        SVal::Num(ops)
                        | SVal::Bool(ops)
                        | SVal::I32(ops)
                        | SVal::I31(ops)
                        | SVal::Any(ops)
                        | SVal::Ref(_, ops) => {
                            self.settle(&mut stack, out)?;
                            out.extend(ops);
                            out.push(W::Drop);
                        }
                    }
                }
                W::Call(callee) if callee == "$fs_object_pattern_require" => {
                    let val = stack.pop()?;
                    self.settle(&mut stack, out)?;
                    match val {
                        SVal::Num(ops) | SVal::Bool(ops) => {
                            out.extend(ops);
                            out.push(W::Drop);
                        }
                        other => {
                            out.extend(self.to_any(other)?);
                            out.extend([W::call("$is_null_or_undefined"), W::br_if(BAIL_LABEL)]);
                        }
                    }
                }
                W::Call(callee) if callee == "$fs_lexical_read" && depth > 0 && matches!(list.get(i + 1), Some(W::Drop)) => {
                    // Cold TDZ error branch (`environments::check`): preserve any
                    // deferred checks on the value operand, then bail out to the
                    // real scalar callee so `ReferenceError` keeps its exact stack.
                    match stack.pop()? {
                        SVal::SiteOp(_) => {}
                        _ => return None,
                    }
                    let val = stack.pop()?;
                    if !stack.is_empty() {
                        return None;
                    }
                    out.extend(self.to_any(val)?);
                    out.push(W::Drop);
                    out.push(W::br(BAIL_LABEL));
                    return Some(true);
                }
                W::Call(callee) => {
                    self.lower_call(callee, &mut stack)?;
                }
                W::Return => {
                    let val = stack.pop()?;
                    if !stack.is_empty() {
                        return None;
                    }
                    let need_br = depth > 0;
                    self.emit_return(val, out, need_br)?;
                    return Some(true);
                }
                W::If { then, r#else } => {
                    let cond = stack.pop()?;
                    self.settle(&mut stack, out)?;
                    let cond_ops = self.to_i32(cond)?;
                    let snap = self.snapshot();
                    let mut then_out = Vec::new();
                    let (then_ret, then_bailed) =
                        match self.lower_list(&then.borrow(), depth + 1, &mut then_out) {
                            Some(ret) => (ret, false),
                            None => {
                                self.restore(snap);
                                then_out.clear();
                                then_out.push(W::br(BAIL_LABEL));
                                (true, true)
                            }
                        };
                    let (else_out, else_ret, else_bailed) = if let Some(other) = r#else {
                        let snap = self.snapshot();
                        let mut arm = Vec::new();
                        match self.lower_list(&other.borrow(), depth + 1, &mut arm) {
                            Some(ret) => (Some(arm), ret, false),
                            None => {
                                self.restore(snap);
                                (Some(vec![W::br(BAIL_LABEL)]), true, true)
                            }
                        }
                    } else {
                        (None, false, false)
                    };
                    if then_bailed && else_bailed {
                        return None;
                    }
                    out.extend(cond_ops);
                    out.push(W::r#if(then_out, else_out));
                    if then_ret && else_ret {
                        return Some(true);
                    }
                }
                W::Block { label, instructions, .. } => {
                    self.settle(&mut stack, out)?;
                    let insns_ref = instructions.borrow();
                    // Recognize a nested spec-inlined `inline_target` block from a
                    // 1-level wrapper: redirect its target-miss and inner-bail exits
                    // to the outer `BAIL_LABEL` and drop its dead fallback calls.
                    if label == DONE_LABEL
                        && let Some(W::Block {
                            label: miss_lbl,
                            instructions: miss_body,
                            ..
                        }) = insns_ref.first()
                        && miss_lbl == crate::call_protocol::INLINE_TARGET_MISS
                    {
                        let miss_ref = miss_body.borrow();
                        if let Some(bail_idx) = miss_ref.iter().position(|w| {
                            matches!(w, W::Block { label: b, .. } if b == BAIL_LABEL)
                        }) && let W::Block {
                            instructions: fast_body,
                            ..
                        } = &miss_ref[bail_idx]
                        {
                            let id = self.nested_id;
                            self.nested_id += 1;
                            let renamed: Name =
                                format!("$fs_inl_{}_{id}_target_checked", self.site_id).into();
                            let prev_done =
                                self.label_map.insert(DONE_LABEL.into(), renamed.clone());
                            let prev_miss = self.label_map.insert(
                                crate::call_protocol::INLINE_TARGET_MISS.into(),
                                BAIL_LABEL.into(),
                            );
                            let prev_bail =
                                self.label_map.insert(BAIL_LABEL.into(), BAIL_LABEL.into());
                            let mut inner = Vec::new();
                            let ok = self
                                .lower_list(&miss_ref[..bail_idx], depth + 1, &mut inner)
                                .and_then(|_| {
                                    self.lower_list(&fast_body.borrow(), depth + 1, &mut inner)
                                });
                            match prev_done {
                                Some(old) => {
                                    self.label_map.insert(DONE_LABEL.into(), old);
                                }
                                None => {
                                    self.label_map.remove(tarnik_ast::NameText::new(DONE_LABEL));
                                }
                            }
                            match prev_miss {
                                Some(old) => {
                                    self.label_map.insert(
                                        crate::call_protocol::INLINE_TARGET_MISS.into(),
                                        old,
                                    );
                                }
                                None => {
                                    self.label_map.remove(tarnik_ast::NameText::new(
                                        crate::call_protocol::INLINE_TARGET_MISS,
                                    ));
                                }
                            }
                            match prev_bail {
                                Some(old) => {
                                    self.label_map.insert(BAIL_LABEL.into(), old);
                                }
                                None => {
                                    self.label_map.remove(tarnik_ast::NameText::new(BAIL_LABEL));
                                }
                            }
                            if ok != Some(true) {
                                return None;
                            }
                            out.push(W::block(renamed, Signature::default(), inner));
                            i += 1;
                            continue;
                        }
                    }
                    let id = self.nested_id;
                    self.nested_id += 1;
                    let renamed: Name = format!(
                        "$fs_inl_{}_{id}_{}",
                        self.site_id,
                        label.trim_start_matches('$')
                    )
                    .into();
                    let prev = self.label_map.insert(label.clone(), renamed.clone());
                    let mut inner = Vec::new();
                    let lowered_block = self.lower_list(&insns_ref, depth + 1, &mut inner);
                    match prev {
                        Some(old) => {
                            self.label_map.insert(label.clone(), old);
                        }
                        None => {
                            self.label_map.remove(label);
                        }
                    }
                    lowered_block?;
                    out.push(W::block(renamed, Signature::default(), inner));
                }
                W::Br(label) => {
                    if !stack.is_empty() {
                        return None;
                    }
                    let renamed = self.label_map.get(label)?.clone();
                    out.push(W::br(renamed));
                    return Some(true);
                }
                W::BrIf(label) => {
                    let cond = stack.pop()?;
                    self.settle(&mut stack, out)?;
                    let renamed = self.label_map.get(label)?.clone();
                    out.extend(self.to_i32(cond)?);
                    out.push(W::br_if(renamed));
                }
                _ => return None,
            }
            i += 1;
        }
        if depth == 0 {
            if stack.len() != 1 {
                return None;
            }
            let val = stack.pop()?;
            self.emit_return(val, out, false)?;
            Some(true)
        } else {
            if !stack.is_empty() {
                return None;
            }
            Some(false)
        }
    }
}

pub(crate) fn try_inline(
    module: &WatModule,
    callee: &WatFunction,
    arguments: &[&[W]],
    split: bool,
    caller_insns: usize,
    grown: usize,
    site_id: usize,
) -> Option<Inlined> {
    try_inline_inner(module, callee, arguments, split, caller_insns, grown, site_id, false)
        .map(|(inl, _)| inl)
}

fn try_inline_inner(
    module: &WatModule,
    callee: &WatFunction,
    arguments: &[&[W]],
    split: bool,
    caller_insns: usize,
    grown: usize,
    site_id: usize,
    prime_reads: bool,
) -> Option<(Inlined, bool)> {
    let xm_caller_ok = prime_reads && caller_insns < LARGE_CALLER_MAX_INSNS;
    if !enabled()
        || (caller_insns >= MAX_CALLER_INSNS && !large_caller(caller_insns) && !xm_caller_ok)
    {
        return None;
    }
    if callee.params.len() != 8 || callee.results != [T::Anyref] || arguments.len() != 8 {
        return None;
    }
    // Only non-construct calls with null metadata.
    if arguments[7] != [W::ref_null_any()] {
        return None;
    }
    let [argc_op] = arguments[6] else {
        return None;
    };
    let argc = argc_op.i32_identity()?;
    let body = callee.body.try_borrow().ok()?;
    let scope_name = callee.params[0].0.as_ref()?;
    let this_name = callee.params[1].0.as_ref()?;
    let arg_names: Vec<&Name> = (2..6).map(|k| callee.params[k].0.as_ref()).collect::<Option<_>>()?;
    let count_name = callee.params[6].0.as_ref()?;
    let meta_name = callee.params[7].0.as_ref()?;

    let mut parsed_args = Vec::with_capacity(4);
    for k in 0..4 {
        parsed_args.push(classify_arg(arguments[2 + k])?);
    }

    let mut start = 0usize;
    let mut prefix = Vec::new();
    let mut locals = ScratchLocals::default();
    let mut vars = HashMap::new();

    // Recognize and lower the sloppy-receiver prologue if present.
    if body.get(start..start + 3).is_some_and(|slice| is_sloppy_receiver_prologue(slice, this_name)) {
        start += 3;
        if arguments[1] == [W::ref_null_any()] {
            vars.insert(this_name.clone(), Var::GlobalThis);
        } else {
            let _ = classify_arg(arguments[1])?;
            locals.this = true;
            prefix.extend(arguments[1].iter().cloned());
            prefix.extend([
                W::local_tee(INL_THIS),
                W::ref_test(T::NullRef),
                W::r#if(
                    vec![W::global_get("$global_this"), W::local_set(INL_THIS)],
                    Some({
                        let mut check = vec![W::local_get(INL_THIS), W::ref_test(T::r#ref("$Object"))];
                        check.extend(bail_if_zero());
                        check
                    }),
                ),
            ]);
            vars.insert(this_name.clone(), Var::LocalAny(INL_THIS.into()));
        }
    } else {
        let this_arg = classify_arg(arguments[1])?;
        vars.insert(this_name.clone(), Var::Arg(this_arg));
    }

    // Recognize and skip the unused/null `new.target` prologue if present.
    let mut new_target_local = None;
    if let Some(target) = body.get(start..start + 3).and_then(|slice| is_new_target_prologue(slice, meta_name)) {
        start += 3;
        new_target_local = Some(target);
    }

    let rest = &body[start..];
    let callee_insns = crate::global_records::instruction_count(rest);
    // Allow raw pre-lowering bodies up to 3x `MAX_CALLEE_INSNS` so 1-level
    // wrappers (carrying dead inner fallback pads) and helpers with cold
    // throwing `else` arms can lower; strict post-lowering `added_insns` and
    // `admits(...)` checks below enforce the caller size budget.
    if callee_insns == 0 || callee_insns > MAX_CALLEE_INSNS * 3 {
        return None;
    }
    let mut writes = HashMap::new();
    if !scan_writes(rest, 0, &mut writes) {
        return None;
    }
    // Reject if any parameter or skipped `$new_target` is mutated in the body.
    if writes.contains_key(scope_name)
        || writes.contains_key(this_name)
        || writes.contains_key(count_name)
        || writes.contains_key(meta_name)
        || arg_names.iter().any(|n| writes.contains_key(*n))
        || new_target_local.as_ref().is_some_and(|n| writes.contains_key(n))
    {
        return None;
    }

    vars.insert(scope_name.clone(), Var::Scope);
    for (name, arg) in arg_names.into_iter().zip(parsed_args) {
        vars.insert(name.clone(), Var::Arg(arg));
    }
    vars.insert(count_name.clone(), Var::Count(argc));
    vars.insert(meta_name.clone(), Var::ConstNull);
    if let Some(target) = new_target_local {
        vars.insert(target, Var::ConstNull);
    }

    let box_number = if module.get_function("fs_box_number").is_some() {
        "$fs_box_number"
    } else {
        "$new_number"
    };
    let mut lowerer = Lowerer {
        module,
        box_number,
        split,
        prime_reads,
        used_xm_read_miss: false,
        site_id,
        vars,
        callee,
        writes,
        locals,
        initialized: BTreeSet::new(),
        init_code: Vec::new(),
        label_map: HashMap::new(),
        dense_reads: 0,
        nested_id: 0,
    };
    let mut lowered = Vec::new();
    let returned = lowerer.lower_list(rest, 0, &mut lowered)?;
    if !returned {
        return None;
    }
    let mut out = prefix;
    out.extend(lowerer.init_code);
    out.extend(lowered);
    // Each cast fragment encodes a block, cast branch, drop and bail.
    let added_insns = crate::global_records::instruction_count(&out) + 3 * lowerer.dense_reads;
    // Cross-module calls (`prime_reads`) lower to `call_indirect` across Wasm
    // instances, which Cranelift can never inline natively; admit tiny leaves
    // across the `MAX_CALLER_INSNS..LARGE_CALLER_MIN_INSNS` gap with a strict
    // 240-instruction per-caller growth cap.
    let xm_fits = prime_reads
        && caller_insns < LARGE_CALLER_MAX_INSNS
        && added_insns <= TINY_CALLEE_INSNS + 32
        && grown + added_insns + FALLBACK_INSNS <= 240;
    let fits = (added_insns <= MAX_CALLEE_INSNS + 24
        && admits(caller_insns, grown, added_insns, TINY_CALLEE_INSNS + 24))
        || xm_fits;
    // In large linked callers prefer the pure primitive exit even when the
    // full body fits. This avoids crossing into the runtime on that path
    // and leaves room for later call sites in the same caller.
    if !fits || module.is_frozen("new_number") {
        // Wide dispatch guards also count against `grown`. Leave a small
        // separate allowance for partial exits after full inlining stops.
        const EXIT_ALLOWANCE: usize = LARGE_CALLER_GROWTH + 128;
        if !split && large_caller(caller_insns) && grown < EXIT_ALLOWANCE
            && added_insns <= MAX_CALLEE_INSNS + 24
            && let Some(exit) = primitive_exits::fast_exit(&out, arguments[2])
            && grown + exit.added_insns + FALLBACK_INSNS <= EXIT_ALLOWANCE
        {
            return Some((exit, false));
        }
        if !fits { return None; }
    }
    if prime_reads && !is_scope_free_lowered(&out) {
        return None;
    }
    let used_xm_read_miss = lowerer.used_xm_read_miss;
    Some((
        Inlined {
            body: out,
            added_insns,
            locals: lowerer.locals,
            check_budget: lowerer.dense_reads != 0,
        },
        used_xm_read_miss,
    ))
}

fn forbidden_xm_symbol(sym: &str) -> bool {
    sym.starts_with("$fs_module_")
        || sym.starts_with("$fs_chain_read_")
        || sym.starts_with("$fs_scope_")
        || sym.starts_with("$fs_lexical_")
        || sym.starts_with("$fs_with_")
        || sym.starts_with("$fs_template_")
        || sym.starts_with("$fs_tier0_")
        || sym.starts_with("$eval")
        || sym.starts_with("$fs_external_")
        || matches!(sym, "$current_function" | "$current_home_object")
}

/// Post-lowering soundness verification: the inlined instructions emitted into
/// the caller unit must contain zero `$Scope` / `$Cell` / `$EntriesArray` reads
/// and zero module-record or lexical-environment helpers.
fn is_scope_free_lowered(list: &[W]) -> bool {
    for w in list {
        match w {
            W::StructGet(ty, field) => {
                if matches!(ty.as_str(), "$Scope" | "$Cell" | "$EntriesArray")
                    || (ty == "$Function" && field == "$scope")
                {
                    return false;
                }
            }
            W::ArrayGet(ty) if ty == "$EntriesArray" => return false,
            W::Call(n) | W::ReturnCall(n) | W::RefFunc(n) | W::GlobalGet(n) | W::GlobalSet(n) => {
                if forbidden_xm_symbol(n.as_str()) {
                    return false;
                }
            }
            W::Identifier(raw) => {
                for tok in raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')')) {
                    if tok == "$Scope"
                        || tok == "$Cell"
                        || tok == "$EntriesArray"
                        || (tok.starts_with('$') && forbidden_xm_symbol(tok))
                    {
                        return false;
                    }
                }
            }
            W::Try { .. } | W::Loop { .. } => return false,
            _ => {}
        }
        let mut ok = true;
        crate::late_cleanup::for_each_list(w, |child| {
            if ok && !is_scope_free_lowered(child) {
                ok = false;
            }
        });
        if !ok {
            return false;
        }
    }
    true
}

/// Pre-lowering filter for standalone translated cross-module `$fs_scalar_body_*`
/// candidates (note: JAWSM always copies `$param_scope` into `$scope` in the
/// scalar prologue even when `$scope` is unused; `Lowerer` + `is_scope_free_lowered`
/// enforce that `$scope` is never read).
fn is_scope_free_xm_body(callee: &WatFunction, is_arrow: bool) -> bool {
    if callee.params.len() != 8 || callee.results != [T::Anyref] {
        return false;
    }
    let Some(this_param) = callee.params[1].0.as_ref() else {
        return false;
    };
    fn check(list: &[W], this_param: &Name, is_arrow: bool) -> bool {
        for w in list {
            match w {
                W::LocalGet(n) | W::LocalSet(n) | W::LocalTee(n) => {
                    if is_arrow && n == this_param {
                        return false;
                    }
                }
                W::StructGet(ty, _) if matches!(ty.as_str(), "$Scope" | "$Cell" | "$EntriesArray") => {
                    return false;
                }
                W::ArrayGet(ty) if ty == "$EntriesArray" => return false,
                W::Call(n) | W::ReturnCall(n) | W::RefFunc(n) | W::GlobalGet(n) | W::GlobalSet(n) => {
                    if forbidden_xm_symbol(n.as_str()) {
                        return false;
                    }
                }
                W::Identifier(raw) => {
                    for tok in raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')')) {
                        if (is_arrow && tok == this_param.as_str())
                            || (tok.starts_with('$') && forbidden_xm_symbol(tok))
                        {
                            return false;
                        }
                    }
                }
                W::Try { .. } | W::Loop { .. } => return false,
                _ => {}
            }
            let mut ok = true;
            crate::late_cleanup::for_each_list(w, |child| {
                if ok && !check(child, this_param, is_arrow) {
                    ok = false;
                }
            });
            if !ok {
                return false;
            }
        }
        true
    }
    callee
        .body
        .try_borrow()
        .is_ok_and(|body| check(&body, this_param, is_arrow))
}

/// Unit-local self-priming compact own-data & watched negative-absence handler
/// for cross-module speculatively inlined property reads.
/// Never executes user JS (accessors, proxies, dictionaries, or prototype
/// hits return `0` in `$fs_xm_read_ok` so the site branches to `$fs_inl_bail`).
fn install_xm_read_miss(module: &mut WatModule) {
    if !module.globals.contains_key(XM_READ_OK) {
        module.globals.insert(
            XM_READ_OK.into(),
            tarnik_ast::Global {
                name: XM_READ_OK.into(),
                ty: T::I32,
                mutable: true,
                init: vec![W::i32_const(0)],
            },
        );
    }
    if module.get_function(&XM_READ_MISS[1..]).is_some() {
        return;
    }
    let mut f = WatFunction::new(&XM_READ_MISS[1..]);
    for (param, ty) in [
        ("$object", T::r#ref("$Object")),
        ("$shape", T::r#ref("$PropertyShape")),
        ("$name", T::I32),
        ("$site", T::I32),
    ] {
        f.add_param(param, &ty);
    }
    f.add_result(T::Anyref);
    for (local, ty) in [
        ("$word", T::I32),
        ("$slot", T::I32),
        ("$proto", T::r#ref("$Object")),
    ] {
        f.add_local_exact(local, ty);
    }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(
        "local.get $name i32.const 0 i32.le_s
         if i32.const 0 global.set $fs_xm_read_ok ref.null any return end
         local.get $shape struct.get $PropertyShape $id i32.const 1 i32.add local.set $word
         local.get $site i32.load local.get $word i32.eq
         if
           i32.const 1 global.set $fs_xm_read_ok
           local.get $object struct.get $PropertyMap $values
           local.get $site i32.load offset=4 array.get $PropertyValuesArray return
         end
         (block $neg_miss
           local.get $site i32.load offset=16 local.tee $slot i32.const 0 i32.le_s br_if $neg_miss
           local.get $slot global.get $fs_watch_epoch i32.ne br_if $neg_miss
           local.get $site i32.load offset=8 local.tee $slot i32.const 0 i32.le_s br_if $neg_miss
           local.get $slot local.get $word i32.ne
           if
             local.get $shape struct.get $PropertyShape $filter
             i64.const 1 local.get $name i32.const -1028477387 i32.mul i32.const 26 i32.shr_u i64.extend_i32_u i64.shl
             i64.and i64.const 0 i64.ne br_if $neg_miss
           end
           local.get $site i32.load offset=12 local.tee $slot i32.const -1 i32.eq
           if
             local.get $object struct.get $Object $own_prototype ref.is_null
             if i32.const 1 global.set $fs_xm_read_ok ref.null any return end
             br $neg_miss
           end
           (block $neg_proto (result (ref $Object))
             local.get $object struct.get $Object $own_prototype
             br_on_cast $neg_proto anyref (ref $Object) drop br $neg_miss)
           struct.get $PropertyMap $identity i32.const 1610612735 i32.and
           local.get $slot i32.const 1073741824 i32.or i32.ne br_if $neg_miss
           i32.const 1 global.set $fs_xm_read_ok ref.null any return)
         local.get $object local.get $name call $fs_compact_slot local.tee $slot i32.const 0 i32.ge_s
         if
           local.get $shape struct.get $PropertyShape $attributes ref.is_null
           if
             local.get $site i32.load offset=24 i32.eqz
             if
               local.get $site local.get $word i32.store offset=24
               local.get $site local.get $slot i32.store offset=28
             else
               local.get $site local.get $word i32.store
               local.get $site local.get $slot i32.store offset=4
             end
             i32.const 1 global.set $fs_xm_read_ok
             local.get $object struct.get $PropertyMap $values
             local.get $slot array.get $PropertyValuesArray return
           end
           i32.const 0 global.set $fs_xm_read_ok ref.null any return
         end",
    )));
    // Keep `$fs_chain_lacks` as an explicit `W::Call` so unit import pruning sees it!
    f.add_instructions(vec![
        W::local_get("$object"),
        W::struct_get("$Object", "$own_prototype"),
        W::local_get("$name"),
        W::call("$fs_chain_lacks"),
        W::r#if(
            vec![
                W::Identifier(crate::allocator::flat_body(
                    "global.get $fs_watch_epoch i32.const 0 i32.gt_s
                     if
                       local.get $object struct.get $Object $own_prototype ref.is_null
                       if
                         local.get $site local.get $word i32.store offset=8
                         local.get $site i32.const -1 i32.store offset=12
                         local.get $site global.get $fs_watch_epoch i32.store offset=16
                       else
                         (block $watch_done
                           (block $pcast (result (ref $Object))
                             local.get $object struct.get $Object $own_prototype
                             br_on_cast $pcast anyref (ref $Object) drop br $watch_done)
                           local.tee $proto struct.get $PropertyMap $identity local.tee $slot
                           i32.const 1073741824 i32.and i32.eqz br_if $watch_done
                           local.get $slot i32.const 536870911 i32.and local.tee $slot i32.eqz br_if $watch_done
                           local.get $site local.get $word i32.store offset=8
                           local.get $site local.get $slot i32.store offset=12
                           local.get $site global.get $fs_watch_epoch i32.store offset=16)
                       end
                     end",
                )),
                W::i32_const(1),
                W::global_set(XM_READ_OK),
                W::ref_null_any(),
                W::Return,
            ],
            None,
        ),
        W::i32_const(0),
        W::global_set(XM_READ_OK),
        W::ref_null_any(),
    ]);
    module.add_function(f);
}

/// Extract creation flags patched onto `init` by `call_protocol::mark_with_feedback`
/// for each temporary `chain::creation` (`[clones..., xm_candidates...]`).
fn creation_flags_in_init(module: &WatModule) -> Vec<i32> {
    let Some(init) = module.get_function("init") else { return Vec::new() };
    let list = init.body.borrow();
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 9 <= list.len() {
        if let Some([
            W::LocalGet(scope),
            code,
            W::RefNull(_),
            W::Call(new),
            W::I32Const(flags),
            W::Call(strict),
            W::I32Const(_),
            W::Call(length),
            W::Drop,
        ]) = list.get(at..at + 9)
            && scope == "$scope"
            && code.i32_identity().is_some()
            && new == "$new_function"
            && strict == "$fs_function_with_strict"
            && length == "$fs_function_with_length"
        {
            out.push(*flags);
            at += 9;
        } else {
            at += 1;
        }
    }
    out
}

/// After `lower_tables_with_feedback` has emitted `$fs_external_code_xm_{slot}`
/// guarded direct-call sites and lowered temporary cross-module candidate bodies
/// to `$fs_scalar_body_{wat}`: verify each candidate is `PLAIN` and 100% scope-free,
/// then inline its fast path inside matching monomorphic (in-loop `inline_target`
/// and out-of-loop `call $guard`) and 2-target polymorphic (`inline_poly2_target`)
/// cross-module direct-call sites, falling through on `$fs_inl_bail` to the
/// existing `call_indirect $fs_scalar_code_table` fast path.
pub(crate) fn inline_cross_module_sites(
    module: &mut WatModule,
    clone_count: usize,
    candidates: &[(CrossModuleInlineSource, String)],
) -> usize {
    if !xm_inline_enabled() || candidates.is_empty() {
        return 0;
    }
    struct ReadyXm {
        scalar_name: String,
        is_arrow: bool,
        needs_budget: bool,
    }
    let init_flags = creation_flags_in_init(module);
    let mut by_global: HashMap<String, ReadyXm> = HashMap::new();
    let mut temp_bodies: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (idx, (cand, wat)) in candidates.iter().enumerate() {
        let bare = wat.trim_start_matches('$');
        let scalar_name = format!("fs_scalar_body_{bare}");
        temp_bodies.insert(scalar_name.clone());
        temp_bodies.insert(format!("fs_numeric_body_{bare}"));
        let flags = init_flags.get(clone_count + idx).copied().unwrap_or(0);
        if flags & crate::call_protocol::PLAIN == 0 {
            continue;
        }
        let Some(callee_fn) = module.get_function(&scalar_name) else { continue };
        let is_arrow = cand.kind == jawsm::lazy::LazyKind::Arrow;
        if !is_scope_free_xm_body(callee_fn, is_arrow) {
            continue;
        }
        let needs_budget = callee_fn
            .locals
            .contains_key(tarnik_ast::NameText::new(crate::call_protocol::LEVEL));
        by_global.insert(
            format!("$fs_external_code_xm_{}", cand.slot),
            ReadyXm { scalar_name, is_arrow, needs_budget },
        );
    }
    if by_global.is_empty() {
        return 0;
    }

    let caller_names: Vec<String> = module
        .own_function_values()
        .map(|f| f.name.to_string())
        .filter(|name| {
            (name.starts_with("fs_scalar_body_") || name.starts_with("fs_numeric_body_"))
                && !temp_bodies.contains(name)
        })
        .collect();

    struct RewriteCtx<'a> {
        module: &'a WatModule,
        by_global: &'a HashMap<String, ReadyXm>,
        caller_insns: usize,
        caller_start: usize,
        site_id: usize,
        locals: ScratchLocals,
        inlined_sites: usize,
        used_xm_read_miss: bool,
    }

    fn parse_xm_direct<'a>(
        module: &WatModule,
        direct: &'a [W],
        expected_global: &str,
        is_arrow: bool,
        callee_arg: &'a [W],
    ) -> Option<(usize, bool, Vec<&'a [W]>)> {
        let head_len = if matches!(
            direct.get(..4),
            Some([W::GlobalGet(g0), W::I64Const(1), W::I64Add, W::GlobalSet(g1)])
                if g0 == "$fs_feedback_hits" && g1 == "$fs_feedback_hits"
        ) {
            4
        } else {
            0
        };
        let (tail_len, split) = match direct {
            [.., W::GlobalGet(g), W::CallIndirect { table, .. }, W::LocalSet(res)]
                if g == expected_global && table == "$fs_scalar_code_table" && res == DIRECT_RESULT =>
            {
                (3, false)
            }
            [.., W::GlobalGet(g), W::CallIndirect { table, .. }, W::Call(_), W::LocalSet(res), W::LocalSet(num)]
                if g == expected_global
                    && table == "$fs_scalar_code_table"
                    && res == DIRECT_RESULT
                    && num == DIRECT_NUMBER =>
            {
                (5, true)
            }
            _ => return None,
        };
        if direct.len() < head_len + tail_len {
            return None;
        }
        let operand_region = &direct[head_len..direct.len() - tail_len];
        let slices = crate::call_protocol::operand_slices(module, operand_region, 8)?;
        if slices[0] != [W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$scope")] {
            return None;
        }
        const NULL_ANY: [W; 1] = [W::RefNull(T::Anyref)];
        let this_slice = if is_arrow
            && slices[1] == [W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$this")]
        {
            &NULL_ANY[..]
        } else {
            slices[1]
        };
        let args = vec![
            callee_arg,
            this_slice,
            slices[2],
            slices[3],
            slices[4],
            slices[5],
            slices[6],
            slices[7],
        ];
        Some((head_len, split, args))
    }

    fn rewrite_list(list: &mut Vec<W>, in_loop: bool, ctx: &mut RewriteCtx<'_>) {
        let dummy_callee = [W::local_get(DIRECT_CALLEE)];
        let mut at = 0usize;
        while at < list.len() {
            // 1. Match out-of-loop monomorphic guarded cross-module direct call
            //    (regardless of `<arguments[0]>` expression preceding `global.get`):
            //    `global.get $fs_external_code_xm_k; call $guard;
            //     local.tee $fs_direct_callee; ref.test nullref; if generic else direct`
            let mono_call_match = if at + 5 <= list.len() {
                match &list[at..at + 5] {
                    [
                        W::GlobalGet(xm_global),
                        W::Call(guard),
                        W::LocalTee(dc),
                        W::RefTest(T::NullRef),
                        W::If { r#else: Some(direct_rc), .. },
                    ] if dc == DIRECT_CALLEE
                        && matches!(
                            guard.as_str(),
                            "$fs_direct_target"
                                | "$fs_local_direct_target"
                                | "$fs_local_direct_agnostic_target"
                                | "$fs_local_method_target"
                                | "$fs_local_method_agnostic_target"
                        ) =>
                    {
                        ctx.by_global.get(xm_global.as_str()).and_then(|ready| {
                            if ctx.caller_insns >= LARGE_CALLER_MAX_INSNS {
                                return None;
                            }
                            let callee_fn = ctx.module.get_function(&ready.scalar_name)?;
                            let direct_borrow = direct_rc.borrow();
                            let (head_len, split, args) = parse_xm_direct(
                                ctx.module,
                                &direct_borrow,
                                xm_global.as_str(),
                                ready.is_arrow,
                                &dummy_callee,
                            )?;
                            let grown = ctx.caller_insns.saturating_sub(ctx.caller_start);
                            let (inlined, used_miss) = try_inline_inner(
                                ctx.module,
                                callee_fn,
                                &args,
                                split,
                                ctx.caller_insns,
                                grown,
                                ctx.site_id,
                                true,
                            )?;
                            let check_budget = inlined.check_budget || ready.needs_budget;
                            let mut fast = Vec::new();
                            if check_budget {
                                fast.extend([
                                    W::global_get("$fs_call_budget"),
                                    W::i32_const(0),
                                    W::I32LeS,
                                    W::br_if(BAIL_LABEL),
                                ]);
                            }
                            fast.extend(inlined.body);
                            fast.push(W::br(DONE_LABEL));
                            let mut done_body = vec![W::block(BAIL_LABEL, Signature::default(), fast)];
                            done_body.extend_from_slice(&direct_borrow[head_len..]);
                            let mut new_direct = direct_borrow[..head_len].to_vec();
                            new_direct.push(W::block(DONE_LABEL, Signature::default(), done_body));
                            Some((new_direct, inlined.added_insns, inlined.locals, used_miss))
                        })
                    }
                    _ => None,
                }
            } else {
                None
            };
            if let Some((new_direct, added_insns, locals, used_miss)) = mono_call_match {
                if let W::If { r#else: Some(direct_rc), .. } = &list[at + 4] {
                    *direct_rc.borrow_mut() = new_direct;
                }
                ctx.caller_insns += added_insns + FALLBACK_INSNS;
                ctx.locals.merge(locals);
                ctx.site_id += 1;
                ctx.inlined_sites += 1;
                ctx.used_xm_read_miss |= used_miss;
                at += 5;
                continue;
            }

            // 2. Match inlined-guard blocks `(block $fs_target_checked (block $fs_other_target ...))`:
            //    - Shape A: monomorphic `inline_target` checking `$Function.$func ^ $fs_external_code_xm_k`
            //    - Shape C: 2-target polymorphic `inline_poly2_target` comparing `$fs_poly_code == $fs_external_code_xm_k`
            if let W::Block { label, instructions, .. } = &list[at]
                && label == DONE_LABEL
            {
                let mut outer = instructions.borrow_mut();
                if let Some(W::Block { label: miss_lbl, instructions: inner_rc, .. }) = outer.first_mut()
                    && miss_lbl == crate::call_protocol::INLINE_TARGET_MISS
                {
                    let mut inner = inner_rc.borrow_mut();
                    let is_poly2 = inner.iter().any(|w| matches!(w, W::LocalGet(l) if l == "$fs_poly_code"));
                    if !is_poly2 {
                        let mono_inline_match = (|| -> Option<(Vec<W>, usize, ScratchLocals, bool)> {
                            if ctx.caller_insns >= LARGE_CALLER_MAX_INSNS {
                                return None;
                            }
                            let (W::Br(done), body_without_br) = inner.split_last()? else {
                                return None;
                            };
                            if done != DONE_LABEL {
                                return None;
                            }
                            let (xor_pos, xm_global, ready) = body_without_br
                                .windows(4)
                                .enumerate()
                                .find_map(|(pos, win)| match win {
                                    [
                                        W::LocalTee(dc),
                                        W::StructGet(s_ty, s_field),
                                        W::GlobalGet(xm_g),
                                        W::I32Xor,
                                    ] if dc == DIRECT_CALLEE
                                        && s_ty == "$Function"
                                        && s_field == "$func" =>
                                    {
                                        ctx.by_global
                                            .get(xm_g.as_str())
                                            .map(|r| (pos, xm_g.as_str(), r))
                                    }
                                    _ => None,
                                })?;
                            let rel_br = body_without_br[xor_pos + 4..]
                                .iter()
                                .position(|w| {
                                    matches!(w, W::BrIf(l) if l == crate::call_protocol::INLINE_TARGET_MISS)
                                })?;
                            let mut guard_end = xor_pos + 4 + rel_br + 1;
                            let already_has_budget = matches!(
                                body_without_br.get(guard_end..guard_end + 4),
                                Some([W::GlobalGet(b), W::I32Const(0), W::I32LeS, W::BrIf(l)])
                                    if b == "$fs_call_budget" && l == crate::call_protocol::INLINE_TARGET_MISS
                            );
                            if already_has_budget {
                                guard_end += 4;
                            }
                            let direct_part = &body_without_br[guard_end..];
                            let callee_fn = ctx.module.get_function(&ready.scalar_name)?;
                            let (head_len, split, args) = parse_xm_direct(
                                ctx.module,
                                direct_part,
                                xm_global,
                                ready.is_arrow,
                                &dummy_callee,
                            )?;
                            let grown = ctx.caller_insns.saturating_sub(ctx.caller_start);
                            let (inlined, used_miss) = try_inline_inner(
                                ctx.module,
                                callee_fn,
                                &args,
                                split,
                                ctx.caller_insns,
                                grown,
                                ctx.site_id,
                                true,
                            )?;
                            let check_budget = (inlined.check_budget || ready.needs_budget) && !already_has_budget;
                            let mut fast = Vec::new();
                            if check_budget {
                                fast.extend([
                                    W::global_get("$fs_call_budget"),
                                    W::i32_const(0),
                                    W::I32LeS,
                                    W::br_if(BAIL_LABEL),
                                ]);
                            }
                            fast.extend(inlined.body);
                            fast.push(W::br(DONE_LABEL));
                            let mut new_inner = body_without_br[..guard_end].to_vec();
                            new_inner.extend_from_slice(&direct_part[..head_len]);
                            new_inner.push(W::block(BAIL_LABEL, Signature::default(), fast));
                            new_inner.extend_from_slice(&direct_part[head_len..]);
                            new_inner.push(W::br(DONE_LABEL));
                            Some((new_inner, inlined.added_insns, inlined.locals, used_miss))
                        })();
                        if let Some((new_inner, added_insns, locals, used_miss)) = mono_inline_match {
                            *inner = new_inner;
                            ctx.caller_insns += added_insns + FALLBACK_INSNS;
                            ctx.locals.merge(locals);
                            ctx.site_id += 1;
                            ctx.inlined_sites += 1;
                            ctx.used_xm_read_miss |= used_miss;
                            at += 1;
                            continue;
                        }
                    } else {
                        let mut j = 0usize;
                        while j + 4 <= inner.len() {
                            let poly_match = match &inner[j..j + 4] {
                                [
                                    W::LocalGet(poly_code),
                                    W::GlobalGet(xm_global),
                                    W::I32Eq,
                                    W::If { then: arm_rc, r#else: None },
                                ] if poly_code == "$fs_poly_code" => {
                                    ctx.by_global.get(xm_global.as_str()).and_then(|ready| {
                                        let callee_fn = ctx.module.get_function(&ready.scalar_name)?;
                                        let arm = arm_rc.borrow();
                                        let (W::Br(done), body_without_br) = arm.split_last()? else {
                                            return None;
                                        };
                                        if done != DONE_LABEL {
                                            return None;
                                        }
                                        // Optional non-shared strictness check (7..9 insns ending in `br_if $fs_other_target`)
                                        let strict_end = body_without_br
                                            .iter()
                                            .position(|w| matches!(w, W::BrIf(l) if l == crate::call_protocol::INLINE_TARGET_MISS))
                                            .map_or(0, |p| p + 1);
                                        let direct_part = &body_without_br[strict_end..];
                                        let (head_len, split, args) = parse_xm_direct(
                                            ctx.module,
                                            direct_part,
                                            xm_global.as_str(),
                                            ready.is_arrow,
                                            &dummy_callee,
                                        )?;
                                        let grown = ctx.caller_insns.saturating_sub(ctx.caller_start);
                                        let (inlined, used_miss) = try_inline_inner(
                                            ctx.module,
                                            callee_fn,
                                            &args,
                                            split,
                                            ctx.caller_insns,
                                            grown,
                                            ctx.site_id,
                                            true,
                                        )?;
                                        let check_budget = inlined.check_budget || ready.needs_budget;
                                        let mut new_arm = body_without_br[..strict_end].to_vec();
                                        new_arm.extend_from_slice(&direct_part[..head_len]);
                                        let mut fast = Vec::new();
                                        if check_budget {
                                            fast.extend([
                                                W::global_get("$fs_call_budget"),
                                                W::i32_const(0),
                                                W::I32LeS,
                                                W::br_if(BAIL_LABEL),
                                            ]);
                                        }
                                        fast.extend(inlined.body);
                                        fast.push(W::br(DONE_LABEL));
                                        new_arm.push(W::block(BAIL_LABEL, Signature::default(), fast));
                                        new_arm.extend_from_slice(&direct_part[head_len..]);
                                        new_arm.push(W::br(DONE_LABEL));
                                        Some((new_arm, inlined.added_insns, inlined.locals, used_miss))
                                    })
                                }
                                _ => None,
                            };
                            if let Some((new_arm, added_insns, locals, used_miss)) = poly_match {
                                if let W::If { then: arm_rc, .. } = &inner[j + 3] {
                                    *arm_rc.borrow_mut() = new_arm;
                                }
                                ctx.caller_insns += added_insns + FALLBACK_INSNS;
                                ctx.locals.merge(locals);
                                ctx.site_id += 1;
                                ctx.inlined_sites += 1;
                                ctx.used_xm_read_miss |= used_miss;
                                j += 4;
                                continue;
                            }
                            j += 1;
                        }
                    }
                }
            }

            let nested_loop = in_loop || matches!(&list[at], W::Loop { .. });
            match &list[at] {
                W::Block { label, .. } if label == DONE_LABEL => {}
                W::Try { try_block, .. } => {
                    rewrite_list(&mut try_block.borrow_mut(), in_loop, ctx);
                }
                other => {
                    crate::late_cleanup::for_each_list(other, |child| {
                        rewrite_list(child, nested_loop, ctx);
                    });
                }
            }
            at += 1;
        }
    }

    let mut total_inlined = 0usize;
    let mut any_xm_read_miss = false;
    for caller_name in caller_names {
        let Some(caller_fn) = module.get_function(&caller_name) else { continue };
        let start_insns = crate::global_records::instruction_count(&caller_fn.body.borrow());
        // Preserve already-used `$fs_inl_*` site numbering so labels never collide with same-module inlines.
        let mut body_clone = tarnik_ast::deep_clone_instructions(&caller_fn.body.borrow());
        let mut ctx = RewriteCtx {
            module,
            by_global: &by_global,
            caller_insns: start_insns,
            caller_start: start_insns,
            site_id: 10_000,
            locals: ScratchLocals::default(),
            inlined_sites: 0,
            used_xm_read_miss: false,
        };
        rewrite_list(&mut body_clone, false, &mut ctx);
        if ctx.inlined_sites != 0 {
            let locals = ctx.locals;
            let sites = ctx.inlined_sites;
            let used_miss = ctx.used_xm_read_miss;
            let caller_mut = module.get_function_mut(&caller_name).unwrap();
            caller_mut.set_body(body_clone);
            locals.install(caller_mut);
            total_inlined += sites;
            any_xm_read_miss |= used_miss;
        }
    }
    if any_xm_read_miss {
        install_xm_read_miss(module);
    }
    if total_inlined != 0 && std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!(
            "offscript-xm-inline: {}",
            serde_json::json!({
                "candidates": candidates.len(),
                "pure_candidates": by_global.len(),
                "inlined_sites": total_inlined,
                "read_miss_helper": any_xm_read_miss,
            })
        );
    }
    total_inlined
}

#[cfg(test)]
mod tests {
    fn function_wat(wat: &str, prefix: &str) -> String {
        let pos = wat.find(&format!("(func {prefix}")).unwrap_or_else(|| panic!("missing {prefix}"));
        let end = wat[pos + 1..].find("\n  (").map_or(wat.len(), |i| pos + 1 + i);
        wat[pos..end].to_owned()
    }

    #[test]
    fn primitive_arguments_keep_checks_and_skip_boxing_across_calls() {
        use super::{SVal, W, primitive_test};
        let checked = vec![W::br_if(super::BAIL_LABEL), W::local_get("$number")];
        let value = SVal::Num(checked.clone());
        let Some(code) = primitive_test(value, "$fs_typeof_is", Some(3)).ok() else { panic!() };
        assert_eq!(&code[..2], checked.as_slice());
        assert_eq!(&code[2..], &[W::Drop, W::I32Const(1)]);
        let arg = SVal::Any(vec![W::global_get("$fs_constant_string_ascii_90")]);
        assert_eq!(primitive_test(arg, "$is_string", None).ok().unwrap().last(), Some(&W::I32Const(1)));
        let unknown = SVal::Any(vec![W::local_get("$x")]);
        assert!(primitive_test(unknown, "$is_string", None).is_err());
        assert!(primitive_test(SVal::Bool(vec![W::I32Const(0)]), "$fs_is_immediate", Some(1)).is_err());
    }

    #[test]
    fn non_leaf_object_literal_and_string_helpers_inline_under_guard() {
        let source = r#"
            function makeTag(k, v) { return { key: "k:" + k, val: v + 1 }; }
            function isMatch(o) { return o.key === "k:3"; }
            function runNonLeaf(n) {
                let hits = 0;
                for (let i = 0; i < n; i++) {
                    const t = makeTag(i, i * 2);
                    if (isMatch(t)) hits += t.val;
                }
                return hits;
            }
            print(runNonLeaf(6));
        "#;
        let artifact = crate::compile_javascript(source).unwrap();
        assert_eq!(crate::execute_javascript(&artifact.wasm).unwrap(), "7\n");
        let wat = wasmprinter::print_bytes(&artifact.wasm).unwrap();
        let caller = function_wat(&wat, "$fs_scalar_body_runNonLeaf");
        assert!(
            caller.contains("$fs_string_concat") && caller.contains("$fs_equal_literal"),
            "runNonLeaf should inline makeTag and isMatch helpers:\n{caller}"
        );
    }

    #[test]
    fn small_numeric_and_branching_leaves_inline_unboxed() {
        let source = r#"
            function leafAdd(a, b) { return a + b; }
            function clamp(x, lo, hi) { return x < lo ? lo : x > hi ? hi : x; }
            function getX(o) { return o.x; }
            function runAdd(n) { let s = 0; for (let i = 0; i < n; i++) s += leafAdd(i, 1); return s; }
            function runClamp(n) { let s = 0; for (let i = 0; i < n; i++) s += clamp(i & 31, 5, 25); return s; }
            function runProp(arr, n) { let s = 0; for (let i = 0; i < n; i++) s += getX(arr[i & 3]); return s; }
            runAdd(5); runClamp(5); runProp([{x:1},{x:2},{x:3},{x:4}], 5);
        "#;
        let artifact = crate::compile_javascript(source).unwrap();
        let wat = wasmprinter::print_bytes(&artifact.wasm).unwrap();
        let add_caller = function_wat(&wat, "$fs_scalar_body_runAdd");
        assert!(add_caller.contains("f64.add"), "leafAdd should inline f64.add:\n{add_caller}");
        assert!(add_caller.contains("call $fs_scalar_body_leafAdd"), "leafAdd bailout must call the proven scalar body:\n{add_caller}");

        let clamp_caller = function_wat(&wat, "$fs_scalar_body_runClamp");
        assert!(clamp_caller.contains("f64.lt") && clamp_caller.contains("f64.gt"), "clamp should inline f64.lt/gt:\n{clamp_caller}");

        let prop_caller = function_wat(&wat, "$fs_scalar_body_runProp");
        assert!(prop_caller.contains("$PropertyShape") || prop_caller.contains("array.get $PropertyValuesArray"), "getX should inline compact property read:\n{prop_caller}");
    }

    #[test]
    fn large_caller_respects_wasmtime_inlining_budget_gate() {
        // Generate a caller well above MAX_CALLER_INSNS calling a tiny leaf.
        let mut body = String::from("function tiny(x) { return x + 1; }\nfunction huge(n) { let s = 0; for (let i = 0; i < n; i++) {");
        for k in 0..80 {
            body.push_str(&format!(" s += (i + {k}) * 2;"));
        }
        body.push_str(" s += tiny(i); } return s; }\nhuge(2);");
        let artifact = crate::compile_javascript(&body).unwrap();
        let wat = wasmprinter::print_bytes(&artifact.wasm).unwrap();
        let huge_caller = function_wat(&wat, "$fs_scalar_body_huge");
        // Must fall back to the direct call rather than inlining past MAX_CALLER_INSNS.
        assert!(huge_caller.contains("call $fs_scalar_body_tiny"), "huge caller must keep direct call:\n{huge_caller}");
        assert!(!huge_caller.contains("$fs_inl_"), "huge caller must not install inlined scratch locals:\n{huge_caller}");
    }
}
