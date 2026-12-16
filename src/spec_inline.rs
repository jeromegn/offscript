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
//!    popping its own operands (rejecting with `None` otherwise).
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

/// Maximum Wasm AST instructions in a callee scalar body (after prologue stripping)
/// eligible for inlining.
pub(crate) const MAX_CALLEE_INSNS: usize = 96;
/// Maximum Wasm AST instructions in a caller after inlining a leaf site.
/// Kept well below `global_records::INLINE_CALLER_SIZE` (700) so callers retain
/// headroom under Wasmtime's 2,000-value inlining sum threshold.
pub(crate) const MAX_CALLER_INSNS: usize = 450;
/// Accounting allowance for the cold direct fallback call emitted after `$fs_inl_bail`.
pub(crate) const FALLBACK_INSNS: usize = 12;
/// A caller this large is already far past Wasmtime's inlining sum threshold,
/// so growing it cannot cost it a runtime helper's inlining: it may still
/// take tiny leaves (`TINY_CALLEE_INSNS`, such as a predicate
/// `null != x && x.k === void 0`), up to `LARGE_CALLER_GROWTH` instructions
/// in all, while it stays below `LARGE_CALLER_MAX_INSNS`.
pub(crate) const LARGE_CALLER_MIN_INSNS: usize = 1200;
pub(crate) const LARGE_CALLER_MAX_INSNS: usize = 8000;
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
const INL_F: [&str; 4] = ["$fs_inl_f0", "$fs_inl_f1", "$fs_inl_f2", "$fs_inl_f3"];
const INL_R: [&str; 6] = ["$fs_inl_r0", "$fs_inl_r1", "$fs_inl_r2", "$fs_inl_r3", "$fs_inl_r4", "$fs_inl_r5"];
const INL_I: [&str; 4] = ["$fs_inl_i0", "$fs_inl_i1", "$fs_inl_i2", "$fs_inl_i3"];

pub(crate) fn enabled() -> bool {
    std::env::var_os("OFFSCRIPT_SPEC_INLINE").as_deref() != Some(std::ffi::OsStr::new("0"))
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

fn parse_const_number(name: &str) -> Option<f64> {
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

/// Collect write counts for every local in `list` and reject forbidden
/// control-flow or raw instructions up front.
fn scan_writes(
    list: &[W],
    depth: usize,
    writes: &mut HashMap<Name, (usize, usize)>, // (total_writes, nested_writes)
) -> bool {
    for w in list {
        match w {
            W::Loop { .. }
            | W::Try { .. }
            | W::ReturnCall(_)
            | W::CallIndirect { .. }
            | W::CallRef(_)
            | W::Throw(_)
            | W::Identifier(_)
            | W::StructSet(_, _)
            | W::ArraySet(_)
            | W::GlobalSet(_)
            | W::I32Store(_)
            | W::I64Store(_)
            | W::F64Store(_) => return false,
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

struct Lowerer<'a> {
    box_number: &'static str,
    split: bool,
    site_id: usize,
    vars: HashMap<Name, Var>,
    callee: &'a WatFunction,
    writes: HashMap<Name, (usize, usize)>,
    locals: ScratchLocals,
    initialized: BTreeSet<Name>,
    init_code: Vec<W>,
    active_labels: BTreeSet<Name>,
    dense_reads: usize,
}

impl<'a> Lowerer<'a> {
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

    fn emit_compact_property_read(&mut self, target: SVal, site: W) -> Option<Vec<W>> {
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
                match stack.pop()? {
                    SVal::PairNull => {}
                    _ => return None,
                }
                let v = stack.pop()?;
                self.to_num(v)
            }
            _ => None,
        }
    }

    fn lower_call(&mut self, name: &str, stack: &mut Vec<SVal>) -> Option<()> {
        match name {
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
            "$fs_loose_nullish" | "$fs_local_loose_nullish" | "$fs_typeof_is_function" | "$fs_local_typeof_is_function"
            | "$fs_typeof_is_object" | "$fs_local_typeof_is_object" | "$fs_typeof_is_undefined"
            | "$fs_local_typeof_is_undefined" | "$is_string" | "$fs_local_is_string" => {
                let v = stack.pop()?;
                let mut code = self.to_any(v)?;
                code.push(W::call(name));
                stack.push(SVal::Bool(code));
                return Some(());
            }
            // The same with a constant kind (`typeof x === "string"`,
            // `x === true`).
            "$fs_is_immediate" | "$fs_local_is_immediate" | "$fs_typeof_is" | "$fs_local_typeof_is" => {
                let kind = match stack.pop()? {
                    SVal::SiteOp(op @ W::I32Const(_)) => op,
                    _ => return None,
                };
                let v = stack.pop()?;
                let mut code = self.to_any(v)?;
                code.extend([kind, W::call(name)]);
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
            "$fs_read_named_property_at" | "$fs_unit_read_at" => {
                let site = match stack.pop()? {
                    SVal::SiteOp(op) => op,
                    _ => return None,
                };
                match stack.pop()? {
                    SVal::SiteOp(_) => {}
                    _ => return None,
                }
                let target = stack.pop()?;
                let code = self.emit_compact_property_read(target, site)?;
                stack.push(SVal::Any(code));
                return Some(());
            }
            "$fs_property_split_at" | "$fs_unit_split_at" => {
                let site = match stack.pop()? {
                    SVal::SiteOp(op) => op,
                    _ => return None,
                };
                match stack.pop()? {
                    SVal::SiteOp(_) => {}
                    _ => return None,
                }
                let target = stack.pop()?;
                let any_code = self.emit_compact_property_read(target, site)?;
                let num_code = self.to_num(SVal::Any(any_code))?;
                stack.push(SVal::Num(num_code));
                stack.push(SVal::PairNull);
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
        if let Some(rest) = name.strip_prefix("$fs_pair_") {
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
            if matches!(list[i], W::I32Const(_)) && matches!(list.get(i + 1), Some(W::Drop)) {
                i += 2;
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
                        return None;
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
                        Var::LocalAny(slot) => {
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
                    } else if name.starts_with("$fs_constant_string_") || name == "$global_this" {
                        stack.push(SVal::Any(vec![W::global_get(name)]));
                    } else {
                        return None;
                    }
                }
                W::RefNull(T::Anyref) => stack.push(SVal::Any(vec![W::ref_null_any()])),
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
                W::StructGet(ty, field)
                    if matches!(
                        (ty.as_str(), field.as_str()),
                        ("$Scope", "$entries" | "$parent")
                            | ("$Cell", "$value")
                            | ("$Number", "$value")
                    ) =>
                {
                    let v = stack.pop()?;
                    if ty == "$Number" && field == "$value" {
                        let n = self.to_num(v)?;
                        stack.push(SVal::Num(n));
                    } else {
                        let SVal::Ref(have, mut ops) = v else { return None; };
                        if have != *ty {
                            return None;
                        }
                        ops.push(W::struct_get(ty, field));
                        match (ty.as_str(), field.as_str()) {
                            ("$Scope", "$entries") => stack.push(SVal::Ref("$EntriesArray".into(), ops)),
                            ("$Scope", "$parent") => stack.push(SVal::Ref("$Scope".into(), ops)),
                            _ => stack.push(SVal::Any(ops)),
                        }
                    }
                }
                W::ArrayGet(ty) if ty == "$EntriesArray" => {
                    let idx = stack.pop()?;
                    let arr = stack.pop()?;
                    let SVal::Ref(have, mut ops) = arr else { return None; };
                    if have != "$EntriesArray" {
                        return None;
                    }
                    ops.extend(self.to_i32(idx)?);
                    ops.push(W::array_get("$EntriesArray"));
                    stack.push(SVal::Any(ops));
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
                W::RefCast(ty)
                    if *ty == T::r#ref("$Cell")
                        || *ty == T::r#ref("$Scope")
                        || *ty == T::r#ref("$EntriesArray")
                        || *ty == T::r#ref("$Number")
                        || *ty == T::r#ref("i31") =>
                {
                    let v = stack.pop()?;
                    if *ty == T::r#ref("$Number") {
                        let n = self.to_num(v)?;
                        stack.push(SVal::Num(n));
                    } else if *ty == T::r#ref("i31") {
                        let mut ops = self.to_any(v)?;
                        ops.push(W::RefCast(ty.clone()));
                        stack.push(SVal::I31(ops));
                    } else {
                        let mut ops = self.to_any(v)?;
                        ops.push(W::RefCast(ty.clone()));
                        let target_name = if *ty == T::r#ref("$Cell") {
                            "$Cell"
                        } else if *ty == T::r#ref("$EntriesArray") {
                            "$EntriesArray"
                        } else {
                            "$Scope"
                        };
                        stack.push(SVal::Ref(target_name.into(), ops));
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
                            if !stack.is_empty() {
                                return None;
                            }
                            out.extend(ops);
                            out.push(W::Drop);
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
                    if !stack.is_empty() {
                        return None;
                    }
                    let cond_ops = self.to_i32(cond)?;
                    let mut then_out = Vec::new();
                    let then_ret = self.lower_list(&then.borrow(), depth + 1, &mut then_out)?;
                    let (else_out, else_ret) = if let Some(other) = r#else {
                        let mut arm = Vec::new();
                        let ret = self.lower_list(&other.borrow(), depth + 1, &mut arm)?;
                        (Some(arm), ret)
                    } else {
                        (None, false)
                    };
                    out.extend(cond_ops);
                    out.push(W::r#if(then_out, else_out));
                    if then_ret && else_ret {
                        return Some(true);
                    }
                }
                W::Block { label, instructions, .. } => {
                    if !stack.is_empty() {
                        return None;
                    }
                    let inserted = self.active_labels.insert(label.clone());
                    let renamed = format!("$fs_inl_{}_{}", self.site_id, label.trim_start_matches('$'));
                    let mut inner = Vec::new();
                    let lowered_block = self.lower_list(&instructions.borrow(), depth + 1, &mut inner);
                    if inserted {
                        self.active_labels.remove(label);
                    }
                    lowered_block?;
                    out.push(W::block(renamed, Signature::default(), inner));
                }
                W::Br(label) => {
                    if !stack.is_empty() || !self.active_labels.contains(label) {
                        return None;
                    }
                    let renamed = format!("$fs_inl_{}_{}", self.site_id, label.trim_start_matches('$'));
                    out.push(W::br(renamed));
                    return Some(true);
                }
                W::BrIf(label) => {
                    let cond = stack.pop()?;
                    if !stack.is_empty() || !self.active_labels.contains(label) {
                        return None;
                    }
                    let renamed = format!("$fs_inl_{}_{}", self.site_id, label.trim_start_matches('$'));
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
    if !enabled() || (caller_insns >= MAX_CALLER_INSNS && !large_caller(caller_insns)) {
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
    if callee_insns == 0 || callee_insns > MAX_CALLEE_INSNS || !admits(caller_insns, grown, callee_insns, TINY_CALLEE_INSNS) {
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
        box_number,
        split,
        site_id,
        vars,
        callee,
        writes,
        locals,
        initialized: BTreeSet::new(),
        init_code: Vec::new(),
        active_labels: BTreeSet::new(),
        dense_reads: 0,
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
    if added_insns > MAX_CALLEE_INSNS + 24 || !admits(caller_insns, grown, added_insns, TINY_CALLEE_INSNS + 24) {
        return None;
    }
    Some(Inlined {
        body: out,
        added_insns,
        locals: lowerer.locals,
        check_budget: lowerer.dense_reads != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function_wat(wat: &str, prefix: &str) -> String {
        let pos = wat.find(&format!("(func {prefix}")).unwrap_or_else(|| panic!("missing {prefix}"));
        let end = wat[pos + 1..].find("\n  (").map_or(wat.len(), |i| pos + 1 + i);
        wat[pos..end].to_owned()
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
