//! Enter a callee of another unit from the call site itself
//! (`OFFSCRIPT_CROSS_CALL=1`, off by default while measured).
//!
//! A promoted body reaches a function it was not compiled with through the
//! runtime's shared frontend (`fs_call_scalarN`, `fs_call_wide8`): an imported
//! call with its own prologue and polls, which moves every operand and then
//! tail-calls the callee through the code table. In sampled Next.js and Nuxt
//! requests most of these calls passed the frontend's first check and entered
//! another unit. This module emits that check and the table call in the
//! caller, so the intermediate frame disappears.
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
//!
//! Two places use it. `direct_calls` gives it the observed sites whose target
//! is in another unit, instead of a guard on one code index. `expand` rewrites
//! a bounded number of the remaining sites, once their calls have their final
//! form, those in loops first.
use super::*;
use tarnik_ast::{Signature, WasmType as T};

/// Sites `expand` rewrites. Each adds about 35 Wasm instructions.
const FUNCTION_SITES: usize = 12;
const UNIT_SITES: usize = 96;

const MISS: &str = "$fs_cross_miss";
const DONE: &str = crate::spec_inline::DONE_LABEL;

/// Whether the running compiler expands cross-unit calls. Part of the native
/// cache identity (`units::optimization_tag`).
pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("OFFSCRIPT_CROSS_CALL").as_deref() == Ok("1"))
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

/// Rewrite the residual calls of a unit, within its limits. Runs after
/// `landing_pads`, on calls in their final arity form. Returns the sites.
pub(crate) fn expand(module: &mut WatModule) -> usize {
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
        let count = expand(&mut module);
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
        assert_eq!(expand(&mut module), 0);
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
        assert_eq!(expand(&mut module), UNIT_SITES);
        assert!(module.get_function(last).unwrap().to_string().contains("call_indirect"), "a loop is never starved");
    }

    #[test]
    fn a_shared_list_changes_only_in_the_expanded_function() {
        let shared = vec![W::r#loop("$l", plain())];
        let mut module = WatModule::new();
        module.add_function(function("fs_scalar_body_f-1", shared.clone()));
        module.add_function(function("fs_runtime_helper", shared));
        assert_eq!(expand(&mut module), 1);
        assert!(!module.get_function("fs_runtime_helper").unwrap().to_string().contains("$fs_late_"));
    }
}
