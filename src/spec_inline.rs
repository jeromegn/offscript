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
const INL_F: [&str; 16] = [
    "$fs_inl_f0", "$fs_inl_f1", "$fs_inl_f2", "$fs_inl_f3",
    "$fs_inl_f4", "$fs_inl_f5", "$fs_inl_f6", "$fs_inl_f7",
    "$fs_inl_f8", "$fs_inl_f9", "$fs_inl_f10", "$fs_inl_f11",
    "$fs_inl_f12", "$fs_inl_f13", "$fs_inl_f14", "$fs_inl_f15",
];
const INL_R: [&str; 24] = [
    "$fs_inl_r0", "$fs_inl_r1", "$fs_inl_r2", "$fs_inl_r3", "$fs_inl_r4", "$fs_inl_r5",
    "$fs_inl_r6", "$fs_inl_r7", "$fs_inl_r8", "$fs_inl_r9", "$fs_inl_r10", "$fs_inl_r11",
    "$fs_inl_r12", "$fs_inl_r13", "$fs_inl_r14", "$fs_inl_r15", "$fs_inl_r16", "$fs_inl_r17",
    "$fs_inl_r18", "$fs_inl_r19", "$fs_inl_r20", "$fs_inl_r21", "$fs_inl_r22", "$fs_inl_r23",
];
const INL_I: [&str; 16] = [
    "$fs_inl_i0", "$fs_inl_i1", "$fs_inl_i2", "$fs_inl_i3",
    "$fs_inl_i4", "$fs_inl_i5", "$fs_inl_i6", "$fs_inl_i7",
    "$fs_inl_i8", "$fs_inl_i9", "$fs_inl_i10", "$fs_inl_i11",
    "$fs_inl_i12", "$fs_inl_i13", "$fs_inl_i14", "$fs_inl_i15",
];

const TYPED_REF_POOLS: [(&str, [&str; 4]); 18] = [
    ("$Scope", ["$fs_inl_tscope0", "$fs_inl_tscope1", "$fs_inl_tscope2", "$fs_inl_tscope3"]),
    ("$Object", ["$fs_inl_tobj0", "$fs_inl_tobj1", "$fs_inl_tobj2", "$fs_inl_tobj3"]),
    ("$Array", ["$fs_inl_tarr0", "$fs_inl_tarr1", "$fs_inl_tarr2", "$fs_inl_tarr3"]),
    ("$Function", ["$fs_inl_tfn0", "$fs_inl_tfn1", "$fs_inl_tfn2", "$fs_inl_tfn3"]),
    ("$Cell", ["$fs_inl_tcell0", "$fs_inl_tcell1", "$fs_inl_tcell2", "$fs_inl_tcell3"]),
    ("$EntriesArray", ["$fs_inl_tents0", "$fs_inl_tents1", "$fs_inl_tents2", "$fs_inl_tents3"]),
    ("$PropertyValuesArray", ["$fs_inl_tpvals0", "$fs_inl_tpvals1", "$fs_inl_tpvals2", "$fs_inl_tpvals3"]),
    ("$PropertyShape", ["$fs_inl_tshape0", "$fs_inl_tshape1", "$fs_inl_tshape2", "$fs_inl_tshape3"]),
    ("$AnyrefArray", ["$fs_inl_tanyarr0", "$fs_inl_tanyarr1", "$fs_inl_tanyarr2", "$fs_inl_tanyarr3"]),
    ("$Number", ["$fs_inl_tnum0", "$fs_inl_tnum1", "$fs_inl_tnum2", "$fs_inl_tnum3"]),
    ("$String", ["$fs_inl_tstr0", "$fs_inl_tstr1", "$fs_inl_tstr2", "$fs_inl_tstr3"]),
    ("$PropertyMap", ["$fs_inl_tpmap0", "$fs_inl_tpmap1", "$fs_inl_tpmap2", "$fs_inl_tpmap3"]),
    ("$Property", ["$fs_inl_tprop0", "$fs_inl_tprop1", "$fs_inl_tprop2", "$fs_inl_tprop3"]),
    ("$PropertyEntriesArray", ["$fs_inl_tpents0", "$fs_inl_tpents1", "$fs_inl_tpents2", "$fs_inl_tpents3"]),
    ("$I32Array", ["$fs_inl_ti32arr0", "$fs_inl_ti32arr1", "$fs_inl_ti32arr2", "$fs_inl_ti32arr3"]),
    ("$F64Array", ["$fs_inl_tf64arr0", "$fs_inl_tf64arr1", "$fs_inl_tf64arr2", "$fs_inl_tf64arr3"]),
    ("$FunctionMetadata", ["$fs_inl_tfmeta0", "$fs_inl_tfmeta1", "$fs_inl_tfmeta2", "$fs_inl_tfmeta3"]),
    ("$Symbol", ["$fs_inl_tsym0", "$fs_inl_tsym1", "$fs_inl_tsym2", "$fs_inl_tsym3"]),
];

pub(crate) fn enabled() -> bool {
    std::env::var_os("OFFSCRIPT_SPEC_INLINE").as_deref() != Some(std::ffi::OsStr::new("0"))
}

pub(crate) fn committed_inline_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        enabled()
            && std::env::var_os("OFFSCRIPT_COMMITTED_INLINE").as_deref()
                != Some(std::ffi::OsStr::new("0"))
    })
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
    pub typed_refs: [u8; 18],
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
        for (dst, src) in self.typed_refs.iter_mut().zip(other.typed_refs) {
            *dst = (*dst).max(src);
        }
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
        for (pool_idx, &count) in self.typed_refs.iter().enumerate() {
            let (ty_name, names) = &TYPED_REF_POOLS[pool_idx];
            for i in 0..usize::from(count) {
                function.add_local_exact(names[i], T::ref_null(*ty_name));
            }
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
    caller_insns: usize,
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
            "$fs_pair_local_box" | "$fs_local_fs_pair_local_box" => {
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
        // `$fs_unboxed_<op>_<mask>` (and localized `$fs_local_fs_unboxed_<op>_<mask>`) from numeric_locals.rs.
        if (self.caller_insns < MAX_CALLER_INSNS || self.prime_reads)
            && let Some(rest) = name
                .strip_prefix("$fs_unboxed_")
                .or_else(|| name.strip_prefix("$fs_local_fs_unboxed_"))
            && !rest.starts_with("fs_bit_")
            && let Some((op_name, mask_str)) = rest.rsplit_once('_')
            && !mask_str.is_empty()
            && mask_str.bytes().all(|b| b.is_ascii_digit())
        {
            let bin_num = match op_name {
                "add" => Some(W::F64Add),
                "sub" => Some(W::F64Sub),
                "mul" => Some(W::F64Mul),
                "div" => Some(W::F64Div),
                _ => None,
            };
            if let Some(op) = bin_num {
                let b = stack.pop()?;
                let a = stack.pop()?;
                let mut code = self.to_num(a)?;
                code.extend(self.to_num(b)?);
                code.push(op);
                stack.push(SVal::Num(code));
                return Some(());
            }
            let bin_cmp = match op_name {
                "less_than" => Some(W::F64Lt),
                "less_than_or_equal" => Some(W::F64Le),
                "greater_than" => Some(W::F64Gt),
                "greater_than_or_equal" => Some(W::F64Ge),
                _ => None,
            };
            if let Some(op) = bin_cmp {
                let b = stack.pop()?;
                let a = stack.pop()?;
                let mut code = self.to_num(a)?;
                code.extend(self.to_num(b)?);
                code.push(op);
                stack.push(SVal::Bool(code));
                return Some(());
            }
            if matches!(op_name, "increment_number" | "decrement_number" | "unary_minus") {
                let a = stack.pop()?;
                let mut code = self.to_num(a)?;
                match op_name {
                    "increment_number" => code.extend([W::F64Const(1.0), W::F64Add]),
                    "decrement_number" => code.extend([W::F64Const(1.0), W::F64Sub]),
                    "unary_minus" => code.push(W::F64Neg),
                    _ => unreachable!(),
                }
                stack.push(SVal::Num(code));
                return Some(());
            }
        }
        // `$fs_pair_<op>_<r0><r1>_<value|split>` (and unary `increment_number` / `decrement_number`) from addition_pairs.rs.
        // Linked units localize these helpers before we see their bodies.
        // Their numeric result and the slow-path guards are identical.
        if let Some(rest) = name
            .strip_prefix("$fs_pair_")
            .or_else(|| name.strip_prefix("$fs_local_fs_pair_"))
        {
            let (body, is_split) = if let Some(b) = rest.strip_suffix("_split") {
                (b, true)
            } else if let Some(b) = rest.strip_suffix("_value") {
                (b, false)
            } else {
                return None;
            };
            let (op_name, reprs) = body.rsplit_once('_')?;
            if matches!(op_name, "increment_number" | "decrement_number") && reprs.len() == 1 {
                let r0 = reprs.chars().next()?;
                let mut code = self.pop_pair_operand(stack, r0)?;
                code.extend([
                    W::F64Const(1.0),
                    if op_name == "increment_number" {
                        W::F64Add
                    } else {
                        W::F64Sub
                    },
                ]);
                stack.push(SVal::Num(code));
                if is_split {
                    stack.push(SVal::PairNull);
                }
                return Some(());
            }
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
    try_inline_mode(module, callee, arguments, split, caller_insns, grown, site_id, true)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn try_inline_mode(
    module: &WatModule,
    callee: &WatFunction,
    arguments: &[&[W]],
    split: bool,
    caller_insns: usize,
    grown: usize,
    site_id: usize,
    allow_committed: bool,
) -> Option<Inlined> {
    if allow_committed {
        try_inline_inner(module, callee, arguments, split, caller_insns, grown, site_id, false)
            .map(|(inl, _)| inl)
    } else {
        try_inline_speculative(module, callee, arguments, split, caller_insns, grown, site_id, false)
            .map(|(inl, _)| inl)
    }
}

thread_local! {
    static EXCLUDED_COMMITTED_CALLEES: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

pub(crate) fn with_excluded_committed_callees<R>(
    excluded: &std::collections::HashSet<String>,
    f: impl FnOnce() -> R,
) -> R {
    struct ClearOnDrop;
    impl Drop for ClearOnDrop {
        fn drop(&mut self) {
            EXCLUDED_COMMITTED_CALLEES.with(|cell| cell.borrow_mut().clear());
        }
    }
    if excluded.is_empty() {
        return f();
    }
    EXCLUDED_COMMITTED_CALLEES.with(|cell| {
        let mut set = cell.borrow_mut();
        set.clear();
        set.extend(excluded.iter().cloned());
    });
    let _guard = ClearOnDrop;
    f()
}

fn is_excluded_committed_callee(name: &str) -> bool {
    let bare = name.trim_start_matches('$');
    EXCLUDED_COMMITTED_CALLEES.with(|cell| cell.borrow().contains(bare))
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
    if let Some(res) = try_inline_speculative(
        module,
        callee,
        arguments,
        split,
        caller_insns,
        grown,
        site_id,
        prime_reads,
    ) {
        return Some(res);
    }
    if committed_inline_enabled()
        && !split
        && (prime_reads || !is_excluded_committed_callee(callee.name.as_str()))
    {
        return try_inline_committed(
            module,
            callee,
            arguments,
            None,
            caller_insns,
            grown,
            site_id,
            prime_reads,
            0,
            false,
        )
        .map(|inl| (inl, false));
    }
    None
}

fn try_inline_speculative(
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
        caller_insns,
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
                            let mut fast = inlined.body;
                            fast.push(W::br(DONE_LABEL));
                            let mut done_body = vec![W::block(BAIL_LABEL, Signature::default(), fast)];
                            done_body.extend_from_slice(&direct_borrow[head_len..]);
                            let mut new_direct = direct_borrow[..head_len].to_vec();
                            new_direct.push(W::block(DONE_LABEL, Signature::default(), done_body));
                            Some((
                                new_direct,
                                check_budget,
                                inlined.added_insns,
                                inlined.locals,
                                used_miss,
                            ))
                        })
                    }
                    _ => None,
                }
            } else {
                None
            };
            if let Some((new_direct, check_budget, added_insns, locals, used_miss)) = mono_call_match
            {
                if let W::If { r#else: Some(direct_rc), .. } = &list[at + 4] {
                    *direct_rc.borrow_mut() = new_direct;
                }
                let mut step = 5;
                if check_budget {
                    list.splice(
                        at + 4..at + 4,
                        [
                            W::global_get("$fs_call_budget"),
                            W::i32_const(0),
                            W::I32LeS,
                            W::I32Or,
                        ],
                    );
                    step += 4;
                }
                ctx.caller_insns += added_insns + FALLBACK_INSNS;
                ctx.locals.merge(locals);
                ctx.site_id += 1;
                ctx.inlined_sites += 1;
                ctx.used_xm_read_miss |= used_miss;
                at += step;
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

const MAX_COMMITTED_OUT_OF_LOOP_INSNS: usize = 72;
const MAX_COMMITTED_IN_LOOP_INSNS: usize = 168;
const TINY_COMMITTED_CALLEE_INSNS: usize = 48;
const NON_LOOP_COMMITTED_CALLER_INSNS: usize = 440;
const MAX_COMMITTED_OUT_OF_LOOP_GROWTH: usize = 140;
const MAX_COMMITTED_IN_LOOP_GROWTH: usize = 260;

fn committed_pure_arg(operand: &[W], module: &WatModule) -> bool {
    if classify_arg(operand).is_some() {
        return true;
    }
    match operand {
        [W::LocalGet(dc), W::StructGet(ty, fld)]
            if dc == DIRECT_CALLEE
                && ty == "$Function"
                && (fld == "$this" || fld == "$scope") =>
        {
            true
        }
        [W::LocalGet(l)] => !l.starts_with("$fs_inl_") && l != DIRECT_RESULT && l != DIRECT_NUMBER,
        [W::GlobalGet(g)] => {
            g.starts_with("$fs_constant_")
                || matches!(g.as_str(), "$global_this" | "$global_scope" | "$global_null" | "$global_undefined")
                || module.globals.get(g.as_str()).is_some_and(|glob| !glob.mutable)
        }
        [prefix @ .., W::Call(box_fn)]
            if !prefix.is_empty() && (box_fn == "$fs_box_number" || box_fn == "$new_number") =>
        {
            prefix.iter().all(|w| match w {
                W::LocalGet(l) => {
                    !l.starts_with("$fs_inl_") && l != DIRECT_RESULT && l != DIRECT_NUMBER
                }
                W::F64Const(_)
                | W::I32Const(_)
                | W::F64ConvertI32S
                | W::F64ConvertI32U
                | W::F64Add
                | W::F64Sub
                | W::F64Mul
                | W::F64Div
                | W::F64Neg => true,
                _ => false,
            })
        }
        _ => false,
    }
}

fn committed_duplicable_arg(operand: &[W], module: &WatModule) -> bool {
    match operand {
        [W::RefNull(_) | W::I32Const(_) | W::F64Const(_)] => true,
        [W::I32Const(_), W::RefI31] => true,
        [W::LocalGet(l)] => is_immutable_caller_local(l),
        [W::GlobalGet(g)] => {
            g.starts_with("$fs_constant_")
                || matches!(g.as_str(), "$global_this" | "$global_scope")
                || module.globals.get(g.as_str()).is_some_and(|glob| !glob.mutable)
        }
        _ => false,
    }
}

fn is_generic_js_dispatcher(name: &str) -> bool {
    let bare = name.trim_start_matches('$');
    bare == "call_function"
        || bare.starts_with("fs_call_scalar")
        || bare.starts_with("fs_call_wide")
        || bare.starts_with("fs_call_explicit")
        || bare.starts_with("fs_call_getter")
        || bare.starts_with("fs_call_reenter")
        || bare.starts_with("fs_call_callback")
        || bare.starts_with("fs_unit_callback")
        || bare.starts_with("fs_unit_fn_call")
        || bare.starts_with("fs_whole_fn_call")
        || bare.starts_with("fs_fused_fn_call")
        || bare.starts_with("fs_whole_fused_fn_call")
        || bare.starts_with("fs_intrinsic_call")
        || bare.starts_with("fs_call_own_query")
        || bare.starts_with("fs_unit_own_query")
}

fn is_forbidden_committed_call(name: &str) -> bool {
    let bare = name.trim_start_matches('$');
    if bare == "fs_iterator_result" {
        return false;
    }
    bare == "construct"
        || bare == "construct_protocol"
        || bare == "new_object_from_constructor"
        || bare.starts_with("fs_construct")
        || bare.starts_with("fs_local_construct")
        || (bare.contains("arguments") && bare != "arguments_declared")
        || bare.contains("Arguments")
        || bare == "async_function_start"
        || bare == "create_error"
        || bare.contains("error")
        || bare.contains("Error")
        || bare.contains("throw")
        || bare.contains("Throw")
        || bare == "eval"
        || bare.starts_with("fs_eval")
        || bare.starts_with("fs_dynamic_")
        || bare.starts_with("fs_reflect_")
        || bare.starts_with("fs_apply")
        || bare.starts_with("fs_async")
        || bare.starts_with("fs_generator")
        || bare.starts_with("fs_promise")
        || bare.starts_with("fs_for_of")
        || bare.starts_with("fs_spread")
        || bare.starts_with("fs_iterator")
        || bare.starts_with("fs_with_")
        || bare == "fs_lexical_read"
        || bare == "fs_call_enter"
        || bare == "fs_call_leave"
        || bare == "fs_local_call_enter"
        || bare == "fs_local_call_leave"
}

fn forbidden_stack_key_offsets(module: &WatModule) -> Vec<i32> {
    const NAMES: [&str; 11] = [
        "stack",
        "captureStackTrace",
        "prepareStackTrace",
        "caller",
        "Error",
        "TypeError",
        "RangeError",
        "ReferenceError",
        "SyntaxError",
        "EvalError",
        "URIError",
    ];
    let mut out = Vec::new();
    for name in NAMES {
        let bytes: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        if let Some(off) = module.data_offset_of(&bytes).and_then(|o| i32::try_from(o).ok()) {
            out.push(off);
        }
    }
    out
}

fn is_nested_inline_target_block(w: &W) -> bool {
    let W::Block {
        label,
        instructions,
        ..
    } = w
    else {
        return false;
    };
    if label != DONE_LABEL {
        return false;
    }
    let outer = instructions.borrow();
    matches!(
        outer.first(),
        Some(W::Block { label: miss_lbl, .. }) if miss_lbl == crate::call_protocol::INLINE_TARGET_MISS
    )
}

fn is_direct_target_guard_prefix(list: &[W], if_idx: usize) -> bool {
    let is_guard_call = |g: &Name| {
        matches!(
            g.as_str(),
            "$fs_direct_target"
                | "$fs_local_direct_target"
                | "$fs_local_direct_agnostic_target"
                | "$fs_local_method_target"
                | "$fs_local_method_agnostic_target"
        )
    };
    (if_idx >= 3
        && matches!(
            &list[if_idx - 3..if_idx],
            [W::Call(g), W::LocalTee(_), W::RefTest(T::NullRef)] if is_guard_call(g)
        ))
        || (if_idx >= 7
            && matches!(
                &list[if_idx - 7..if_idx],
                [
                    W::Call(g),
                    W::LocalTee(_),
                    W::RefTest(T::NullRef),
                    W::GlobalGet(b),
                    W::I32Const(0),
                    W::I32LeS,
                    W::I32Or,
                ] if is_guard_call(g) && b == "$fs_call_budget"
            ))
}

#[allow(clippy::too_many_arguments)]
fn scan_committed_body(
    module: &WatModule,
    list: &[W],
    callee_name: &str,
    prime_reads: bool,
    inline_depth: usize,
    ast_depth: usize,
    in_nested_fallback: bool,
    stripped_depth_local: Option<&Name>,
    forbidden_keys: &[i32],
    enclosing_labels: &mut Vec<Name>,
    reads: &mut HashMap<Name, usize>,
    writes: &mut HashMap<Name, usize>,
    nested_sites: &mut usize,
    has_nested_return: &mut bool,
) -> bool {
    let mut idx = 0usize;
    while idx < list.len() {
        if let Some(dl) = stripped_depth_local
            && idx + 2 <= list.len()
            && matches!(
                &list[idx..idx + 2],
                [W::LocalGet(l), W::Call(lv)]
                    if l == dl && matches!(lv.as_str(), "$fs_call_leave" | "$fs_local_call_leave")
            )
        {
            idx += 2;
            continue;
        }
        let w = &list[idx];
        if let Some(off) = w.data_identity()
            && forbidden_keys.contains(&off)
        {
            // Reject any helper touching `.stack`, `Error`, `TypeError`, etc.
            let touches_lookup = list[idx + 1..list.len().min(idx + 5)].iter().any(|next| {
                matches!(next, W::Call(c) if {
                    let b = c.trim_start_matches('$');
                    b.contains("property")
                        || b.contains("read")
                        || b.contains("global")
                        || b.contains("binding")
                        || b.contains("method")
                        || b.contains("compact_slot")
                })
            });
            if touches_lookup {
                return false;
            }
        }
        match w {
            W::Loop { .. }
            | W::Try { .. }
            | W::Throw(_)
            | W::ReturnCall(_)
            | W::CallRef(_)
            | W::Identifier(_)
            | W::I32DivS
            | W::I32DivU
            | W::I32RemS
            | W::I32RemU
            | W::I64DivS
            | W::I64DivU
            | W::I64RemS
            | W::I64RemU => return false,
            W::CallIndirect { table, .. } => {
                if !in_nested_fallback || table != "$fs_scalar_code_table" {
                    return false;
                }
            }
            W::GlobalGet(g) | W::GlobalSet(g) => {
                if crate::type_hints::PROTOCOL_GLOBALS.contains(&g.as_str())
                    || (g == "$global_strict_mode" && matches!(w, W::GlobalSet(_)))
                {
                    return false;
                }
                if prime_reads && forbidden_xm_symbol(g.as_str()) {
                    return false;
                }
            }
            W::LocalGet(n) => {
                *reads.entry(n.clone()).or_default() += 1;
            }
            W::LocalSet(n) => {
                *writes.entry(n.clone()).or_default() += 1;
            }
            W::LocalTee(n) => {
                *reads.entry(n.clone()).or_default() += 1;
                *writes.entry(n.clone()).or_default() += 1;
            }
            W::Return => {
                if ast_depth > 0 {
                    *has_nested_return = true;
                }
            }
            W::Br(lbl) | W::BrIf(lbl) => {
                if lbl.parse::<u32>().is_ok() || !enclosing_labels.iter().any(|l| l == lbl) {
                    return false;
                }
            }
            W::Call(c) => {
                if prime_reads && forbidden_xm_symbol(c.as_str()) {
                    return false;
                }
                if c == "$fs_global_get"
                    && !matches!(
                        list.get(idx + 1),
                        Some(W::LocalSet(l)) if l.starts_with("$callee")
                    )
                {
                    return false;
                }
                if is_forbidden_committed_call(c.as_str()) {
                    return false;
                }
                if let Some(bare_scalar) = c.strip_prefix('$')
                    && bare_scalar.starts_with("fs_scalar_body_")
                {
                    if in_nested_fallback {
                        // Allowed in the cold fallback of a nested `inline_target` block.
                    } else if inline_depth == 0
                        && !prime_reads
                        && bare_scalar != callee_name
                        && *nested_sites < 2
                        && module.get_function(bare_scalar).is_some()
                    {
                        *nested_sites += 1;
                    } else {
                        return false;
                    }
                } else if is_generic_js_dispatcher(c.as_str()) {
                    if !in_nested_fallback {
                        return false;
                    }
                }
            }
            W::Block {
                label,
                signature,
                instructions,
            } => {
                if !signature.params.is_empty() {
                    return false;
                }
                let is_nested_target = !in_nested_fallback && is_nested_inline_target_block(w);
                if is_nested_target {
                    if inline_depth != 0 || prime_reads || *nested_sites >= 2 {
                        return false;
                    }
                    *nested_sites += 1;
                }
                enclosing_labels.push(label.clone());
                let insns_ref = instructions.borrow();
                let ok = if is_nested_target {
                    // Inside `(block $fs_target_checked (block $fs_other_target ...) <generic_fallback>)`:
                    // `<generic_fallback>` (and any tail after `(block $fs_inl_bail ...)`) is cold fallback.
                    let mut sub_ok = true;
                    if let Some((W::Block { label: miss_lbl, instructions: miss_insns, .. }, generic_tail)) =
                        insns_ref.split_first()
                        && miss_lbl == crate::call_protocol::INLINE_TARGET_MISS
                    {
                        enclosing_labels.push(miss_lbl.clone());
                        let miss_ref = miss_insns.borrow();
                        if let Some(bail_pos) = miss_ref
                            .iter()
                            .position(|mw| matches!(mw, W::Block { label: bl, .. } if bl == BAIL_LABEL))
                        {
                            sub_ok &= scan_committed_body(
                                module,
                                &miss_ref[..=bail_pos],
                                callee_name,
                                prime_reads,
                                inline_depth,
                                ast_depth + 2,
                                false,
                                stripped_depth_local,
                                forbidden_keys,
                                enclosing_labels,
                                reads,
                                writes,
                                nested_sites,
                                has_nested_return,
                            );
                            sub_ok &= scan_committed_body(
                                module,
                                &miss_ref[bail_pos + 1..],
                                callee_name,
                                prime_reads,
                                inline_depth,
                                ast_depth + 2,
                                true,
                                stripped_depth_local,
                                forbidden_keys,
                                enclosing_labels,
                                reads,
                                writes,
                                nested_sites,
                                has_nested_return,
                            );
                        } else {
                            sub_ok = false;
                        }
                        enclosing_labels.pop();
                        if sub_ok {
                            sub_ok &= scan_committed_body(
                                module,
                                generic_tail,
                                callee_name,
                                prime_reads,
                                inline_depth,
                                ast_depth + 1,
                                true,
                                stripped_depth_local,
                                forbidden_keys,
                                enclosing_labels,
                                reads,
                                writes,
                                nested_sites,
                                has_nested_return,
                            );
                        }
                    } else {
                        sub_ok = false;
                    }
                    sub_ok
                } else {
                    scan_committed_body(
                        module,
                        &insns_ref,
                        callee_name,
                        prime_reads,
                        inline_depth,
                        ast_depth + 1,
                        in_nested_fallback,
                        stripped_depth_local,
                        forbidden_keys,
                        enclosing_labels,
                        reads,
                        writes,
                        nested_sites,
                        has_nested_return,
                    )
                };
                enclosing_labels.pop();
                if !ok {
                    return false;
                }
            }
            W::If { then, r#else } => {
                if !in_nested_fallback
                    && let Some(other) = r#else
                    && is_direct_target_guard_prefix(list, idx)
                {
                    if inline_depth != 0 || prime_reads || *nested_sites >= 2 {
                        return false;
                    }
                    if !scan_committed_body(
                        module,
                        &then.borrow(),
                        callee_name,
                        prime_reads,
                        inline_depth,
                        ast_depth + 1,
                        true,
                        stripped_depth_local,
                        forbidden_keys,
                        enclosing_labels,
                        reads,
                        writes,
                        nested_sites,
                        has_nested_return,
                    ) {
                        return false;
                    }
                    let other_ref = other.borrow();
                    if let Some(done_pos) = other_ref
                        .iter()
                        .position(|ow| matches!(ow, W::Block { label: dl, .. } if dl == DONE_LABEL))
                    {
                        *nested_sites += 1;
                        if !scan_committed_body(
                            module,
                            &other_ref[..done_pos],
                            callee_name,
                            prime_reads,
                            inline_depth,
                            ast_depth + 1,
                            false,
                            stripped_depth_local,
                            forbidden_keys,
                            enclosing_labels,
                            reads,
                            writes,
                            nested_sites,
                            has_nested_return,
                        ) {
                            return false;
                        }
                        let W::Block {
                            label: done_lbl,
                            signature: done_sig,
                            instructions: done_insns,
                        } = &other_ref[done_pos]
                        else {
                            return false;
                        };
                        if !done_sig.params.is_empty() {
                            return false;
                        }
                        enclosing_labels.push(done_lbl.clone());
                        let done_ref = done_insns.borrow();
                        let done_ok = if matches!(
                            done_ref.first(),
                            Some(W::Block { label: bl, .. }) if bl == BAIL_LABEL
                        ) {
                            scan_committed_body(
                                module,
                                &done_ref[..=0],
                                callee_name,
                                prime_reads,
                                inline_depth,
                                ast_depth + 2,
                                false,
                                stripped_depth_local,
                                forbidden_keys,
                                enclosing_labels,
                                reads,
                                writes,
                                nested_sites,
                                has_nested_return,
                            ) && scan_committed_body(
                                module,
                                &done_ref[1..],
                                callee_name,
                                prime_reads,
                                inline_depth,
                                ast_depth + 2,
                                true,
                                stripped_depth_local,
                                forbidden_keys,
                                enclosing_labels,
                                reads,
                                writes,
                                nested_sites,
                                has_nested_return,
                            )
                        } else {
                            scan_committed_body(
                                module,
                                &done_ref,
                                callee_name,
                                prime_reads,
                                inline_depth,
                                ast_depth + 2,
                                false,
                                stripped_depth_local,
                                forbidden_keys,
                                enclosing_labels,
                                reads,
                                writes,
                                nested_sites,
                                has_nested_return,
                            )
                        };
                        enclosing_labels.pop();
                        if !done_ok
                            || !scan_committed_body(
                                module,
                                &other_ref[done_pos + 1..],
                                callee_name,
                                prime_reads,
                                inline_depth,
                                ast_depth + 1,
                                false,
                                stripped_depth_local,
                                forbidden_keys,
                                enclosing_labels,
                                reads,
                                writes,
                                nested_sites,
                                has_nested_return,
                            )
                        {
                            return false;
                        }
                    } else if !scan_committed_body(
                        module,
                        &other_ref,
                        callee_name,
                        prime_reads,
                        inline_depth,
                        ast_depth + 1,
                        false,
                        stripped_depth_local,
                        forbidden_keys,
                        enclosing_labels,
                        reads,
                        writes,
                        nested_sites,
                        has_nested_return,
                    ) {
                        return false;
                    }
                    idx += 1;
                    continue;
                }
                if !scan_committed_body(
                    module,
                    &then.borrow(),
                    callee_name,
                    prime_reads,
                    inline_depth,
                    ast_depth + 1,
                    in_nested_fallback,
                    stripped_depth_local,
                    forbidden_keys,
                    enclosing_labels,
                    reads,
                    writes,
                    nested_sites,
                    has_nested_return,
                ) {
                    return false;
                }
                if let Some(other) = r#else
                    && !scan_committed_body(
                        module,
                        &other.borrow(),
                        callee_name,
                        prime_reads,
                        inline_depth,
                        ast_depth + 1,
                        in_nested_fallback,
                        stripped_depth_local,
                        forbidden_keys,
                        enclosing_labels,
                        reads,
                        writes,
                        nested_sites,
                        has_nested_return,
                    )
                {
                    return false;
                }
            }
            _ => {}
        }
        idx += 1;
    }
    true
}

/// Exact Wasm operand-stack arity verifier for `rest`: returns `Some(Some(end_depth))`
/// when execution can fall through with `end_depth` values on the stack, `Some(None)`
/// when execution unconditionally diverges (`Return` or `Br`), or `None` on any
/// non-zero block/if entry stack or arity mismatch.
fn verify_committed_stack(
    module: &WatModule,
    list: &[W],
    block_frames: &mut Vec<(Name, usize, bool)>,
) -> Option<Option<usize>> {
    let mut depth = 0usize;
    for w in list {
        match w {
            W::Return => {
                if depth != 1 {
                    return None;
                }
                return Some(None);
            }
            W::Br(lbl) => {
                let frame = block_frames.iter_mut().rev().find(|(l, _, _)| l == lbl)?;
                if depth < frame.1 {
                    return None;
                }
                frame.2 = true;
                return Some(None);
            }
            W::BrIf(lbl) => {
                if depth < 1 {
                    return None;
                }
                depth -= 1;
                let frame = block_frames.iter_mut().rev().find(|(l, _, _)| l == lbl)?;
                if depth != frame.1 {
                    return None;
                }
                frame.2 = true;
            }
            W::If { then, r#else } => {
                if depth < 1 {
                    return None;
                }
                depth -= 1;
                let then_end = verify_committed_stack(module, &then.borrow(), block_frames)?;
                if matches!(then_end, Some(d) if d != 0) {
                    return None;
                }
                let else_end = if let Some(other) = r#else {
                    let e = verify_committed_stack(module, &other.borrow(), block_frames)?;
                    if matches!(e, Some(d) if d != 0) {
                        return None;
                    }
                    e
                } else {
                    Some(0)
                };
                if then_end.is_none() && else_end.is_none() {
                    if depth != 0 {
                        return None;
                    }
                    return Some(None);
                }
            }
            W::Block {
                label,
                signature,
                instructions,
            } => {
                if !signature.params.is_empty() {
                    return None;
                }
                let arity = usize::from(signature.result.is_some());
                block_frames.push((label.clone(), arity, false));
                let inner_end = verify_committed_stack(module, &instructions.borrow(), block_frames);
                let (_, _, targeted) = block_frames.pop().unwrap();
                let inner_end = inner_end?;
                if let Some(d) = inner_end
                    && d != arity
                {
                    return None;
                }
                if inner_end.is_none() && !targeted {
                    if depth != 0 {
                        return None;
                    }
                    return Some(None);
                }
                depth += arity;
            }
            _ => {
                let (takes, mut produces) = tarnik_ast::cursor::stack_effect(module, w);
                if let W::Call(name) = w
                    && let Some(f) = module.get_function(name.trim_start_matches('$'))
                {
                    produces = f.results.len() as isize;
                }
                if produces < 0 || depth < takes {
                    return None;
                }
                depth = depth - takes + (produces as usize);
            }
        }
    }
    Some(Some(depth))
}

#[derive(Clone)]
enum CommittedVar {
    InlineOps(Vec<W>),
    Slot(Name),
    SlotNonNull(Name),
}

struct CommittedLowerer<'a> {
    module: &'a WatModule,
    site_id: usize,
    inline_depth: usize,
    prime_reads: bool,
    in_nested_fallback: bool,
    stripped_depth_local: Option<Name>,
    vars: HashMap<Name, CommittedVar>,
    locals: ScratchLocals,
    gc_clears: Vec<(Name, T)>,
    label_map: HashMap<Name, Name>,
    exit_label: Option<Name>,
    result_local: Name,
    nested_id: usize,
}

impl<'a> CommittedLowerer<'a> {
    fn alloc_slot_for_type(&mut self, ty: &T) -> Option<Name> {
        match ty {
            T::F64 => {
                let idx = usize::from(self.locals.f_count);
                if idx >= INL_F.len() {
                    return None;
                }
                self.locals.f_count += 1;
                Some(INL_F[idx].into())
            }
            T::I32 => {
                let idx = usize::from(self.locals.i_count);
                if idx >= INL_I.len() {
                    return None;
                }
                self.locals.i_count += 1;
                Some(INL_I[idx].into())
            }
            T::Anyref => {
                let idx = usize::from(self.locals.r_count);
                if idx >= INL_R.len() {
                    return None;
                }
                self.locals.r_count += 1;
                let slot: Name = INL_R[idx].into();
                self.gc_clears.push((slot.clone(), T::Anyref));
                Some(slot)
            }
            T::Ref(ty_name, _) => {
                let pool_idx = TYPED_REF_POOLS
                    .iter()
                    .position(|(name, _)| *name == ty_name.as_str())?;
                let idx = usize::from(self.locals.typed_refs[pool_idx]);
                let names = &TYPED_REF_POOLS[pool_idx].1;
                if idx >= names.len() {
                    return None;
                }
                self.locals.typed_refs[pool_idx] += 1;
                let slot: Name = names[idx].into();
                self.gc_clears
                    .push((slot.clone(), T::ref_null(ty_name.as_str())));
                Some(slot)
            }
            _ => None,
        }
    }

    fn rewrite_sloppy_prologue(w: &W, orig_this: &Name, slot: &Name) -> W {
        match w {
            W::LocalGet(l) if l == orig_this => W::LocalGet(slot.clone()),
            W::LocalSet(l) if l == orig_this => W::LocalSet(slot.clone()),
            W::LocalTee(l) if l == orig_this => W::LocalTee(slot.clone()),
            W::If { then, r#else } => W::r#if(
                then.borrow()
                    .iter()
                    .map(|c| Self::rewrite_sloppy_prologue(c, orig_this, slot))
                    .collect(),
                r#else.as_ref().map(|other| {
                    other
                        .borrow()
                        .iter()
                        .map(|c| Self::rewrite_sloppy_prologue(c, orig_this, slot))
                        .collect()
                }),
            ),
            other => other.clone(),
        }
    }

    fn lower_list(&mut self, list: &[W], out: &mut Vec<W>) -> Option<()> {
        let mut i = 0usize;
        while i < list.len() {
            if let W::I32Const(v) = list[i]
                && (v & !0x00FF_FFFF) == jawsm::SITE_MARKER
                && matches!(list.get(i + 1), Some(W::Drop))
            {
                i += 2;
                continue;
            }
            if let Some(dl) = &self.stripped_depth_local
                && i + 2 <= list.len()
                && matches!(
                    &list[i..i + 2],
                    [W::LocalGet(l), W::Call(lv)]
                        if l == dl && matches!(lv.as_str(), "$fs_call_leave" | "$fs_local_call_leave")
                )
            {
                i += 2;
                continue;
            }
            // Check for a 2nd-level direct call `[8 operands..., W::Call("$fs_scalar_body_<inner>")]`
            // when `inline_depth == 0` (never inside a cold fallback arm).
            if self.inline_depth == 0
                && !self.prime_reads
                && !self.in_nested_fallback
                && let W::Call(c) = &list[i]
                && let Some(bare_inner) = c.strip_prefix('$')
                && bare_inner.starts_with("fs_scalar_body_")
                && let Some(inner_fn) = self.module.get_function(bare_inner)
                && let Some(raw_slices) =
                    crate::call_protocol::operand_slices(self.module, &list[..i], 8)
            {
                let total_arg_len: usize = raw_slices.iter().map(|s| s.len()).sum();
                if out.len() >= total_arg_len {
                    // Lower each of the 8 operand slices through `self` so their local names
                    // already refer to the caller's remapped scratch locals!
                    let mut lowered_arg_vecs: Vec<Vec<W>> = Vec::with_capacity(8);
                    let mut ok_slices = true;
                    for s in &raw_slices {
                        let mut buf = Vec::new();
                        if self.lower_list(s, &mut buf).is_none() {
                            ok_slices = false;
                            break;
                        }
                        lowered_arg_vecs.push(buf);
                    }
                    // Pop the already-emitted lowered arguments from `out`: verify exact suffix match.
                    let expected_suffix: Vec<W> =
                        lowered_arg_vecs.iter().flatten().cloned().collect();
                    if ok_slices && out.ends_with(&expected_suffix) {
                        let arg_refs: Vec<&[W]> =
                            lowered_arg_vecs.iter().map(Vec::as_slice).collect();
                        let inner_res_slot = self.alloc_slot_for_type(&T::Anyref)?;
                        if let Some(inner_inlined) = try_inline_committed_with_locals(
                            self.module,
                            inner_fn,
                            &arg_refs,
                            Some(arg_refs[0]),
                            &inner_res_slot,
                            self.locals,
                            0,
                            0,
                            self.site_id * 16 + self.nested_id + 1,
                            false,
                            1,
                            true,
                        ) {
                            self.nested_id += 1;
                            out.truncate(out.len() - expected_suffix.len());
                            self.locals.merge(inner_inlined.locals);
                            out.extend(inner_inlined.body);
                            out.push(W::LocalGet(inner_res_slot));
                            i += 1;
                            continue;
                        }
                    }
                }
                return None;
            }

            match &list[i] {
                W::Call(c) if !self.in_nested_fallback && c.starts_with("$fs_scalar_body_") => {
                    return None;
                }
                W::LocalGet(name) => match self.vars.get(name)? {
                    CommittedVar::InlineOps(ops) => out.extend(ops.iter().cloned()),
                    CommittedVar::Slot(slot) => out.push(W::LocalGet(slot.clone())),
                    CommittedVar::SlotNonNull(slot) => {
                        out.extend([W::LocalGet(slot.clone()), W::RefAsNonNull]);
                    }
                },
                W::LocalSet(name) => match self.vars.get(name)? {
                    CommittedVar::InlineOps(_) => return None,
                    CommittedVar::Slot(slot) | CommittedVar::SlotNonNull(slot) => {
                        out.push(W::LocalSet(slot.clone()));
                    }
                },
                W::LocalTee(name) => match self.vars.get(name)? {
                    CommittedVar::InlineOps(_) => return None,
                    CommittedVar::Slot(slot) => out.push(W::LocalTee(slot.clone())),
                    CommittedVar::SlotNonNull(slot) => {
                        out.extend([W::LocalTee(slot.clone()), W::RefAsNonNull]);
                    }
                },
                W::Return => {
                    out.push(W::LocalSet(self.result_local.clone()));
                    if let Some(exit_lbl) = &self.exit_label {
                        out.push(W::Br(exit_lbl.clone()));
                    }
                    break;
                }
                W::Br(lbl) => {
                    let mapped = self.label_map.get(lbl)?.clone();
                    out.push(W::Br(mapped));
                    break;
                }
                W::BrIf(lbl) => {
                    let mapped = self.label_map.get(lbl)?.clone();
                    out.push(W::BrIf(mapped));
                }
                W::Block {
                    label,
                    signature,
                    instructions,
                } => {
                    let insns_ref = instructions.borrow();
                    // Unwrap an already-inlined non-bailing `(block $fs_target_checked (block $fs_inl_bail <fast> (br $fs_target_checked)) <dead_fallback>)`
                    // so 2-level transitive chains carry zero dead fallback calls and expose flat aggregate literals to `object_cse::sroa`.
                    if signature.result.is_none()
                        && (label == DONE_LABEL || label.ends_with("_fs_target_checked"))
                        && let Some(W::Block {
                            label: bl,
                            instructions: fast_rc,
                            ..
                        }) = insns_ref.first()
                        && (bl == BAIL_LABEL || bl.ends_with("_fs_inl_bail"))
                    {
                        let fast_ref = fast_rc.borrow();
                        if matches!(fast_ref.last(), Some(W::Br(d)) if d == label)
                            && !slice_mentions_bail_label(&fast_ref, bl.as_str())
                        {
                            let fast_without_br = &fast_ref[..fast_ref.len() - 1];
                            if !slice_mentions_bail_label(fast_without_br, label.as_str()) {
                                self.lower_list(fast_without_br, out)?;
                                i += 1;
                                continue;
                            }
                            let id = self.nested_id;
                            self.nested_id += 1;
                            let renamed: Name = format!(
                                "$fs_cinl_{}_{}_{id}_{}",
                                self.site_id,
                                self.inline_depth,
                                label.trim_start_matches('$')
                            )
                            .into();
                            let prev = self.label_map.insert(label.clone(), renamed.clone());
                            let mut inner = Vec::new();
                            let res = self.lower_list(fast_without_br, &mut inner);
                            match prev {
                                Some(old) => {
                                    self.label_map.insert(label.clone(), old);
                                }
                                None => {
                                    self.label_map.remove(label);
                                }
                            }
                            res?;
                            out.push(W::block(renamed, (**signature).clone(), inner));
                            i += 1;
                            continue;
                        }
                    }

                    let id = self.nested_id;
                    self.nested_id += 1;
                    let renamed: Name = format!(
                        "$fs_cinl_{}_{}_{id}_{}",
                        self.site_id,
                        self.inline_depth,
                        label.trim_start_matches('$')
                    )
                    .into();
                    let prev = self.label_map.insert(label.clone(), renamed.clone());
                    let mut inner = Vec::new();
                    let res = if let Some(bail_pos) = insns_ref.iter().position(|mw| {
                        matches!(mw, W::Block { label: bl, .. } if bl == BAIL_LABEL || bl.ends_with("_fs_inl_bail"))
                    }) {
                        // Inside a nested `inline_target` block: if `$fs_inl_bail` cannot bail, drop the dead direct fallback;
                        // otherwise mark the direct fallback as `in_nested_fallback = true`.
                        let non_bailing_fast = if let W::Block {
                            label: bl,
                            instructions: fast_rc,
                            ..
                        } = &insns_ref[bail_pos]
                        {
                            let fast_ref = fast_rc.borrow();
                            (matches!(
                                fast_ref.last(),
                                Some(W::Br(d)) if d == DONE_LABEL || d.ends_with("_fs_target_checked")
                            ) && !slice_mentions_bail_label(&fast_ref, bl.as_str()))
                            .then(|| fast_ref.clone())
                        } else {
                            None
                        };
                        if let Some(fast_ops) = non_bailing_fast {
                            self.lower_list(&insns_ref[..bail_pos], &mut inner)
                                .and_then(|()| self.lower_list(&fast_ops, &mut inner))
                        } else {
                            let r1 = self.lower_list(&insns_ref[..=bail_pos], &mut inner);
                            let saved_fb = self.in_nested_fallback;
                            self.in_nested_fallback = true;
                            let r2 = r1.and_then(|()| {
                                self.lower_list(&insns_ref[bail_pos + 1..], &mut inner)
                            });
                            self.in_nested_fallback = saved_fb;
                            r2
                        }
                    } else if !self.in_nested_fallback && is_nested_inline_target_block(&list[i]) {
                        let r1 = self.lower_list(&insns_ref[..1], &mut inner);
                        let saved_fb = self.in_nested_fallback;
                        self.in_nested_fallback = true;
                        let r2 = r1.and_then(|()| self.lower_list(&insns_ref[1..], &mut inner));
                        self.in_nested_fallback = saved_fb;
                        r2
                    } else {
                        self.lower_list(&insns_ref, &mut inner)
                    };
                    match prev {
                        Some(old) => {
                            self.label_map.insert(label.clone(), old);
                        }
                        None => {
                            self.label_map.remove(label);
                        }
                    }
                    res?;
                    out.push(W::block(renamed, (**signature).clone(), inner));
                }
                W::If { then, r#else } => {
                    let is_guard_if = !self.in_nested_fallback
                        && r#else.is_some()
                        && is_direct_target_guard_prefix(list, i);
                    let mut then_out = Vec::new();
                    let saved_fb = self.in_nested_fallback;
                    if is_guard_if {
                        self.in_nested_fallback = true;
                    }
                    let then_res = self.lower_list(&then.borrow(), &mut then_out);
                    self.in_nested_fallback = saved_fb;
                    then_res?;
                    let else_out = if let Some(other) = r#else {
                        let mut arm = Vec::new();
                        self.lower_list(&other.borrow(), &mut arm)?;
                        Some(arm)
                    } else {
                        None
                    };
                    out.push(W::r#if(then_out, else_out));
                }
                W::Call(c)
                    if matches!(
                        c.as_str(),
                        "$fs_body_variable_scope"
                            | "$arguments_declared"
                            | "$fs_script_lexicals_instantiated"
                    ) => {}
                W::Call(c) if c.starts_with("$fs_scalar_body_") => {
                    // Only reachable inside a nested `inline_target` cold fallback.
                    out.push(list[i].clone());
                }
                other => out.push(other.clone()),
            }
            i += 1;
        }
        Some(())
    }
}

fn first_top_level_touch_is_set(list: &[W], name: &Name) -> bool {
    for w in list {
        match w {
            W::LocalSet(l) | W::LocalTee(l) if l == name => return true,
            W::LocalGet(l) if l == name => return false,
            W::Block { .. } | W::If { .. } | W::Loop { .. } | W::Try { .. } | W::Br(_) | W::BrIf(_) | W::Return => {
                return false;
            }
            _ => {}
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn try_inline_committed(
    module: &WatModule,
    callee: &WatFunction,
    arguments: &[&[W]],
    direct_scope: Option<&[W]>,
    caller_insns: usize,
    grown: usize,
    site_id: usize,
    prime_reads: bool,
    inline_depth: usize,
    in_loop: bool,
) -> Option<Inlined> {
    let res_local: Name = DIRECT_RESULT.into();
    try_inline_committed_with_locals(
        module,
        callee,
        arguments,
        direct_scope,
        &res_local,
        ScratchLocals::default(),
        caller_insns,
        grown,
        site_id,
        prime_reads,
        inline_depth,
        in_loop,
    )
}

#[allow(clippy::too_many_arguments)]
fn try_inline_committed_with_locals(
    module: &WatModule,
    callee: &WatFunction,
    arguments: &[&[W]],
    direct_scope: Option<&[W]>,
    result_local: &Name,
    initial_locals: ScratchLocals,
    caller_insns: usize,
    grown: usize,
    site_id: usize,
    prime_reads: bool,
    inline_depth: usize,
    in_loop: bool,
) -> Option<Inlined> {
    if !committed_inline_enabled() || crate::tier2::enabled() || inline_depth > 1 {
        return None;
    }
    if inline_depth == 0 {
        let xm_caller_ok = prime_reads && caller_insns < LARGE_CALLER_MAX_INSNS;
        if caller_insns >= MAX_CALLER_INSNS && !large_caller(caller_insns) && !xm_caller_ok {
            return None;
        }
    }
    if callee.params.len() != 8 || callee.results != [T::Anyref] || arguments.len() != 8 {
        return None;
    }
    if arguments[7] != [W::ref_null_any()] {
        return None;
    }
    let [argc_op] = arguments[6] else {
        return None;
    };
    let argc = argc_op.i32_identity()?;
    if !(0..=4).contains(&argc) {
        return None;
    }
    for k in 1..6 {
        if !committed_pure_arg(arguments[k], module) {
            return None;
        }
    }

    let body = callee.body.try_borrow().ok()?;
    let scope_name = callee.params[0].0.as_ref()?;
    let this_name = callee.params[1].0.as_ref()?;
    let arg_names: Vec<&Name> = (2..6)
        .map(|k| callee.params[k].0.as_ref())
        .collect::<Option<_>>()?;
    let count_name = callee.params[6].0.as_ref()?;
    let meta_name = callee.params[7].0.as_ref()?;

    let mut start = 0usize;
    let mut stripped_depth_local: Option<Name> = None;
    let mut sloppy_range: Option<std::ops::Range<usize>> = None;
    let mut new_target_local: Option<Name> = None;
    let mut copied_scope_local: Option<Name> = None;
    loop {
        if stripped_depth_local.is_none()
            && let Some([W::Call(ent), W::LocalSet(dl)]) = body.get(start..start + 2)
            && matches!(ent.as_str(), "$fs_call_enter" | "$fs_local_call_enter")
        {
            stripped_depth_local = Some(dl.clone());
            start += 2;
            continue;
        }
        if sloppy_range.is_none()
            && body
                .get(start..start + 3)
                .is_some_and(|slice| is_sloppy_receiver_prologue(slice, this_name))
        {
            sloppy_range = Some(start..start + 3);
            start += 3;
            continue;
        }
        if new_target_local.is_none()
            && let Some(target) = body
                .get(start..start + 3)
                .and_then(|slice| is_new_target_prologue(slice, meta_name))
        {
            new_target_local = Some(target);
            start += 3;
            continue;
        }
        if copied_scope_local.is_none()
            && let Some([W::LocalGet(p0), W::LocalSet(sc_loc)]) = body.get(start..start + 2)
            && p0 == scope_name
            && sc_loc != scope_name
        {
            copied_scope_local = Some(sc_loc.clone());
            start += 2;
            continue;
        }
        if matches!(body.get(start), Some(W::Call(c)) if c == "$fs_body_variable_scope") {
            start += 1;
            continue;
        }
        break;
    }

    let mut raw_rest = &body[start..];
    // Truncate unreachable epilogue instructions after the first unconditional top-level `W::Return`.
    if let Some(first_top_ret) = raw_rest.iter().position(|w| matches!(w, W::Return)) {
        raw_rest = &raw_rest[..=first_top_ret];
    }
    // `new.target` initialization can sit after leading parameter-copy `local.get $aK; local.set $pK` pairs.
    let stripped_nt_buf: Vec<W>;
    let rest: &[W] = if new_target_local.is_none()
        && let Some((at, nt)) = (0..raw_rest.len().min(16)).find_map(|at| {
            raw_rest
                .get(at..at + 3)
                .and_then(|s| is_new_target_prologue(s, meta_name))
                .map(|nt| (at, nt))
        }) {
        new_target_local = Some(nt);
        stripped_nt_buf = raw_rest[..at]
            .iter()
            .chain(&raw_rest[at + 3..])
            .cloned()
            .collect();
        &stripped_nt_buf
    } else {
        raw_rest
    };
    let raw_insns = crate::global_records::instruction_count(rest);
    let max_raw_insns = if in_loop { 220 } else { 130 };
    if raw_insns == 0 || raw_insns > max_raw_insns {
        return None;
    }

    let forbidden_keys = forbidden_stack_key_offsets(module);
    let mut enclosing_labels = Vec::new();
    let mut reads = HashMap::new();
    let mut writes = HashMap::new();
    let mut nested_sites = 0usize;
    let mut has_nested_return = false;
    if !scan_committed_body(
        module,
        rest,
        callee.name.as_str(),
        prime_reads,
        inline_depth,
        0,
        false,
        stripped_depth_local.as_ref(),
        &forbidden_keys,
        &mut enclosing_labels,
        &mut reads,
        &mut writes,
        &mut nested_sites,
        &mut has_nested_return,
    ) {
        return None;
    }
    if let Some(dl) = &stripped_depth_local
        && (reads.get(dl).copied().unwrap_or(0) > 0 || writes.get(dl).copied().unwrap_or(0) > 0)
    {
        return None;
    }

    let mut block_frames = Vec::new();
    let end_stack = verify_committed_stack(module, rest, &mut block_frames)?;
    if matches!(end_stack, Some(d) if d != 1) {
        return None;
    }

    let mut lowerer = CommittedLowerer {
        module,
        site_id,
        inline_depth,
        prime_reads,
        in_nested_fallback: false,
        stripped_depth_local: stripped_depth_local.clone(),
        vars: HashMap::new(),
        locals: initial_locals,
        gc_clears: Vec::new(),
        label_map: HashMap::new(),
        exit_label: None,
        result_local: result_local.clone(),
        nested_id: 0,
    };

    let mut prologue = Vec::new();

    // 0. Bind `$param_scope` (and optional copied `$scope` local): capture at the top of the
    //    prologue before any nested site can touch `DIRECT_CALLEE`.
    let scope_reads = reads.get(scope_name).copied().unwrap_or(0);
    let scope_writes = writes.get(scope_name).copied().unwrap_or(0);
    let copied_reads = copied_scope_local
        .as_ref()
        .and_then(|s| reads.get(s).copied())
        .unwrap_or(0);
    let copied_writes = copied_scope_local
        .as_ref()
        .and_then(|s| writes.get(s).copied())
        .unwrap_or(0);

    let emit_scope_load = |buf: &mut Vec<W>| {
        if let Some(ds) = direct_scope {
            buf.extend(ds.iter().cloned());
        } else {
            buf.extend([
                W::local_get(DIRECT_CALLEE),
                W::struct_get("$Function", "$scope"),
            ]);
        }
    };

    if scope_reads + scope_writes + copied_reads + copied_writes > 0 {
        if prime_reads {
            return None;
        }
        if scope_writes == 0 && copied_writes == 0 {
            let slot = lowerer.alloc_slot_for_type(&T::ref_null("$Scope"))?;
            emit_scope_load(&mut prologue);
            prologue.push(W::LocalSet(slot.clone()));
            if scope_reads > 0 {
                lowerer
                    .vars
                    .insert(scope_name.clone(), CommittedVar::SlotNonNull(slot.clone()));
            }
            if let Some(sc_loc) = &copied_scope_local
                && copied_reads > 0
            {
                lowerer
                    .vars
                    .insert(sc_loc.clone(), CommittedVar::SlotNonNull(slot));
            }
        } else {
            if scope_reads + scope_writes > 0 {
                let slot = lowerer.alloc_slot_for_type(&T::ref_null("$Scope"))?;
                emit_scope_load(&mut prologue);
                prologue.push(W::LocalSet(slot.clone()));
                lowerer
                    .vars
                    .insert(scope_name.clone(), CommittedVar::SlotNonNull(slot));
            }
            if let Some(sc_loc) = &copied_scope_local
                && copied_reads + copied_writes > 0
            {
                let slot = lowerer.alloc_slot_for_type(&T::ref_null("$Scope"))?;
                emit_scope_load(&mut prologue);
                prologue.push(W::LocalSet(slot.clone()));
                lowerer
                    .vars
                    .insert(sc_loc.clone(), CommittedVar::SlotNonNull(slot));
            }
        }
    }

    // 1. Bind `$this`.
    let this_reads = reads.get(this_name).copied().unwrap_or(0);
    let this_writes = writes.get(this_name).copied().unwrap_or(0);
    if this_reads + this_writes > 0 {
        if let Some(sr) = sloppy_range {
            if arguments[1] == [W::ref_null_any()] && this_writes == 0 {
                lowerer.vars.insert(
                    this_name.clone(),
                    CommittedVar::InlineOps(vec![W::global_get("$global_this")]),
                );
            } else {
                let slot = lowerer.alloc_slot_for_type(&T::Anyref)?;
                prologue.extend(arguments[1].iter().cloned());
                prologue.push(W::LocalSet(slot.clone()));
                for w in &body[sr] {
                    prologue.push(CommittedLowerer::rewrite_sloppy_prologue(w, this_name, &slot));
                }
                lowerer
                    .vars
                    .insert(this_name.clone(), CommittedVar::Slot(slot));
            }
        } else if this_writes == 0
            && (this_reads == 1 || committed_duplicable_arg(arguments[1], module))
        {
            lowerer.vars.insert(
                this_name.clone(),
                CommittedVar::InlineOps(arguments[1].to_vec()),
            );
        } else {
            let slot = lowerer.alloc_slot_for_type(&T::Anyref)?;
            prologue.extend(arguments[1].iter().cloned());
            prologue.push(W::LocalSet(slot.clone()));
            lowerer
                .vars
                .insert(this_name.clone(), CommittedVar::Slot(slot));
        }
    }

    // 2. Bind `$a0..$a3`.
    for (idx, param_name) in arg_names.iter().enumerate() {
        let r = reads.get(*param_name).copied().unwrap_or(0);
        let w = writes.get(*param_name).copied().unwrap_or(0);
        let arg_slice = arguments[2 + idx];
        if r + w == 0 {
            continue;
        }
        if w == 0 && (r == 1 || committed_duplicable_arg(arg_slice, module)) {
            lowerer.vars.insert(
                (*param_name).clone(),
                CommittedVar::InlineOps(arg_slice.to_vec()),
            );
        } else {
            let slot = lowerer.alloc_slot_for_type(&T::Anyref)?;
            prologue.extend(arg_slice.iter().cloned());
            prologue.push(W::LocalSet(slot.clone()));
            lowerer
                .vars
                .insert((*param_name).clone(), CommittedVar::Slot(slot));
        }
    }

    // 3. Bind `$count` and `$meta` (and skipped `$new_target`).
    if reads.get(count_name).copied().unwrap_or(0) + writes.get(count_name).copied().unwrap_or(0) > 0
    {
        if writes.get(count_name).copied().unwrap_or(0) == 0 {
            lowerer.vars.insert(
                count_name.clone(),
                CommittedVar::InlineOps(vec![W::I32Const(argc)]),
            );
        } else {
            let slot = lowerer.alloc_slot_for_type(&T::I32)?;
            prologue.extend([W::I32Const(argc), W::LocalSet(slot.clone())]);
            lowerer
                .vars
                .insert(count_name.clone(), CommittedVar::Slot(slot));
        }
    }
    if reads.get(meta_name).copied().unwrap_or(0) + writes.get(meta_name).copied().unwrap_or(0) > 0 {
        if writes.get(meta_name).copied().unwrap_or(0) == 0 {
            lowerer.vars.insert(
                meta_name.clone(),
                CommittedVar::InlineOps(vec![W::ref_null_any()]),
            );
        } else {
            let slot = lowerer.alloc_slot_for_type(&T::Anyref)?;
            prologue.extend([W::ref_null_any(), W::LocalSet(slot.clone())]);
            lowerer
                .vars
                .insert(meta_name.clone(), CommittedVar::Slot(slot));
        }
    }
    if let Some(nt) = &new_target_local
        && reads.get(nt).copied().unwrap_or(0) + writes.get(nt).copied().unwrap_or(0) > 0
    {
        if writes.get(nt).copied().unwrap_or(0) == 0 {
            lowerer.vars.insert(
                nt.clone(),
                CommittedVar::InlineOps(vec![W::ref_null_any()]),
            );
        } else {
            let slot = lowerer.alloc_slot_for_type(&T::Anyref)?;
            prologue.extend([W::ref_null_any(), W::LocalSet(slot.clone())]);
            lowerer.vars.insert(nt.clone(), CommittedVar::Slot(slot));
        }
    }

    // 4. Allocate scratch locals for every referenced local in `callee.locals`.
    for (lname, lty) in &callee.locals {
        if lowerer.vars.contains_key(lname)
            || copied_scope_local.as_ref() == Some(lname)
            || stripped_depth_local.as_ref() == Some(lname)
        {
            continue;
        }
        let r = reads.get(lname).copied().unwrap_or(0);
        let w = writes.get(lname).copied().unwrap_or(0);
        if r + w == 0 {
            continue;
        }
        let slot = lowerer.alloc_slot_for_type(lty)?;
        if let T::Ref(ty_name, Nullable::False) = lty {
            if r > 0 && !first_top_level_touch_is_set(rest, lname) {
                prologue.extend([
                    W::RefNull(T::ref_null(ty_name.as_str())),
                    W::LocalSet(slot.clone()),
                ]);
            }
            lowerer
                .vars
                .insert(lname.clone(), CommittedVar::SlotNonNull(slot));
        } else {
            if r > 0 && !first_top_level_touch_is_set(rest, lname) {
                let zero_op = match lty {
                    T::F64 => W::F64Const(0.0),
                    T::I32 => W::I32Const(0),
                    T::Anyref => W::ref_null_any(),
                    T::Ref(ty_name, Nullable::True) => W::RefNull(T::ref_null(ty_name.as_str())),
                    _ => return None,
                };
                prologue.extend([zero_op, W::LocalSet(slot.clone())]);
            }
            lowerer.vars.insert(lname.clone(), CommittedVar::Slot(slot));
        }
    }

    // If `rest` has only a single final `W::Return` at top-level (`!has_nested_return`),
    // strip that trailing `W::Return` so we emit flat instructions ending in `LocalSet(result_local)`
    // with no wrapper `Block`, letting `object_cse::sroa` see returned literals directly!
    let (flat_slice, needs_fallthrough_set) = if !has_nested_return {
        match rest.split_last() {
            Some((W::Return, before)) => (before, true),
            _ => (rest, end_stack == Some(1)),
        }
    } else {
        (rest, end_stack == Some(1))
    };

    let mut out = prologue;
    if has_nested_return {
        let exit_lbl: Name = format!("$fs_cinl_exit_{}_{}", site_id, inline_depth).into();
        lowerer.exit_label = Some(exit_lbl.clone());
        let mut inner = Vec::new();
        lowerer.lower_list(flat_slice, &mut inner)?;
        if needs_fallthrough_set {
            inner.push(W::LocalSet(result_local.clone()));
        }
        out.push(W::block(exit_lbl, Signature::default(), inner));
    } else {
        lowerer.lower_list(flat_slice, &mut out)?;
        if needs_fallthrough_set {
            out.push(W::LocalSet(result_local.clone()));
        }
    }

    for (gc_slot, gc_ty) in &lowerer.gc_clears {
        out.extend([W::RefNull(gc_ty.clone()), W::LocalSet(gc_slot.clone())]);
    }

    if prime_reads && !is_scope_free_lowered(&out) {
        return None;
    }

    fn count_inl_clear_insns(list: &[W]) -> usize {
        let mut n = 0usize;
        let mut i = 0usize;
        while i < list.len() {
            if i + 1 < list.len()
                && matches!(list[i], W::RefNull(_))
                && matches!(&list[i + 1], W::LocalSet(l) if l.starts_with("$fs_inl_"))
            {
                n += 2;
                i += 2;
                continue;
            }
            crate::late_cleanup::for_each_list(&list[i], |child| {
                n += count_inl_clear_insns(child);
            });
            i += 1;
        }
        n
    }
    let clear_insns = count_inl_clear_insns(&out);
    let total_out_insns = crate::global_records::instruction_count(&out);
    let semantic_insns = total_out_insns.saturating_sub(clear_insns);
    if inline_depth == 0 {
        let max_callee = if in_loop {
            MAX_COMMITTED_IN_LOOP_INSNS
        } else {
            MAX_COMMITTED_OUT_OF_LOOP_INSNS
        };
        let max_growth = if in_loop {
            MAX_COMMITTED_IN_LOOP_GROWTH
        } else {
            MAX_COMMITTED_OUT_OF_LOOP_GROWTH
        };
        let xm_fits = prime_reads
            && caller_insns < LARGE_CALLER_MAX_INSNS
            && semantic_insns <= TINY_COMMITTED_CALLEE_INSNS + 16
            && grown + semantic_insns <= max_growth;
        let normal_fits = semantic_insns <= max_callee
            && grown + semantic_insns <= max_growth
            && caller_insns + semantic_insns <= MAX_CALLER_INSNS;
        if !normal_fits && !xm_fits {
            return None;
        }
    } else if semantic_insns > MAX_COMMITTED_OUT_OF_LOOP_INSNS {
        return None;
    }

    let callee_needs_budget = stripped_depth_local.is_some()
        || callee
            .locals
            .contains_key(tarnik_ast::NameText::new(crate::call_protocol::LEVEL));

    Some(Inlined {
        body: out,
        added_insns: semantic_insns,
        locals: lowerer.locals,
        check_budget: callee_needs_budget,
    })
}

/// Post-`call_protocol` bottom-up pass that inlines:
/// 1. Direct `call $fs_scalar_body_<target>` sites inside loops (such as the
///    guarded callback loop sites emitted by `intrinsics::lower_array_callback_loops`).
/// 2. Remaining monomorphic guarded direct-call sites (`arrow_this` arrows and
///    2-level transitive chains) in user program functions.
pub(crate) fn inline_committed_direct_sites(
    module: &mut WatModule,
    program: Option<&BTreeSet<String>>,
    temp_bodies: &std::collections::HashSet<String>,
    allow_guarded_sites: bool,
) -> usize {
    if !committed_inline_enabled() {
        return 0;
    }
    let allow_guarded_sites = allow_guarded_sites && !crate::tier2::enabled();
    let is_user_fn = |name: &str| -> bool {
        if module.is_frozen(name) || temp_bodies.contains(name) {
            return false;
        }
        if name == "init" && !temp_bodies.is_empty() {
            return false;
        }
        if let Some(prog) = program {
            prog.contains(name)
                || prog.contains(crate::call_protocol::program_function(name))
                || crate::late_cleanup::is_program_function(name, program)
        } else {
            name == "init"
                || name.starts_with("fs_scalar_body_")
                || name.starts_with("fs_async_")
                || module.function_tables.values().any(|t| {
                    t.functions
                        .iter()
                        .any(|e| e.trim_start_matches('$') == name)
                })
        }
    };

    // Order smaller/leaf-like scalar bodies before larger callers so 2-level
    // chains collapse in a single bottom-up pass.
    let mut caller_names: Vec<(usize, String)> = module
        .own_function_values()
        .filter(|f| is_user_fn(f.name.as_str()))
        .map(|f| {
            (
                crate::global_records::instruction_count(&f.body.borrow()),
                f.name.to_string(),
            )
        })
        .collect();
    caller_names.sort_by_key(|(sz, _)| *sz);

    struct DirectCtx<'a> {
        module: &'a WatModule,
        caller_name: &'a str,
        temp_bodies: &'a std::collections::HashSet<String>,
        allow_guarded_sites: bool,
        caller_insns: usize,
        caller_start: usize,
        site_id: usize,
        locals: ScratchLocals,
        needs_direct_callee: bool,
        needs_direct_result: bool,
        inlined_sites: usize,
    }

    fn touches_param0(callee: &WatFunction) -> bool {
        let Some(p0) = callee.params.first().and_then(|(n, _)| n.as_ref()) else {
            return true;
        };
        fn check_reads(list: &[W], target: &Name) -> bool {
            for w in list {
                match w {
                    W::LocalGet(l) | W::LocalTee(l) if l == target => return true,
                    W::Identifier(s) if s.contains(target.as_str()) => return true,
                    _ => {
                        let mut found = false;
                        crate::late_cleanup::for_each_list(w, |child| {
                            if !found && check_reads(child, target) {
                                found = true;
                            }
                        });
                        if found {
                            return true;
                        }
                    }
                }
            }
            false
        }
        let Ok(body) = callee.body.try_borrow() else {
            return true;
        };
        // Ignore a dead prologue copy `local.get $param_scope; local.set $scope` when `$scope` is never read.
        for idx in 0..body.len().min(10) {
            if let Some([W::LocalGet(g), W::LocalSet(sc)]) = body.get(idx..idx + 2)
                && g == p0
                && sc != p0
            {
                return check_reads(&body[..idx], p0)
                    || check_reads(&body[idx + 2..], p0)
                    || check_reads(&body[idx + 2..], sc);
            }
        }
        check_reads(&body, p0)
    }

    fn parse_direct_scalar_arm<'a>(
        module: &WatModule,
        direct: &'a [W],
    ) -> Option<(usize, &'a str, Vec<&'a [W]>)> {
        let head_len = if matches!(
            direct.get(..4),
            Some([W::GlobalGet(g0), W::I64Const(1), W::I64Add, W::GlobalSet(g1)])
                if g0 == "$fs_feedback_hits" && g1 == "$fs_feedback_hits"
        ) {
            4
        } else {
            0
        };
        let [.., W::Call(target), W::LocalSet(res)] = direct else {
            return None;
        };
        if res != DIRECT_RESULT {
            return None;
        }
        let bare = target.strip_prefix('$')?;
        if !bare.starts_with("fs_scalar_body_") || direct.len() < head_len + 2 {
            return None;
        }
        let operand_region = &direct[head_len..direct.len() - 2];
        let slices = crate::call_protocol::operand_slices(module, operand_region, 8)?;
        if slices[0] != [W::local_get(DIRECT_CALLEE), W::struct_get("$Function", "$scope")] {
            return None;
        }
        Some((head_len, bare, slices))
    }

    fn rewrite_direct_list(list: &mut Vec<W>, in_loop: bool, ctx: &mut DirectCtx<'_>) {
        let dummy_callee = [W::local_get(DIRECT_CALLEE)];
        let mut at = 0usize;
        while at < list.len() {
            // 1. Direct `call $fs_scalar_body_<target>` inside a loop (e.g. lowered Array HOF callback!).
            if in_loop
                && let W::Call(target) = &list[at]
                && let Some(bare) = target.strip_prefix('$')
                && bare.starts_with("fs_scalar_body_")
                && bare != ctx.caller_name
                && !ctx.temp_bodies.contains(bare)
                && let Some(callee_fn) = ctx.module.get_function(bare)
                && let Some(slices) =
                    crate::call_protocol::operand_slices(ctx.module, &list[..at], 8)
            {
                let total_len: usize = slices.iter().map(|s| s.len()).sum();
                let start = at - total_len;
                let grown = ctx.caller_insns.saturating_sub(ctx.caller_start);
                // First try speculative unboxed lowering if `callee_fn` never touches `$param_scope`
                // (so `DIRECT_CALLEE` does not need to hold the closure).
                let spec = (!touches_param0(callee_fn))
                    .then(|| {
                        let args = [
                            &dummy_callee[..],
                            slices[1],
                            slices[2],
                            slices[3],
                            slices[4],
                            slices[5],
                            slices[6],
                            slices[7],
                        ];
                        try_inline_speculative(
                            ctx.module,
                            callee_fn,
                            &args,
                            false,
                            ctx.caller_insns,
                            grown,
                            ctx.site_id,
                            false,
                        )
                        .map(|(inl, _)| inl)
                    })
                    .flatten();

                if let Some(inlined) = spec {
                    let orig_call: Vec<W> = list[start..=at]
                        .iter()
                        .cloned()
                        .chain([W::local_set(DIRECT_RESULT)])
                        .collect();
                    let mut fast = inlined.body;
                    fast.push(W::br(DONE_LABEL));
                    let mut checked_body =
                        vec![W::block(BAIL_LABEL, Signature::default(), fast)];
                    checked_body.extend(orig_call);
                    let rep = vec![
                        W::block(DONE_LABEL, Signature::default(), checked_body),
                        W::local_get(DIRECT_RESULT),
                    ];
                    list.splice(start..=at, rep);
                    ctx.caller_insns += inlined.added_insns + FALLBACK_INSNS;
                    ctx.locals.merge(inlined.locals);
                    ctx.needs_direct_result = true;
                    ctx.site_id += 1;
                    ctx.inlined_sites += 1;
                    at = start + 2;
                    continue;
                }

                if let Some(inlined) = try_inline_committed(
                    ctx.module,
                    callee_fn,
                    &slices,
                    Some(slices[0]),
                    ctx.caller_insns,
                    grown,
                    ctx.site_id,
                    false,
                    0,
                    true,
                ) {
                    let mut rep = inlined.body;
                    let end_idx = if let Some(W::LocalSet(dst)) = list.get(at + 1)
                        && dst != DIRECT_RESULT
                    {
                        let dst_cloned = dst.clone();
                        rep.extend([
                            W::local_get(DIRECT_RESULT),
                            W::LocalSet(dst_cloned),
                            W::ref_null_any(),
                            W::local_set(DIRECT_RESULT),
                        ]);
                        at + 1
                    } else {
                        rep.push(W::local_get(DIRECT_RESULT));
                        at
                    };
                    let rep_len = rep.len();
                    list.splice(start..=end_idx, rep);
                    ctx.caller_insns += inlined.added_insns;
                    ctx.locals.merge(inlined.locals);
                    ctx.needs_direct_result = true;
                    ctx.site_id += 1;
                    ctx.inlined_sites += 1;
                    at = start + rep_len;
                    continue;
                }
            }

            // 2. Un-inlined monomorphic `inline_target` block `(block $fs_target_checked (block $fs_other_target ...))`
            //    (e.g. `arrow_this` arrows or 2-level committed helpers).
            if ctx.allow_guarded_sites
                && ctx.caller_insns < MAX_CALLER_INSNS
                && let W::Block {
                    label,
                    instructions,
                    ..
                } = &list[at]
                && label == DONE_LABEL
            {
                let mut outer = instructions.borrow_mut();
                if let Some(W::Block {
                    label: miss_lbl,
                    instructions: inner_rc,
                    ..
                }) = outer.first_mut()
                    && miss_lbl == crate::call_protocol::INLINE_TARGET_MISS
                {
                    let mut inner = inner_rc.borrow_mut();
                    let already_inlined = inner.iter().any(|w| {
                        matches!(w, W::Block { label: b, .. } if b == BAIL_LABEL)
                    });
                    let is_poly = inner
                        .iter()
                        .any(|w| matches!(w, W::LocalGet(l) if l == "$fs_poly_code"));
                    if !already_inlined && !is_poly {
                        let matched = (|| -> Option<(Vec<W>, usize, ScratchLocals)> {
                            let (W::Br(done), body_without_br) = inner.split_last()? else {
                                return None;
                            };
                            if done != DONE_LABEL {
                                return None;
                            }
                            let last_br_if = body_without_br.iter().rposition(|w| {
                                matches!(w, W::BrIf(l) if l == crate::call_protocol::INLINE_TARGET_MISS)
                            })?;
                            let guard_end = last_br_if + 1;
                            let already_has_budget = matches!(
                                body_without_br.get(guard_end.saturating_sub(4)..guard_end),
                                Some([W::GlobalGet(b), W::I32Const(0), W::I32LeS, W::BrIf(_)])
                                    if b == "$fs_call_budget"
                            );
                            let direct_part = &body_without_br[guard_end..];
                            let (head_len, bare, slices) =
                                parse_direct_scalar_arm(ctx.module, direct_part)?;
                            if bare == ctx.caller_name || ctx.temp_bodies.contains(bare) {
                                return None;
                            }
                            let callee_fn = ctx.module.get_function(bare)?;
                            let args = [
                                &dummy_callee[..],
                                slices[1],
                                slices[2],
                                slices[3],
                                slices[4],
                                slices[5],
                                slices[6],
                                slices[7],
                            ];
                            let grown = ctx.caller_insns.saturating_sub(ctx.caller_start);
                            let (inlined, added_cost) = if let Some((inl, _)) =
                                try_inline_speculative(
                                    ctx.module,
                                    callee_fn,
                                    &args,
                                    false,
                                    ctx.caller_insns,
                                    grown,
                                    ctx.site_id,
                                    false,
                                )
                            {
                                let cost = inl.added_insns + FALLBACK_INSNS;
                                (inl, cost)
                            } else {
                                let inl = try_inline_committed(
                                    ctx.module,
                                    callee_fn,
                                    &args,
                                    None,
                                    ctx.caller_insns,
                                    grown,
                                    ctx.site_id,
                                    false,
                                    0,
                                    in_loop,
                                )?;
                                let cost = inl.added_insns;
                                (inl, cost)
                            };
                            let mut new_inner = body_without_br[..guard_end].to_vec();
                            if inlined.check_budget && !already_has_budget {
                                new_inner.extend([
                                    W::global_get("$fs_call_budget"),
                                    W::i32_const(0),
                                    W::I32LeS,
                                    W::br_if(crate::call_protocol::INLINE_TARGET_MISS),
                                ]);
                            }
                            new_inner.extend_from_slice(&direct_part[..head_len]);
                            let mut fast = inlined.body;
                            fast.push(W::br(DONE_LABEL));
                            new_inner.push(W::block(BAIL_LABEL, Signature::default(), fast));
                            new_inner.extend_from_slice(&direct_part[head_len..]);
                            new_inner.push(W::br(DONE_LABEL));
                            Some((new_inner, added_cost, inlined.locals))
                        })();
                        if let Some((new_inner, added_insns, locals)) = matched {
                            *inner = new_inner;
                            ctx.caller_insns += added_insns;
                            ctx.locals.merge(locals);
                            ctx.needs_direct_callee = true;
                            ctx.needs_direct_result = true;
                            ctx.site_id += 1;
                            ctx.inlined_sites += 1;
                            at += 1;
                            continue;
                        }
                    }
                }
            }

            // 3. Guarded `call $guard; local.tee $fs_direct_callee; ref.test nullref; if generic else direct`
            //    (in-loop up to `MAX_CALLER_INSNS`, or out-of-loop in small helper callers `<= NON_LOOP_COMMITTED_CALLER_INSNS`).
            if ctx.allow_guarded_sites
                && ctx.caller_insns < MAX_CALLER_INSNS
                && (in_loop || ctx.caller_insns <= NON_LOOP_COMMITTED_CALLER_INSNS)
                && at + 4 <= list.len()
                && let [
                    W::Call(guard),
                    W::LocalTee(dc),
                    W::RefTest(T::NullRef),
                    W::If {
                        r#else: Some(direct_rc),
                        ..
                    },
                ] = &list[at..at + 4]
                && dc == DIRECT_CALLEE
                && matches!(
                    guard.as_str(),
                    "$fs_direct_target"
                        | "$fs_local_direct_target"
                        | "$fs_local_direct_agnostic_target"
                        | "$fs_local_method_target"
                        | "$fs_local_method_agnostic_target"
                )
            {
                let matched = (|| -> Option<(Vec<W>, bool, usize, ScratchLocals)> {
                    let direct_borrow = direct_rc.borrow();
                    let (head_len, bare, slices) =
                        parse_direct_scalar_arm(ctx.module, &direct_borrow)?;
                    if bare == ctx.caller_name || ctx.temp_bodies.contains(bare) {
                        return None;
                    }
                    let callee_fn = ctx.module.get_function(bare)?;
                    let args = [
                        &dummy_callee[..],
                        slices[1],
                        slices[2],
                        slices[3],
                        slices[4],
                        slices[5],
                        slices[6],
                        slices[7],
                    ];
                    let grown = ctx.caller_insns.saturating_sub(ctx.caller_start);
                    let (inlined, added_cost) = if let Some((inl, _)) = try_inline_speculative(
                        ctx.module,
                        callee_fn,
                        &args,
                        false,
                        ctx.caller_insns,
                        grown,
                        ctx.site_id,
                        false,
                    ) {
                        let cost = inl.added_insns + FALLBACK_INSNS;
                        (inl, cost)
                    } else {
                        let inl = try_inline_committed(
                            ctx.module,
                            callee_fn,
                            &args,
                            None,
                            ctx.caller_insns,
                            grown,
                            ctx.site_id,
                            false,
                            0,
                            in_loop,
                        )?;
                        let cost = inl.added_insns;
                        (inl, cost)
                    };
                    let mut fast = inlined.body;
                    fast.push(W::br(DONE_LABEL));
                    let mut done_body = vec![W::block(BAIL_LABEL, Signature::default(), fast)];
                    done_body.extend_from_slice(&direct_borrow[head_len..]);
                    let mut new_direct = direct_borrow[..head_len].to_vec();
                    new_direct.push(W::block(DONE_LABEL, Signature::default(), done_body));
                    Some((
                        new_direct,
                        inlined.check_budget,
                        added_cost,
                        inlined.locals,
                    ))
                })();
                if let Some((new_direct, check_budget, added_insns, locals)) = matched {
                    if let W::If {
                        r#else: Some(direct_rc),
                        ..
                    } = &list[at + 3]
                    {
                        *direct_rc.borrow_mut() = new_direct;
                    }
                    let mut step = 4;
                    if check_budget {
                        list.splice(
                            at + 3..at + 3,
                            [
                                W::global_get("$fs_call_budget"),
                                W::i32_const(0),
                                W::I32LeS,
                                W::I32Or,
                            ],
                        );
                        step += 4;
                    }
                    ctx.caller_insns += added_insns;
                    ctx.locals.merge(locals);
                    ctx.needs_direct_callee = true;
                    ctx.needs_direct_result = true;
                    ctx.site_id += 1;
                    ctx.inlined_sites += 1;
                    at += step;
                    continue;
                }
            }

            let nested_loop = in_loop || matches!(&list[at], W::Loop { .. });
            match &list[at] {
                W::Block { label, .. } if label == DONE_LABEL => {}
                W::Try { try_block, .. } => {
                    rewrite_direct_list(&mut try_block.borrow_mut(), in_loop, ctx);
                }
                W::If { then, r#else } if !in_loop => {
                    let arm_exits = |mut arm: &[W]| {
                        while arm.len() >= 2
                            && matches!(arm[arm.len() - 2], W::I32Const(_))
                            && matches!(arm[arm.len() - 1], W::Drop)
                        {
                            arm = &arm[..arm.len() - 2];
                        }
                        matches!(
                            arm.last(),
                            Some(W::Return | W::ReturnCall(_) | W::Throw(_))
                        )
                    };
                    let then_exits = arm_exits(&then.borrow());
                    let else_exits = r#else.as_ref().is_some_and(|e| arm_exits(&e.borrow()));
                    if !then_exits || else_exits {
                        rewrite_direct_list(&mut then.borrow_mut(), false, ctx);
                    }
                    if let Some(other) = r#else
                        && (!else_exits || then_exits)
                    {
                        rewrite_direct_list(&mut other.borrow_mut(), false, ctx);
                    }
                }
                other => {
                    crate::late_cleanup::for_each_list(other, |child| {
                        rewrite_direct_list(child, nested_loop, ctx);
                    });
                }
            }
            at += 1;
        }
    }

    let mut total_inlined = 0usize;
    for (_, caller_name) in caller_names {
        let Some(caller_fn) = module.get_function(&caller_name) else {
            continue;
        };
        let start_insns = crate::global_records::instruction_count(&caller_fn.body.borrow());
        let mut body_clone = tarnik_ast::deep_clone_instructions(&caller_fn.body.borrow());
        let mut ctx = DirectCtx {
            module,
            caller_name: &caller_name,
            temp_bodies,
            allow_guarded_sites,
            caller_insns: start_insns,
            caller_start: start_insns,
            site_id: 20_000,
            locals: ScratchLocals::default(),
            needs_direct_callee: false,
            needs_direct_result: false,
            inlined_sites: 0,
        };
        rewrite_direct_list(&mut body_clone, false, &mut ctx);
        if ctx.inlined_sites != 0 {
            let locals = ctx.locals;
            let sites = ctx.inlined_sites;
            let need_dc = ctx.needs_direct_callee;
            let need_dr = ctx.needs_direct_result;
            let caller_mut = module.get_function_mut(&caller_name).unwrap();
            caller_mut.set_body(body_clone);
            locals.install(caller_mut);
            if need_dc {
                caller_mut.add_local_exact(DIRECT_CALLEE, T::ref_null("$Function"));
            }
            if need_dr {
                caller_mut.add_local_exact(DIRECT_RESULT, T::Anyref);
            }
            total_inlined += sites;
        }
    }
    total_inlined
}

fn slice_mentions_bail_label(list: &[W], label: &str) -> bool {
    for w in list {
        match w {
            W::Br(l) | W::BrIf(l) if l.as_str() == label => return true,
            W::Identifier(s) if s.contains(label) => return true,
            _ => {
                let mut found = false;
                crate::late_cleanup::for_each_list(w, |child| {
                    if !found && slice_mentions_bail_label(child, label) {
                        found = true;
                    }
                });
                if found {
                    return true;
                }
            }
        }
    }
    false
}

/// After `object_cse::sroa::run` (or before `chain::finish` for non-aggregate
/// committed sites): strip unreachable fallback calls after
/// `(block $fs_inl_bail <fast> (br $fs_target_checked))` when `<fast>` has zero
/// branches targeting `$fs_inl_bail`.
pub(crate) fn strip_dead_inl_bails(module: &mut WatModule, keep_aggregate_producers: bool) {
    fn has_producer_tail(fast: &[W]) -> bool {
        fast.iter().any(|w| match w {
            W::ArrayNewFixed(ty, _) if ty == "$PropertyValuesArray" || ty == "$AnyrefArray" => true,
            W::Call(c)
                if matches!(
                    c.as_str(),
                    "$fs_iterator_result"
                        | "$create_object_literal"
                        | "$create_object"
                        | "$create_array"
                ) =>
            {
                true
            }
            _ => false,
        })
    }

    fn strip_in_list(list: &mut Vec<W>, keep_producers: bool) {
        let mut i = 0;
        while i < list.len() {
            crate::late_cleanup::for_each_list(&mut list[i], |child| {
                strip_in_list(child, keep_producers);
            });
            if let W::Block { label, instructions, .. } = &list[i]
                && (label == crate::call_protocol::INLINE_TARGET_MISS
                    || label == DONE_LABEL
                    || label.ends_with("_fs_other_target")
                    || label.ends_with("_fs_target_checked"))
            {
                let mut body = instructions.borrow_mut();
                if let Some(bail_idx) = body.iter().position(|w| {
                    matches!(w, W::Block { label: bl, .. } if bl == BAIL_LABEL || bl.ends_with("_fs_inl_bail"))
                }) {
                    let unwrap_fast = if let W::Block {
                        label: bail_lbl,
                        instructions: fast_rc,
                        ..
                    } = &body[bail_idx]
                    {
                        let fast_ref = fast_rc.borrow();
                        if matches!(
                            fast_ref.last(),
                            Some(W::Br(d)) if d == DONE_LABEL || d == label || d.ends_with("_fs_target_checked")
                        ) && !slice_mentions_bail_label(&fast_ref, bail_lbl.as_str())
                            && (!keep_producers || !has_producer_tail(&fast_ref))
                        {
                            Some(fast_ref.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(fast_ops) = unwrap_fast {
                        body.truncate(bail_idx);
                        body.extend(fast_ops);
                    }
                }
            }
            i += 1;
        }
    }

    for func in module.own_function_values() {
        strip_in_list(&mut func.body.borrow_mut(), keep_aggregate_producers);
    }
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
        assert!(
            !add_caller.contains("call $fs_scalar_body_leafAdd"),
            "proven non-bailing leafAdd should strip unreachable direct bailout:\n{add_caller}"
        );

        let clamp_caller = function_wat(&wat, "$fs_scalar_body_runClamp");
        assert!(clamp_caller.contains("f64.lt") && clamp_caller.contains("f64.gt"), "clamp should inline f64.lt/gt:\n{clamp_caller}");

        let prop_caller = function_wat(&wat, "$fs_scalar_body_runProp");
        assert!(prop_caller.contains("$PropertyShape") || prop_caller.contains("array.get $PropertyValuesArray"), "getX should inline compact property read:\n{prop_caller}");
        assert!(
            prop_caller.contains("call $fs_scalar_body_getX"),
            "bailable getX must keep direct scalar body bailout:\n{prop_caller}"
        );
    }

    #[test]
    fn committed_impure_helpers_and_array_callbacks_inline_cleanly() {
        let source = r#"
            function bumpPoint(p, d) {
                p.x = p.x + d;
                return { x: p.x, ok: p.x > 0 };
            }
            function stepChain(p, d) {
                const r = bumpPoint(p, d);
                p.y = p.y + (r.ok ? 1 : 0);
                return r.x + p.y;
            }
            function runImpure(arr) {
                const p = { x: 0, y: 0 };
                let s = 0;
                for (let i = 0; i < 10; i++) s += stepChain(p, i);
                const mapped = arr.map(v => v * 2 + 1);
                return s + mapped[0] + mapped[1] + mapped[2];
            }
            print(runImpure([3, 4, 5]));
        "#;
        let artifact = crate::compile_javascript(source).unwrap();
        assert_eq!(crate::execute_javascript(&artifact.wasm).unwrap(), "237\n");
        let wat = wasmprinter::print_bytes(&artifact.wasm).unwrap();
        let caller = function_wat(&wat, "$fs_scalar_body_runImpure");
        assert!(
            !caller.contains("call $fs_scalar_body_stepChain")
                && !caller.contains("call $fs_scalar_body_bumpPoint")
                && caller.contains("f64.mul"),
            "runImpure should inline 2-level impure helper chain without residual direct calls and unbox map arrow:\n{caller}\n--- bumpPoint ---\n{}\n--- stepChain ---\n{}",
            function_wat(&wat, "$fs_scalar_body_bumpPoint"),
            function_wat(&wat, "$fs_scalar_body_stepChain"),
        );
        assert!(
            caller.contains("array.get $AnyrefArray")
                && caller.contains("array.set $AnyrefArray"),
            "runImpure should lower arr.map(v => v * 2 + 1) into a guarded inline loop:\n{caller}"
        );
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
