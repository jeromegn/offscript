//! Enter a callee of another unit from the calling unit itself.
//!
//! A promoted body reaches a function it was not compiled with through the
//! runtime's shared frontend (`fs_call_scalarN`, `fs_call_wide8`): an imported
//! indirect call into a distant runtime module (>2 GiB away in large Next.js /
//! Nuxt apps) that funnels every caller through one megamorphic
//! `call_indirect $fs_scalar_code_table`.
//!
//! With `OFFSCRIPT_CROSS_CALL=trampoline` (or `2`), `expand` rewrites
//! amortized residual calls in promoted units (`>= 4` sites per signature, or
//! loop `wide8` / loop method calls) to compact **unit-local** dispatch
//! trampolines (`$fs_unit_call0..4`, `$fs_unit_call0..4_nullthis`,
//! `$fs_unit_call_wide8`) emitted only for the arities actually amortized in
//! that unit:
//! - caller bodies grow by 0 instructions (`call $fs_call_scalarN` ->
//!   `call $fs_unit_callN`), or shrink by 1 instruction for bare calls whose
//!   receiver is statically `ref.null any` (`call $fs_unit_callN_nullthis`,
//!   which skips the `ref.is_null` / arrow `builtin < 0` branch and loads
//!   `Function.$this` unconditionally);
//! - unit -> runtime indirect import stubs disappear on the `PLAIN` hit path
//!   (direct `call rel32` inside the unit);
//! - the single runtime-wide `call_indirect` BTB hotspot splits per unit.
//!
//! With `OFFSCRIPT_CROSS_CALL=1` (or `inline`), `direct_calls` and `expand`
//! perform the bounded inline 35-instruction site expansion instead.
//!
//! Default (`OFFSCRIPT_CROSS_CALL` unset or `0`) leaves residual calls on the
//! shared frontend: on smaller multi-unit workloads where units sit within
//! direct-call range of the runtime, default-off avoids double-dispatch misses
//! on native/non-`PLAIN` bare calls and keeps `.tier` size growth at `+0.00%`,
//! while `OFFSCRIPT_CROSS_CALL=trampoline` targets >2 GiB multi-hundred-unit
//! Next.js / Nuxt bundles where unit -> runtime import stubs dominate branch
//! mispredictions.
//!
//! There is no target cache. The closure read at the site supplies its code
//! index, scope and (when missing or lexical) receiver, so a different target,
//! an arrow, or a callee promoted later needs no feedback, link cell or
//! recompilation, and nothing here can retain a Function. The conditions are
//! those of `call_arguments::frontend_body`:
//!
//! - the callee is a Function of the running realm, marked `PLAIN`;
//! - the running strictness is its own, or it never reads it (`AGNOSTIC`).
//!
//! Any other value makes the original call, once, with the same operands: it
//! throws for a non-callable, enters another realm, or runs the protocol. A
//! marked callee counts its own call and converts its own sloppy receiver, and
//! an exception passes through as it does through the frontend's tail call.
use super::*;
use tarnik_ast::{Signature, WasmType as T};

/// Sites `expand_inline` rewrites. Each adds about 35 Wasm instructions.
const FUNCTION_SITES: usize = 12;
const UNIT_SITES: usize = 96;

const MISS: &str = "$fs_cross_miss";
const DONE: &str = crate::spec_inline::DONE_LABEL;

const SCALAR_ORIGINALS: [&str; 5] = [
    "$fs_call_scalar0",
    "$fs_call_scalar1",
    "$fs_call_scalar2",
    "$fs_call_scalar3",
    "$fs_call_scalar4",
];
const SCALAR_SPLIT_ORIGINALS: [&str; 5] = [
    "$fs_call_scalar0_split",
    "$fs_call_scalar1_split",
    "$fs_call_scalar2_split",
    "$fs_call_scalar3_split",
    "$fs_call_scalar4_split",
];
const CALLBACK_LOCALS: [&str; 5] = [
    "$fs_unit_callback0",
    "$fs_unit_callback1",
    "$fs_unit_callback2",
    "$fs_unit_callback3",
    "$fs_unit_callback4",
];
const CALLBACK_SPLIT_LOCALS: [&str; 5] = [
    "$fs_unit_callback0_split",
    "$fs_unit_callback1_split",
    "$fs_unit_callback2_split",
    "$fs_unit_callback3_split",
    "$fs_unit_callback4_split",
];
const UNIT_CALLS: [&str; 5] = [
    "$fs_unit_call0",
    "$fs_unit_call1",
    "$fs_unit_call2",
    "$fs_unit_call3",
    "$fs_unit_call4",
];
const UNIT_CALLS_NULLTHIS: [&str; 5] = [
    "$fs_unit_call0_nullthis",
    "$fs_unit_call1_nullthis",
    "$fs_unit_call2_nullthis",
    "$fs_unit_call3_nullthis",
    "$fs_unit_call4_nullthis",
];
const UNIT_CALLS_SPLIT: [&str; 5] = [
    "$fs_unit_call0_split",
    "$fs_unit_call1_split",
    "$fs_unit_call2_split",
    "$fs_unit_call3_split",
    "$fs_unit_call4_split",
];
const UNIT_CALLS_SPLIT_NULLTHIS: [&str; 5] = [
    "$fs_unit_call0_split_nullthis",
    "$fs_unit_call1_split_nullthis",
    "$fs_unit_call2_split_nullthis",
    "$fs_unit_call3_split_nullthis",
    "$fs_unit_call4_split_nullthis",
];
const UNIT_CALL_WIDE8: &str = "$fs_unit_call_wide8";

/// Whether cross-unit call dispatch is enabled (`OFFSCRIPT_CROSS_CALL=trampoline`
/// / `2` for amortized unit-local trampolines, or `OFFSCRIPT_CROSS_CALL=1` /
/// `inline` for bounded inline expansion; off by default). Part of the native
/// cache identity (`units::optimization_tag`).
pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| matches!(
        std::env::var("OFFSCRIPT_CROSS_CALL").as_deref(),
        Ok("1" | "2" | "trampoline" | "inline")
    ))
}

/// Whether explicit inline cross-call expansion (`OFFSCRIPT_CROSS_CALL=1` or
/// `inline`) is active instead of amortized unit-local trampolines.
pub(crate) fn inline_enabled() -> bool {
    static INLINE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *INLINE.get_or_init(|| matches!(
        std::env::var("OFFSCRIPT_CROSS_CALL").as_deref(),
        Ok("1" | "inline")
    ))
}

/// The locals of one caller's sites. `direct_calls` runs before the passes
/// that merge locals and `expand` after them: a merged local may hold an
/// unrelated live value under any earlier name, so `expand` has its own.
pub(super) struct Locals {
    callee: &'static str,
    receiver: &'static str,
    word: &'static str,
    result: &'static str,
}

pub(super) const FEEDBACK: Locals =
    Locals { callee: DIRECT_CALLEE, receiver: "$fs_cross_this", word: "$fs_cross_word", result: DIRECT_RESULT };
const LATE: Locals =
    Locals { callee: "$fs_late_callee", receiver: "$fs_late_this", word: "$fs_late_word", result: "$fs_late_result" };
/// Operands `expand` takes off the stack: the callee, the receiver (which
/// goes to `LATE.receiver`) and up to eight arguments.
const LATE_FUNCTION: &str = "$fs_late_function";
const LATE_ARGUMENTS: [&str; crate::wide_calls::WIDTH] = [
    "$fs_late_arg0",
    "$fs_late_arg1",
    "$fs_late_arg2",
    "$fs_late_arg3",
    "$fs_late_arg4",
    "$fs_late_arg5",
    "$fs_late_arg6",
    "$fs_late_arg7",
];

impl Locals {
    pub(super) fn install(&self, function: &mut tarnik_ast::WatFunction) {
        for (name, ty) in [
            (self.callee, T::ref_null("$Function")),
            (self.receiver, T::Anyref),
            (self.word, T::I32),
            (self.result, T::Anyref),
        ] {
            function.add_local_exact(name, ty);
        }
    }
}

/// The table and signature a frontend dispatches through.
#[derive(Clone, Copy)]
pub(super) enum Abi {
    Scalar,
    Wide,
}

/// The call of whatever `function` holds. Every operand is pure, so either
/// arm may evaluate it: `arguments` are the callee's slots, count and
/// metadata, and `original` is the complete ordinary call. Leaves the result
/// on the stack.
pub(super) fn dispatch(
    locals: &Locals,
    function: &[W],
    receiver: &[W],
    arguments: impl IntoIterator<Item = W>,
    abi: Abi,
    original: Vec<W>,
    census: bool,
) -> Vec<W> {
    let callee = || W::local_get(locals.callee);
    let field = |name: &str| W::struct_get("$Function", name);
    let miss = || W::br_if(MISS);
    let mut fast = function.to_vec();
    fast.extend([W::ref_test(T::r#ref("$Function")), W::I32Eqz, miss()]);
    fast.extend_from_slice(function);
    fast.extend([
        W::ref_cast(T::r#ref("$Function")),
        W::local_tee(locals.callee),
        field("$strict"),
        W::global_get("$fs_realm_tag"),
        W::global_get(STRICTNESS),
        W::I32Or,
        W::i32_const(PLAIN),
        W::I32Or,
        W::I32Xor,
        W::local_tee(locals.word),
        W::i32_const(!(0xff ^ PLAIN)),
        W::I32And,
        miss(),
        // Only the strictness differs, and the callee reads it.
        W::local_get(locals.word),
        W::i32_const(1 | AGNOSTIC),
        W::I32And,
        W::i32_const(1),
        W::I32Eq,
        miss(),
    ]);
    let guards = crate::guard_stats::enabled();
    let trained = locals.word == FEEDBACK.word;
    if guards {
        fast.extend(crate::guard_stats::count(if trained { "external_hit" } else { "residual_hit" }));
    }
    if census {
        fast.extend(crate::call_feedback::increment("hits"));
    }
    // A missing receiver, and an arrow's (bit 31), is the function's own.
    let own = || vec![callee(), field("$this"), W::local_set(locals.receiver)];
    if *receiver == [W::ref_null_any()] {
        fast.extend(own());
    } else {
        fast.extend_from_slice(receiver);
        fast.extend([
            W::local_tee(locals.receiver),
            W::ref_test(T::NullRef),
            callee(),
            field("$builtin"),
            W::i32_const(0),
            W::I32LtS,
            W::I32Or,
            W::r#if(own(), None),
        ]);
    }
    fast.extend([callee(), field("$scope"), W::local_get(locals.receiver)]);
    fast.extend(arguments);
    let (table, signature) = match abi {
        Abi::Scalar => ("$fs_scalar_code_table", "$fs_scalar_signature"),
        Abi::Wide => ("$fs_wide_code_table", "$fs_wide_signature"),
    };
    // An entry without a scalar body is the shared fallback, which finds the
    // function through this global.
    fast.extend([
        callee(),
        field("$func"),
        W::local_tee(locals.word),
        W::global_set("$fs_scalar_code"),
        W::local_get(locals.word),
        W::CallIndirect { table: table.into(), signature: signature.into() },
        W::local_set(locals.result),
        W::br(DONE),
    ]);
    let mut body = vec![W::block(MISS, Signature::default(), fast)];
    if guards {
        body.extend(crate::guard_stats::count(if trained { "external_miss" } else { "residual_miss" }));
    }
    if census {
        body.extend(crate::call_feedback::increment("misses"));
    }
    body.extend(original);
    body.push(W::local_set(locals.result));
    vec![W::block(DONE, Signature::default(), body), W::local_get(locals.result)]
}

/// A residual call `expand` understands: its argument operands and ABI.
fn frontend(instruction: &W) -> Option<(usize, Abi)> {
    let W::Call(name) = instruction else { return None };
    Some(match name.as_str() {
        "$fs_call_scalar0" => (0, Abi::Scalar),
        "$fs_call_scalar1" => (1, Abi::Scalar),
        "$fs_call_scalar2" => (2, Abi::Scalar),
        "$fs_call_scalar3" => (3, Abi::Scalar),
        "$fs_call_scalar4" => (4, Abi::Scalar),
        // Eight slots, then the count and metadata.
        crate::wide_calls::FRONTEND => (crate::wide_calls::WIDTH, Abi::Wide),
        _ => return None,
    })
}

/// How many instructions at the end of `code` are its last operand, if that
/// operand is pure and needs no temporary.
fn pure_operand(code: &[W]) -> Option<usize> {
    match code {
        [.., W::I32Const(_), W::RefI31] => Some(2),
        [.., W::LocalGet(_), W::Call(name)] if name == "$fs_box_number" => Some(2),
        [.., W::LocalGet(_), W::StructNew(name)] if name == "$Number" => Some(2),
        [.., W::LocalGet(_) | W::GlobalGet(_) | W::RefNull(_) | W::I32Const(_)] => Some(1),
        _ => None,
    }
}

/// Whether the call before `code`'s `if` tests a direct target. Its arms are
/// the proven call and that call's rare fallback.
fn guarded(before: &[W]) -> bool {
    before.iter().rev().take(3).any(|w| {
        matches!(w, W::Call(name) if name == "$fs_direct_target"
        || name.starts_with("$fs_local_direct_") || name.starts_with("$fs_local_method_")
        || name == "$fs_local_construct_target")
    })
}

/// Visit the lists that a site may be in. An exception handler and the miss
/// of an existing guard are cold; leave their calls alone.
fn nested(instruction: &W, before: &[W], in_loop: bool, mut visit: impl FnMut(&mut Vec<W>, bool)) {
    match instruction {
        W::Block { label, .. } if label == DONE => {}
        W::If { .. } if guarded(before) => {}
        W::Try { try_block, .. } => visit(&mut try_block.borrow_mut(), in_loop),
        _ => {
            let in_loop = in_loop || matches!(instruction, W::Loop { .. });
            crate::late_cleanup::for_each_list(instruction, |list| visit(list, in_loop));
        }
    }
}

/// Count `(loop, other)` sites.
fn survey(list: &[W], in_loop: bool, sites: &mut (usize, usize)) {
    for (at, instruction) in list.iter().enumerate() {
        if frontend(instruction).is_some() {
            if in_loop {
                sites.0 += 1;
            } else {
                sites.1 += 1;
            }
        }
        nested(instruction, &list[..at], in_loop, |list, in_loop| survey(list, in_loop, sites));
    }
}

/// Rewrite up to `limits` (loop, other) sites, in order.
fn rewrite(list: &mut Vec<W>, in_loop: bool, limits: &mut (usize, usize), max_spills: &mut usize) {
    if *limits == (0, 0) {
        return;
    }
    let mut out = Vec::with_capacity(list.len());
    for instruction in std::mem::take(list) {
        let limit = if in_loop { &mut limits.0 } else { &mut limits.1 };
        if let Some((arity, abi)) = frontend(&instruction).filter(|_| *limit != 0)
            && site(&mut out, &instruction, arity, abi, max_spills)
        {
            *limit -= 1;
            continue;
        }
        nested(&instruction, &out, in_loop, |list, in_loop| rewrite(list, in_loop, limits, max_spills));
        out.push(instruction);
    }
    *list = out;
}

/// Replace the operands at the end of `out` and the call after them.
/// `false` leaves both.
fn site(out: &mut Vec<W>, call: &W, arity: usize, abi: Abi, max_spills: &mut usize) -> bool {
    // The trailing pure operands stay as they are. The values under them are
    // already on the stack, in evaluation order: only they need locals.
    let meta = match abi {
        // The metadata of a construction names its new target.
        Abi::Wide => match out.as_slice() {
            [.., count @ W::I32Const(_), meta @ W::RefNull(_)] => vec![count.clone(), meta.clone()],
            _ => return false,
        },
        Abi::Scalar => vec![W::i32_const(arity as i32), W::ref_null_any()],
    };
    if matches!(abi, Abi::Wide) {
        out.truncate(out.len() - 2);
    }
    // Topmost first. An operand under one that needs a local needs one too.
    let mut spills = Vec::new();
    let mut take = |out: &mut Vec<W>, local: &'static str| -> Vec<W> {
        if spills.is_empty()
            && let Some(length) = pure_operand(out)
        {
            return out.split_off(out.len() - length);
        }
        spills.push(W::local_set(local));
        vec![W::local_get(local)]
    };
    let mut arguments: Vec<Vec<W>> = (0..arity).rev().map(|at| take(out, LATE_ARGUMENTS[at])).collect();
    let receiver = take(out, LATE.receiver);
    let function = take(out, LATE_FUNCTION);
    *max_spills = (*max_spills).max(spills.len());
    out.append(&mut spills);
    arguments.reverse();
    let mut original: Vec<W> = function.iter().chain(&receiver).chain(arguments.iter().flatten()).cloned().collect();
    if matches!(abi, Abi::Wide) {
        original.extend(meta.iter().cloned());
    }
    original.push(call.clone());
    let padding = if matches!(abi, Abi::Scalar) { 4 - arity } else { 0 };
    let slots = arguments.into_iter().flatten().chain((0..padding).map(|_| W::ref_null_any())).chain(meta);
    out.extend(dispatch(&LATE, &function, &receiver, slots, abi, original, false));
    true
}

/// A function made from program source: its body, or a block of an async one.
/// The unit's copies of runtime helpers must stay identical to the runtime's,
/// which they are then imported from.
fn from_source(name: &str) -> bool {
    ["fs_scalar_body_", "fs_wide_body_", "fs_async_"].iter().any(|prefix| name.starts_with(prefix))
        || name.contains('-')
}

/// Length of a balanced value-producing argument slice at the end of `code`
/// (net stack effect 0 -> 1). Used only to step backwards over arguments and
/// locate a preceding `ref.null any` receiver without reordering or duplicating
/// any evaluation.
fn trampoline_arg_len(code: &[W]) -> Option<usize> {
    match code {
        [.., W::I32Const(_), W::RefI31] => Some(2),
        [.., W::LocalGet(_), W::Call(name)] if name == "$fs_box_number" => Some(2),
        [.., W::LocalGet(_), W::StructNew(name)] if name == "$Number" => Some(2),
        [.., W::F64Const(_), W::Call(name)] if name == "$fs_box_number" || name == "$new_number" => Some(2),
        [.., W::F64Const(_), W::StructNew(name)] if name == "$Number" => Some(2),
        [.., W::LocalGet(_), W::LocalGet(_), W::Call(name)] if name == "$fs_pair_local_box" => Some(3),
        [.., op, W::I32Const(_), W::Call(name)] if name == "$new_static_string" && address(op) => Some(3),
        [.., W::LocalGet(_), W::StructGet(_, _)] => Some(2),
        [.., W::LocalGet(_), W::RefCast(_)] => Some(2),
        [.., W::LocalGet(_) | W::GlobalGet(_) | W::RefNull(_) | W::I32Const(_)] => Some(1),
        _ => None,
    }
}

/// Position of a static `ref.null any` receiver right before `arity` balanced
/// argument operands at the tail of `out`.
fn null_this_position(out: &[W], arity: usize) -> Option<usize> {
    let mut end = out.len();
    for _ in 0..arity {
        let len = trampoline_arg_len(&out[..end])?;
        end -= len;
    }
    let pos = end.checked_sub(1)?;
    (out[pos] == W::ref_null_any()).then_some(pos)
}

#[derive(Default)]
struct TrampolineUsage {
    with_this: [bool; 5],
    null_this: [bool; 5],
    split_with_this: [bool; 5],
    split_null_this: [bool; 5],
    wide8: bool,
    rewritten: usize,
    null_this_sites: usize,
    wide8_sites: usize,
}

#[derive(Clone, Copy)]
enum TrampolineKind {
    Scalar { arity: usize, split: bool },
    Wide8,
}

fn trampoline_target(instruction: &W) -> Option<(TrampolineKind, bool, bool)> {
    let (name, tail) = match instruction {
        W::Call(name) => (name.as_str(), false),
        W::ReturnCall(name) => (name.as_str(), true),
        _ => return None,
    };
    if let Some(arity) = SCALAR_ORIGINALS.iter().position(|&orig| orig == name) {
        return Some((TrampolineKind::Scalar { arity, split: false }, false, tail));
    }
    if let Some(arity) = SCALAR_SPLIT_ORIGINALS.iter().position(|&orig| orig == name) {
        return Some((TrampolineKind::Scalar { arity, split: true }, false, tail));
    }
    if let Some(arity) = CALLBACK_LOCALS.iter().position(|&cb| cb == name) {
        return Some((TrampolineKind::Scalar { arity, split: false }, true, tail));
    }
    if let Some(arity) = CALLBACK_SPLIT_LOCALS.iter().position(|&cb| cb == name) {
        return Some((TrampolineKind::Scalar { arity, split: true }, true, tail));
    }
    if name == crate::wide_calls::FRONTEND {
        return Some((TrampolineKind::Wide8, false, tail));
    }
    None
}

fn has_trampoline_candidate(list: &[W]) -> bool {
    for (at, instruction) in list.iter().enumerate() {
        if trampoline_target(instruction).is_some() {
            return true;
        }
        let mut found = false;
        nested_readonly(instruction, &list[..at], |child| found |= has_trampoline_candidate(child));
        if found {
            return true;
        }
    }
    false
}

/// Minimum call sites sharing one trampoline signature before emitting a new
/// unit-local helper. Avoids ELF page bloat on tiny 1-2 site units while still
/// amortizing hot loop calls and larger SSR units.
const TRAMPOLINE_MIN_SITES: usize = 4;

#[derive(Default)]
struct TrampolineCounts {
    null_this: [(usize, usize); 5],
    with_this: [(usize, usize); 5],
    split_null_this: [(usize, usize); 5],
    split_with_this: [(usize, usize); 5],
    wide8: (usize, usize),
}

#[derive(Default)]
struct TrampolinePlan {
    null_this: [bool; 5],
    with_this: [bool; 5],
    split_null_this: [bool; 5],
    split_with_this: [bool; 5],
    wide8: bool,
}

impl TrampolineCounts {
    fn plan(&self) -> TrampolinePlan {
        let mut plan = TrampolinePlan::default();
        for arity in 0..5 {
            let (total, _loops) = self.null_this[arity];
            plan.null_this[arity] = total >= TRAMPOLINE_MIN_SITES;
            // Method calls with explicit receivers frequently target native builtins
            // (`Array.prototype.*`, `String.prototype.*`, `Map.prototype.*`) where a
            // JS `PLAIN` trampoline misses and falls back. Only emit a dedicated
            // non-nullthis helper when the unit has hot loop method calls that amortize it.
            let (mtotal, mloops) = self.with_this[arity];
            plan.with_this[arity] = mloops >= 1 && mtotal >= TRAMPOLINE_MIN_SITES;
            let (stotal, sloops) = self.split_null_this[arity];
            plan.split_null_this[arity] = stotal >= TRAMPOLINE_MIN_SITES || sloops >= 1;
            let (smtotal, smloops) = self.split_with_this[arity];
            plan.split_with_this[arity] = smloops >= 1 && smtotal >= TRAMPOLINE_MIN_SITES;
        }
        plan.wide8 = self.wide8.0 >= TRAMPOLINE_MIN_SITES || self.wide8.1 >= 1;
        plan
    }
}

fn survey_trampolines(
    list: &[W],
    in_loop: bool,
    has_callback: &[bool; 5],
    has_split_callback: &[bool; 5],
    counts: &mut TrampolineCounts,
) {
    for (at, instruction) in list.iter().enumerate() {
        if let Some((kind, from_callback, _)) = trampoline_target(instruction) {
            match kind {
                TrampolineKind::Scalar { arity, split: false } => {
                    if null_this_position(&list[..at], arity).is_some() {
                        counts.null_this[arity].0 += 1;
                        if in_loop {
                            counts.null_this[arity].1 += 1;
                        }
                    } else if !from_callback && !has_callback[arity] {
                        counts.with_this[arity].0 += 1;
                        if in_loop {
                            counts.with_this[arity].1 += 1;
                        }
                    }
                }
                TrampolineKind::Scalar { arity, split: true } => {
                    if null_this_position(&list[..at], arity).is_some() {
                        counts.split_null_this[arity].0 += 1;
                        if in_loop {
                            counts.split_null_this[arity].1 += 1;
                        }
                    } else if !from_callback && !has_split_callback[arity] {
                        counts.split_with_this[arity].0 += 1;
                        if in_loop {
                            counts.split_with_this[arity].1 += 1;
                        }
                    }
                }
                TrampolineKind::Wide8 => {
                    counts.wide8.0 += 1;
                    if in_loop {
                        counts.wide8.1 += 1;
                    }
                }
            }
            continue;
        }
        let child_loop = in_loop || matches!(instruction, W::Loop { .. });
        nested_readonly(instruction, &list[..at], |child| {
            survey_trampolines(child, child_loop, has_callback, has_split_callback, counts);
        });
    }
}

fn nested_readonly(instruction: &W, before: &[W], mut visit: impl FnMut(&[W])) {
    match instruction {
        W::Block { label, .. } if label == DONE => {}
        W::If { .. } if guarded(before) => {}
        W::Try { try_block, .. } => visit(&try_block.borrow()),
        W::Block { instructions, .. } | W::Loop { instructions, .. } => visit(&instructions.borrow()),
        W::If { then, r#else } => {
            visit(&then.borrow());
            if let Some(arm) = r#else {
                visit(&arm.borrow());
            }
        }
        _ => {}
    }
}

fn rewrite_trampolines(
    list: &mut Vec<W>,
    has_callback: &[bool; 5],
    has_split_callback: &[bool; 5],
    plan: &TrampolinePlan,
    usage: &mut TrampolineUsage,
) -> bool {
    let mut changed = false;
    let mut out = Vec::with_capacity(list.len());
    for instruction in std::mem::take(list) {
        if let Some((kind, from_callback, tail)) = trampoline_target(&instruction) {
            match kind {
                TrampolineKind::Scalar { arity, split: false } => {
                    if plan.null_this[arity]
                        && let Some(pos) = null_this_position(&out, arity)
                    {
                        out.remove(pos);
                        let target = UNIT_CALLS_NULLTHIS[arity];
                        out.push(if tail { W::return_call(target) } else { W::call(target) });
                        usage.null_this[arity] = true;
                        usage.rewritten += 1;
                        usage.null_this_sites += 1;
                        changed = true;
                        continue;
                    }
                    if !from_callback {
                        if has_callback[arity] {
                            let target = CALLBACK_LOCALS[arity];
                            out.push(if tail { W::return_call(target) } else { W::call(target) });
                            usage.rewritten += 1;
                            changed = true;
                            continue;
                        }
                        if plan.with_this[arity] {
                            let target = UNIT_CALLS[arity];
                            out.push(if tail { W::return_call(target) } else { W::call(target) });
                            usage.with_this[arity] = true;
                            usage.rewritten += 1;
                            changed = true;
                            continue;
                        }
                    }
                }
                TrampolineKind::Scalar { arity, split: true } => {
                    if plan.split_null_this[arity]
                        && let Some(pos) = null_this_position(&out, arity)
                    {
                        out.remove(pos);
                        let target = UNIT_CALLS_SPLIT_NULLTHIS[arity];
                        out.push(if tail { W::return_call(target) } else { W::call(target) });
                        usage.split_null_this[arity] = true;
                        usage.rewritten += 1;
                        usage.null_this_sites += 1;
                        changed = true;
                        continue;
                    }
                    if !from_callback {
                        if has_split_callback[arity] {
                            let target = CALLBACK_SPLIT_LOCALS[arity];
                            out.push(if tail { W::return_call(target) } else { W::call(target) });
                            usage.rewritten += 1;
                            changed = true;
                            continue;
                        }
                        if plan.split_with_this[arity] {
                            let target = UNIT_CALLS_SPLIT[arity];
                            out.push(if tail { W::return_call(target) } else { W::call(target) });
                            usage.split_with_this[arity] = true;
                            usage.rewritten += 1;
                            changed = true;
                            continue;
                        }
                    }
                }
                TrampolineKind::Wide8 if plan.wide8 => {
                    out.push(if tail { W::return_call(UNIT_CALL_WIDE8) } else { W::call(UNIT_CALL_WIDE8) });
                    usage.wide8 = true;
                    usage.rewritten += 1;
                    usage.wide8_sites += 1;
                    changed = true;
                    continue;
                }
                TrampolineKind::Wide8 => {}
            }
        }
        nested(&instruction, &out, false, |child, _| {
            changed |= rewrite_trampolines(child, has_callback, has_split_callback, plan, usage);
        });
        out.push(instruction);
    }
    *list = out;
    changed
}

fn emit_unit_call(module: &mut WatModule, arity: usize, null_this: bool) {
    let name = if null_this { UNIT_CALLS_NULLTHIS[arity] } else { UNIT_CALLS[arity] };
    if module.get_function(name.trim_start_matches('$')).is_some() {
        return;
    }
    let arg_names = ["$a0", "$a1", "$a2", "$a3"];
    let mut params = vec![("$func", T::Anyref)];
    if !null_this {
        params.push(("$this", T::Anyref));
    }
    params.extend(arg_names[..arity].iter().map(|&n| (n, T::Anyref)));
    let actuals: String = arg_names[..arity].iter().map(|n| format!("local.get {n} ")).collect();
    let padding = "ref.null any ".repeat(4 - arity);
    let original = SCALAR_ORIGINALS[arity];
    let this_miss = if null_this { "ref.null any" } else { "local.get $this" };
    let this_hit = if null_this {
        "local.get $f struct.get $Function $this"
    } else {
        "local.get $this ref.is_null local.get $f struct.get $Function $builtin i32.const 0 i32.lt_s i32.or \
         if (result anyref) local.get $f struct.get $Function $this else local.get $this end"
    };
    crate::ecmascript::raw(
        module,
        name.trim_start_matches('$'),
        &params,
        Some(T::Anyref),
        &[("$f", T::r#ref("$Function")), ("$code", T::I32), ("$flags", T::I32)],
        &format!(
            "block $not_fn (result anyref)
               local.get $func br_on_cast_fail $not_fn anyref (ref $Function)
               local.tee $f struct.get $Function $strict
               global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {PLAIN} i32.or
               i32.xor local.tee $flags
               i32.const {mask} i32.and
               local.get $flags i32.const {flip_bits} i32.and i32.const 1 i32.eq
               i32.or
               if
                 local.get $func {this_miss} {actuals}return_call {original}
               end
               local.get $f struct.get $Function $scope
               {this_hit}
               {actuals}{padding}i32.const {arity} ref.null any
               local.get $f struct.get $Function $func local.tee $code global.set $fs_scalar_code
               local.get $code return_call_indirect $fs_scalar_code_table (type $fs_scalar_signature)
             end drop
             local.get $func {this_miss} {actuals}return_call {original}",
            mask = !(255 ^ PLAIN),
            flip_bits = 1 | AGNOSTIC,
        ),
    );
}

fn emit_unit_call_wide8(module: &mut WatModule) {
    if module.get_function(UNIT_CALL_WIDE8.trim_start_matches('$')).is_some() {
        return;
    }
    let arg_names = ["$a0", "$a1", "$a2", "$a3", "$a4", "$a5", "$a6", "$a7"];
    let mut params = vec![("$func", T::Anyref), ("$this", T::Anyref)];
    params.extend(arg_names.iter().map(|&n| (n, T::Anyref)));
    params.push(("$count", T::I32));
    params.push(("$meta", T::Anyref));
    let actuals: String = arg_names.iter().map(|n| format!("local.get {n} ")).collect();
    let original = crate::wide_calls::FRONTEND;
    crate::ecmascript::raw(
        module,
        UNIT_CALL_WIDE8.trim_start_matches('$'),
        &params,
        Some(T::Anyref),
        &[("$f", T::r#ref("$Function")), ("$code", T::I32), ("$flags", T::I32)],
        &format!(
            "block $not_fn (result anyref)
               local.get $func br_on_cast_fail $not_fn anyref (ref $Function)
               local.tee $f struct.get $Function $strict
               global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {PLAIN} i32.or
               i32.xor local.tee $flags
               i32.const {mask} i32.and
               local.get $flags i32.const {flip_bits} i32.and i32.const 1 i32.eq
               i32.or
               local.get $meta ref.is_null i32.eqz
               i32.or
               if
                 local.get $func local.get $this {actuals}local.get $count local.get $meta return_call {original}
               end
               local.get $f struct.get $Function $scope
               local.get $this ref.is_null local.get $f struct.get $Function $builtin i32.const 0 i32.lt_s i32.or
               if (result anyref) local.get $f struct.get $Function $this else local.get $this end
               {actuals}local.get $count ref.null any
               local.get $f struct.get $Function $func local.tee $code global.set $fs_scalar_code
               local.get $code return_call_indirect $fs_wide_code_table (type $fs_wide_signature)
             end drop
             local.get $func local.get $this {actuals}local.get $count local.get $meta return_call {original}",
            mask = !(255 ^ PLAIN),
            flip_bits = 1 | AGNOSTIC,
        ),
    );
}

fn emit_unit_call_split(module: &mut WatModule, arity: usize, null_this: bool) {
    let name = if null_this {
        UNIT_CALLS_SPLIT_NULLTHIS[arity]
    } else {
        UNIT_CALLS_SPLIT[arity]
    };
    if module.get_function(name.trim_start_matches('$')).is_some() {
        return;
    }
    let arg_names = ["$a0", "$a1", "$a2", "$a3"];
    let mut function = tarnik_ast::WatFunction::new(name.trim_start_matches('$'));
    function.add_param("$func", &T::Anyref);
    if !null_this {
        function.add_param("$this", &T::Anyref);
    }
    for &n in &arg_names[..arity] {
        function.add_param(n, &T::Anyref);
    }
    function.results = vec![T::F64, T::Anyref];
    function.add_local_exact("$f", T::r#ref("$Function"));
    function.add_local_exact("$code", T::I32);
    function.add_local_exact("$flags", T::I32);
    function.add_local_exact("$res", T::Anyref);
    let actuals: String = arg_names[..arity].iter().map(|n| format!("local.get {n} ")).collect();
    let padding = "ref.null any ".repeat(4 - arity);
    let original = SCALAR_SPLIT_ORIGINALS[arity];
    let this_miss = if null_this { "ref.null any" } else { "local.get $this" };
    let this_hit = if null_this {
        "local.get $f struct.get $Function $this"
    } else {
        "local.get $this ref.is_null local.get $f struct.get $Function $builtin i32.const 0 i32.lt_s i32.or \
         if (result anyref) local.get $f struct.get $Function $this else local.get $this end"
    };
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "block $not_fn (result anyref)
           local.get $func br_on_cast_fail $not_fn anyref (ref $Function)
           local.tee $f struct.get $Function $strict
           global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {PLAIN} i32.or
           i32.xor local.tee $flags
           i32.const {mask} i32.and
           local.get $flags i32.const {flip_bits} i32.and i32.const 1 i32.eq
           i32.or
           if
             local.get $func {this_miss} {actuals}return_call {original}
           end
           local.get $f struct.get $Function $scope
           {this_hit}
           {actuals}{padding}i32.const {arity} ref.null any
           local.get $f struct.get $Function $func local.tee $code global.set $fs_scalar_code
           local.get $code call_indirect $fs_scalar_code_table (type $fs_scalar_signature)
           local.set $res
           block $boxed (result (ref $Number))
             local.get $res br_on_cast $boxed anyref (ref $Number)
             drop
             f64.const 0 i32.const 7300731 ref.i31 local.get $res local.get $res ref.is_null select (result anyref) return
           end
           struct.get $Number $value ref.null any return
         end drop
         local.get $func {this_miss} {actuals}return_call {original}",
        mask = !(255 ^ PLAIN),
        flip_bits = 1 | AGNOSTIC,
    ))));
    module.add_function(function);
}

/// Zero-bloat default cross-unit dispatch: rewrite residual calls in promoted
/// units to compact unit-local trampolines (`$fs_unit_call0..4`,
/// `$fs_unit_call0..4_nullthis`, `$fs_unit_call0..4_split`,
/// `$fs_unit_call0..4_split_nullthis`, `$fs_unit_call_wide8`) emitted only for
/// the arities actually used in the unit.
pub(super) fn expand_trampolines(module: &mut WatModule) -> usize {
    let has_callback = [
        module.get_function("fs_unit_callback0").is_some(),
        module.get_function("fs_unit_callback1").is_some(),
        module.get_function("fs_unit_callback2").is_some(),
        module.get_function("fs_unit_callback3").is_some(),
        module.get_function("fs_unit_callback4").is_some(),
    ];
    let has_split_callback = [
        module.get_function("fs_unit_callback0_split").is_some(),
        module.get_function("fs_unit_callback1_split").is_some(),
        module.get_function("fs_unit_callback2_split").is_some(),
        module.get_function("fs_unit_callback3_split").is_some(),
        module.get_function("fs_unit_callback4_split").is_some(),
    ];
    let callers: Vec<Name> = module
        .functions()
        .into_iter()
        .filter(|function| from_source(&function.name) && has_trampoline_candidate(&function.body.borrow()))
        .map(|function| function.name.clone())
        .collect();
    if callers.is_empty() {
        return 0;
    }
    let mut counts = TrampolineCounts::default();
    for name in &callers {
        let function = module.get_function(name).unwrap();
        survey_trampolines(
            &function.body.borrow(),
            false,
            &has_callback,
            &has_split_callback,
            &mut counts,
        );
    }
    let plan = counts.plan();
    let has_any_callback =
        has_callback.iter().any(|&b| b) || has_split_callback.iter().any(|&b| b);
    if !has_any_callback
        && !plan.wide8
        && !plan.null_this.iter().any(|&b| b)
        && !plan.with_this.iter().any(|&b| b)
        && !plan.split_null_this.iter().any(|&b| b)
        && !plan.split_with_this.iter().any(|&b| b)
    {
        return 0;
    }
    let mut usage = TrampolineUsage::default();
    for name in callers {
        let function = module.get_function_mut(&name).unwrap();
        let mut body = tarnik_ast::deep_clone_instructions(&function.body.borrow());
        if rewrite_trampolines(&mut body, &has_callback, &has_split_callback, &plan, &mut usage) {
            function.set_body(body);
        }
    }
    let mut helpers = 0usize;
    for arity in 0..5 {
        if usage.with_this[arity] {
            emit_unit_call(module, arity, false);
            helpers += 1;
        }
        if usage.null_this[arity] {
            emit_unit_call(module, arity, true);
            helpers += 1;
        }
        if usage.split_with_this[arity] {
            emit_unit_call_split(module, arity, false);
            helpers += 1;
        }
        if usage.split_null_this[arity] {
            emit_unit_call_split(module, arity, true);
            helpers += 1;
        }
    }
    if usage.wide8 {
        emit_unit_call_wide8(module);
        helpers += 1;
    }
    if usage.rewritten != 0 && std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!(
            "offscript-cross-calls: {}",
            serde_json::json!({
                "trampolines": usage.rewritten,
                "nullthis": usage.null_this_sites,
                "wide8": usage.wide8_sites,
                "helpers": helpers,
            })
        );
    }
    usage.rewritten
}

/// Rewrite the residual calls of a unit. Runs after `landing_pads` and
/// `method_pair`, on calls in their final arity form. Returns the sites.
pub(crate) fn expand(module: &mut WatModule) -> usize {
    if inline_enabled() {
        expand_inline(module)
    } else {
        expand_trampolines(module)
    }
}

/// Explicit inline cross-call expansion (`OFFSCRIPT_CROSS_CALL=1`), bounded
/// per function and per unit.
fn expand_inline(module: &mut WatModule) -> usize {
    let mut callers = Vec::new();
    let mut loops = 0;
    for function in module.functions().into_iter().filter(|function| from_source(&function.name)) {
        let mut sites = (0, 0);
        survey(&function.body.borrow(), false, &mut sites);
        if sites == (0, 0) {
            continue;
        }
        sites.0 = sites.0.min(FUNCTION_SITES);
        sites.1 = sites.1.min(FUNCTION_SITES - sites.0);
        loops += sites.0;
        callers.push((function.name.clone(), sites));
    }
    // Loops anywhere in the unit come before straight-line code.
    let mut loop_budget = loops.min(UNIT_SITES);
    let mut other_budget = UNIT_SITES - loop_budget;
    let mut count = 0;
    for (name, (loops, others)) in callers {
        let mut limits = (loops.min(loop_budget), others.min(other_budget));
        if limits == (0, 0) {
            continue;
        }
        let wanted = limits;
        let function = module.get_function_mut(&name).unwrap();
        // Functions can share a nested list, and only this one gets locals.
        let mut body = tarnik_ast::deep_clone_instructions(&function.body.borrow());
        let mut max_spills = 0;
        rewrite(&mut body, false, &mut limits, &mut max_spills);
        let done = (wanted.0 - limits.0, wanted.1 - limits.1);
        if done == (0, 0) {
            continue;
        }
        function.set_body(body);
        LATE.install(function);
        // Spills always include the callee first, then the receiver (already
        // present), then a prefix of the argument slots. Share them across sites.
        if max_spills != 0 {
            function.add_local_exact(LATE_FUNCTION, T::Anyref);
        }
        for &local in &LATE_ARGUMENTS[..max_spills.saturating_sub(2)] {
            function.add_local_exact(local, T::Anyref);
        }
        loop_budget -= done.0;
        other_budget -= done.1;
        count += done.0 + done.1;
    }
    if count != 0 {
        crate::guard_stats::install(module, &["residual_hit", "residual_miss"]);
    }
    if count != 0 && std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!(
            "offscript-cross-calls: {}",
            serde_json::json!({"expanded": count, "loops": loops.min(UNIT_SITES) - loop_budget})
        );
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(name: &str, body: Vec<W>) -> tarnik_ast::WatFunction {
        let mut f = tarnik_ast::WatFunction::new(name);
        for local in ["$f", "$o", "$x"] {
            f.add_local_exact(local, T::Anyref);
        }
        f.set_body(body);
        f
    }
    fn run(body: Vec<W>) -> (usize, Vec<W>) {
        let mut module = WatModule::new();
        module.add_function(function("fs_scalar_body_f-1", body));
        let count = expand_inline(&mut module);
        let body = module.get_function("fs_scalar_body_f-1").unwrap().body.borrow().clone();
        (count, body)
    }
    fn plain() -> Vec<W> {
        vec![W::local_get("$f"), W::ref_null_any(), W::local_get("$x"), W::call("$fs_call_scalar1"), W::drop()]
    }
    /// The fast arm and the original call of the site at `at`.
    fn arms(body: &[W], at: usize) -> (Vec<W>, Vec<W>) {
        let W::Block { label, instructions, .. } = &body[at] else { panic!("no dispatch in {body:?}") };
        assert_eq!(label, DONE);
        let done = instructions.borrow();
        let W::Block { label, instructions, .. } = &done[0] else { panic!("no fast arm") };
        assert_eq!(label, MISS);
        (instructions.borrow().clone(), done[1..].to_vec())
    }

    #[test]
    fn a_bare_call_enters_the_live_closure_and_keeps_the_original_call() {
        let (count, body) = run(plain());
        assert_eq!((count, body.len()), (1, 3), "pure operands need no temporaries");
        let (fast, original) = arms(&body, 0);
        assert_eq!(
            original,
            [
                W::local_get("$f"),
                W::ref_null_any(),
                W::local_get("$x"),
                W::call("$fs_call_scalar1"),
                W::local_set(LATE.result)
            ]
        );
        // A missing receiver is the function's own, without a test.
        assert!(!fast.iter().any(|w| matches!(w, W::If { .. })));
        let scope = fast.iter().position(|w| *w == W::struct_get("$Function", "$scope")).unwrap();
        assert_eq!(
            fast[scope + 1..],
            [
                W::local_get(LATE.receiver),
                W::local_get("$x"),
                W::ref_null_any(),
                W::ref_null_any(),
                W::ref_null_any(),
                W::i32_const(1),
                W::ref_null_any(),
                W::local_get(LATE.callee),
                W::struct_get("$Function", "$func"),
                W::local_tee(LATE.word),
                W::global_set("$fs_scalar_code"),
                W::local_get(LATE.word),
                W::CallIndirect { table: "$fs_scalar_code_table".into(), signature: "$fs_scalar_signature".into() },
                W::local_set(LATE.result),
                W::br(DONE)
            ]
        );
        assert_eq!(fast.iter().filter(|w| **w == W::br_if(MISS)).count(), 3, "type, realm and protocol, strictness");
    }

    #[test]
    fn operands_with_effects_run_once_in_order() {
        // f(o)(effect(), x): only the last argument is pure.
        let (count, body) = run(vec![
            W::call("$callee"),
            W::call("$receiver"),
            W::call("$effect"),
            W::local_get("$x"),
            W::call("$fs_call_scalar2"),
            W::drop(),
        ]);
        assert_eq!(count, 1);
        assert_eq!(
            body[..6],
            [
                W::call("$callee"),
                W::call("$receiver"),
                W::call("$effect"),
                W::local_set("$fs_late_arg0"),
                W::local_set(LATE.receiver),
                W::local_set(LATE_FUNCTION)
            ]
        );
        let (fast, original) = arms(&body, 6);
        assert_eq!(
            original[..5],
            [
                W::local_get(LATE_FUNCTION),
                W::local_get(LATE.receiver),
                W::local_get("$fs_late_arg0"),
                W::local_get("$x"),
                W::call("$fs_call_scalar2")
            ]
        );
        assert!(!fast.iter().any(|w| matches!(w, W::Call(_))));
        // The receiver may be null, or the callee an arrow.
        assert_eq!(fast.iter().filter(|w| matches!(w, W::If { .. })).count(), 1);
    }

    #[test]
    fn a_nested_result_is_an_ordinary_operand() {
        // f(g(x)): the inner result is read again by whichever outer arm runs.
        let (count, body) = run(vec![
            W::local_get("$f"),
            W::ref_null_any(),
            W::local_get("$o"),
            W::ref_null_any(),
            W::local_get("$x"),
            W::call("$fs_call_scalar1"),
            W::call("$fs_call_scalar1"),
            W::drop(),
        ]);
        assert_eq!(count, 2);
        // The outer callee and receiver were pushed before the inner call.
        assert_eq!(body[..2], [W::local_get("$f"), W::ref_null_any()]);
        arms(&body, 2);
        assert_eq!(body[3..5], [W::local_set(LATE.receiver), W::local_set(LATE_FUNCTION)]);
        let (_, original) = arms(&body, 5);
        assert_eq!(
            original[..3],
            [W::local_get(LATE_FUNCTION), W::local_get(LATE.receiver), W::local_get(LATE.result)]
        );
    }

    #[test]
    fn wide_calls_keep_their_count_and_leave_constructions() {
        let wide = |meta: W| {
            let mut body = vec![W::local_get("$f"), W::local_get("$o")];
            body.extend((0..5).map(|_| W::local_get("$x")));
            body.extend((5..8).map(|_| W::ref_null_any()));
            body.extend([W::i32_const(5), meta, W::call(crate::wide_calls::FRONTEND), W::drop()]);
            body
        };
        let (count, body) = run(wide(W::ref_null_any()));
        assert_eq!(count, 1);
        let (fast, original) = arms(&body, 0);
        assert_eq!(original.len(), 14);
        assert!(fast.contains(&W::i32_const(5)));
        assert!(fast.contains(&W::CallIndirect {
            table: "$fs_wide_code_table".into(),
            signature: "$fs_wide_signature".into()
        }));
        let construct = wide(W::local_get("$o"));
        assert_eq!(run(construct.clone()), (0, construct));
    }

    #[test]
    fn cold_arms_helpers_and_tail_calls_keep_the_frontend() {
        let list = |body| std::rc::Rc::new(std::cell::RefCell::new(body));
        for body in [
            vec![W::block(DONE, Signature::default(), plain())],
            vec![
                W::local_get("$f"),
                W::i32_const(1),
                W::call("$fs_direct_target"),
                W::ref_test(T::NullRef),
                W::r#if(plain(), Some(vec![])),
            ],
            vec![W::Try {
                try_block: list(vec![]),
                catches: vec![("$JSException".into(), list(plain()))],
                catch_all: None,
            }],
            vec![W::local_get("$f"), W::ref_null_any(), W::return_call("$fs_call_scalar0")],
        ] {
            assert_eq!(run(body.clone()), (0, body));
        }
        let mut module = WatModule::new();
        module.add_function(function("fs_runtime_helper", plain()));
        assert_eq!(expand_inline(&mut module), 0);
        assert_eq!(expand_trampolines(&mut module), 0);
    }

    #[test]
    fn growth_is_bounded_and_loops_come_first() {
        let mut body: Vec<W> = (0..40).flat_map(|_| plain()).collect();
        body.push(W::r#loop("$l", plain()));
        let (count, rewritten) = run(body.clone());
        assert_eq!(count, FUNCTION_SITES);
        let Some(W::Loop { instructions, .. }) = rewritten.last() else { panic!() };
        arms(&instructions.borrow(), 0);

        let mut module = WatModule::new();
        for at in 0..20 {
            module.add_function(function(&format!("fs_scalar_body_f-{at}"), body[..body.len() - 1].to_vec()));
        }
        let last = "fs_scalar_body_last-1";
        module.add_function(function(last, vec![W::r#loop("$l", plain())]));
        assert_eq!(expand_inline(&mut module), UNIT_SITES);
        assert!(module.get_function(last).unwrap().to_string().contains("call_indirect"), "a loop is never starved");
    }

    #[test]
    fn a_shared_list_changes_only_in_the_expanded_function() {
        let shared = vec![W::r#loop("$l", plain())];
        let mut module = WatModule::new();
        module.add_function(function("fs_scalar_body_f-1", shared.clone()));
        module.add_function(function("fs_runtime_helper", shared));
        assert_eq!(expand_inline(&mut module), 1);
        assert!(!module.get_function("fs_runtime_helper").unwrap().to_string().contains("$fs_late_"));
    }

    #[test]
    fn trampolines_specialize_null_this_shrink_callers_and_emit_only_used_arities() {
        let mut module = WatModule::new();
        // Bare 1-arg calls (4 sites >= TRAMPOLINE_MIN_SITES) -> $fs_unit_call1_nullthis.
        // Method 2-arg calls inside a loop (4 sites >= TRAMPOLINE_MIN_SITES) -> $fs_unit_call2.
        // Single cold 0-arg call -> below amortization threshold, left untouched!
        let mut method2_calls = Vec::new();
        for _ in 0..4 {
            method2_calls.extend([
                W::local_get("$f"),
                W::local_get("$o"),
                W::local_get("$x"),
                W::i32_const(1),
                W::RefI31,
                W::call("$fs_call_scalar2"),
                W::drop(),
            ]);
        }
        let mut bare1_calls = Vec::new();
        for _ in 0..4 {
            bare1_calls.extend([
                W::local_get("$f"),
                W::ref_null_any(),
                W::local_get("$x"),
                W::call("$fs_call_scalar1"),
                W::drop(),
            ]);
        }
        let mut body_ops = bare1_calls;
        body_ops.push(W::r#loop("$hot2", method2_calls));
        body_ops.extend([
            // Single straight-line 0-arg call stays on $fs_call_scalar0 (no 1-site helper bloat)
            W::local_get("$f"),
            W::ref_null_any(),
            W::return_call("$fs_call_scalar0"),
        ]);
        module.add_function(function("fs_scalar_body_f-1", body_ops));
        let count = expand_trampolines(&mut module);
        assert_eq!(count, 8);
        let body = module.get_function("fs_scalar_body_f-1").unwrap().body.borrow().clone();
        // The straight-line null-this 1-arg call shrank by 1 instruction (ref.null any removed).
        assert!(body.windows(3).any(|w| w == [
            W::local_get("$f"),
            W::local_get("$x"),
            W::call("$fs_unit_call1_nullthis"),
        ]));
        // The single cold 0-arg call was NOT given a 1-site helper.
        assert_eq!(body.last(), Some(&W::return_call("$fs_call_scalar0")));
        // Only the 2 amortized trampolines are emitted; unused/1-site arities are absent.
        assert!(module.get_function("fs_unit_call1_nullthis").is_some());
        assert!(module.get_function("fs_unit_call2").is_some());
        assert!(module.get_function("fs_unit_call0_nullthis").is_none());
        assert!(module.get_function("fs_unit_call0").is_none());
        assert!(module.get_function("fs_unit_call1").is_none());
        assert!(module.get_function("fs_unit_call2_nullthis").is_none());
        assert!(module.get_function("fs_unit_call3").is_none());
        assert!(module.get_function("fs_unit_call4").is_none());
        assert!(module.get_function("fs_unit_call_wide8").is_none());
        // Null-this trampoline omits the receiver/builtin arrow branch completely.
        let nt = module.get_function("fs_unit_call1_nullthis").unwrap().to_string();
        assert!(!nt.contains("$builtin"), "nullthis trampoline must not branch on $builtin:\n{nt}");
        assert!(nt.contains("struct.get $Function $this"), "nullthis loads Function.$this:\n{nt}");
        assert!(nt.contains("return_call_indirect $fs_scalar_code_table"));
        assert!(nt.contains("return_call $fs_call_scalar1"));
    }

    #[test]
    fn trampolines_skip_cold_arms_and_handle_wide8_and_callbacks() {
        let list = |body| std::rc::Rc::new(std::cell::RefCell::new(body));
        let mut module = WatModule::new();
        module.add_function(function(
            "fs_scalar_body_cold-1",
            vec![
                W::block(DONE, Signature::default(), plain()),
                W::local_get("$f"),
                W::i32_const(1),
                W::call("$fs_direct_target"),
                W::ref_test(T::NullRef),
                W::r#if(plain(), Some(vec![])),
                W::Try {
                    try_block: list(vec![]),
                    catches: vec![("$JSException".into(), list(plain()))],
                    catch_all: None,
                },
            ],
        ));
        assert_eq!(expand_trampolines(&mut module), 0);
        assert!(module.get_function("fs_unit_call1_nullthis").is_none());

        let mut wide_mod = WatModule::new();
        let mut wide_body = vec![W::local_get("$f"), W::local_get("$o")];
        wide_body.extend((0..8).map(|_| W::local_get("$x")));
        wide_body.extend([W::i32_const(5), W::ref_null_any(), W::call(crate::wide_calls::FRONTEND), W::drop()]);
        wide_mod.add_function(function("fs_scalar_body_wide-1", vec![W::r#loop("$w", wide_body)]));
        assert_eq!(expand_trampolines(&mut wide_mod), 1);
        assert!(wide_mod.get_function("fs_unit_call_wide8").is_some());
        let w = wide_mod.get_function("fs_unit_call_wide8").unwrap().to_string();
        assert!(w.contains("local.get $meta ref.is_null i32.eqz"), "wide8 rejects constructions:\n{w}");
        assert!(w.contains("return_call_indirect $fs_wide_code_table"));
    }
}
