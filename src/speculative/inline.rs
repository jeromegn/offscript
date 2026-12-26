//! Callees of an extended plan, compiled into their caller's region.
//!
//! The guard proves which function is called now: its realm, its strictness
//! and its source id. Whether its body is installed does not matter, since
//! the region holds the operations of its bytecode. Bindings come from the
//! scope of the closure being called.
//!
//! No operation of a callee has an effect. Every miss, at any depth, leaves
//! through the `$spec_deopt` of the region's own call instruction, and the
//! interpreter makes that call from its beginning.
use super::{Frame, State, Value, operation};
use crate::tier0::speculation::{Plan, Step};
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

/// The function if it is the one with a source id, in either form: compiled,
/// or still entering the interpreter. Otherwise null.
const CALLEE: &str = "fs_spec_callee";

/// Results of a callee whose paths join again.
enum Join<'a> {
    /// Only list what is returned, to choose the result's representation.
    Probe(&'a mut Vec<Value>),
    Leave {
        value: Value,
        local: &'a str,
        label: &'a str,
    },
}

/// Emits the callee of `op`, a `Step::Inline` with value number `n`.
#[allow(clippy::too_many_arguments)]
pub(super) fn call(
    f: &mut WatFunction,
    state: &mut State,
    out: &mut Vec<W>,
    plan: &Plan,
    regs: &[Value],
    n: u16,
    op: &Step,
    caller: &Frame,
) -> Value {
    let Step::Inline {
        callee,
        receiver,
        first,
        count,
        target,
    } = *op
    else {
        unreachable!()
    };
    let (id, inner) = &plan.extension.as_ref().unwrap()[target as usize];
    let function = format!("$spec_callee_{n}");
    f.add_local_exact(function.clone(), T::ref_null("$Function"));
    guard(out, regs[callee as usize], *id, &function);
    // The interpreter reports exhaustion, at the call which exceeds it.
    out.extend([
        W::global_get("$fs_call_budget"),
        W::i32_const(caller.depth),
        W::I32LeS,
        W::br_if("$spec_deopt"),
    ]);
    let any = |test: fn(&Step) -> bool| inner.steps.iter().any(|(_, step)| test(step));
    let mut this = Value::Undefined;
    if any(|step| matches!(step, Step::This)) {
        this = regs[receiver as usize];
        // A bound function or an arrow has its own receiver, a null one is
        // replaced by the Function's. Sloppy code can reuse ordinary objects
        // unchanged. Let the interpreter perform any receiver conversion.
        this.boxed(out);
        out.extend([
            is_null(),
            W::br_if("$spec_deopt"),
            W::local_get(function.clone()),
            W::struct_get("$Function", "$builtin"),
            W::i32_const(0),
            W::I32LtS,
            W::br_if("$spec_deopt"),
            W::global_get("$global_strict_mode"),
            W::I32Eqz,
        ]);
        let mut sloppy = Vec::new();
        this.boxed(&mut sloppy);
        sloppy.extend([
            W::ref_test(T::r#ref("$Object")),
            W::I32Eqz,
            W::br_if("$spec_deopt"),
        ]);
        out.push(W::r#if(sloppy, None));
    }
    let frame = Frame {
        record: format!("$spec_inner_{n}"),
        scope: format!("$spec_callee_scope_{n}"),
        base: state.next,
        this,
        depth: caller.depth + 1,
    };
    state.next += inner.steps.len() as u16;
    if any(|step| matches!(step, Step::Captured { .. })) {
        f.add_local_exact(frame.scope.clone(), T::ref_null("$Scope"));
        out.extend([
            W::local_get(function),
            W::struct_get("$Function", "$scope"),
            W::local_set(frame.scope.clone()),
        ]);
    }
    if any(Step::reads_record) {
        f.add_local_exact(frame.record.clone(), T::I32);
        // Zero if the bytecode was dropped when the callee was installed.
        out.extend([
            W::global_get("$fs_tier0_directory"),
            W::i32_const((id * 4) as i32),
            W::I32Add,
            W::I32Load(None),
            W::local_tee(frame.record.clone()),
            W::I32Eqz,
            W::br_if("$spec_deopt"),
        ]);
    }
    // Missing arguments are undefined, and nothing can read extra ones.
    let mut window = vec![Value::Undefined; inner.registers as usize];
    let passed = count.min(inner.parameters) as usize;
    window[..passed].copy_from_slice(&regs[first as usize..first as usize + passed]);

    if !any(|step| matches!(step, Step::Branch(..))) {
        let mut acc = Value::Undefined;
        for (index, (pc, step)) in inner.steps.iter().enumerate() {
            if matches!(step, Step::Return) {
                break;
            }
            let slot = frame.base + index as u16;
            acc = operation(
                f,
                state,
                out,
                inner,
                &mut window,
                acc,
                slot,
                *pc,
                step,
                &frame,
            );
        }
        return acc;
    }

    let mut results = Vec::new();
    paths(
        &mut WatFunction::new("probe"),
        &mut state.clone(),
        &mut Vec::new(),
        inner,
        0,
        window.clone(),
        Value::Undefined,
        &frame,
        &mut Join::Probe(&mut results),
    );
    let all = |test: fn(&Value) -> bool| !results.is_empty() && results.iter().all(test);
    let (ty, value) = if all(|value| matches!(value, Value::Literal(_) | Value::Double(_))) {
        (T::F64, Value::Double(n))
    } else if all(|value| matches!(value, Value::Boolean(_) | Value::Tag(0 | 1))) {
        (T::I32, Value::Boolean(n))
    } else {
        (T::Anyref, Value::Field(n))
    };
    let (local, label) = (format!("$spec_v{n}"), format!("$spec_done_{n}"));
    f.add_local_exact(local.clone(), ty);
    let mut code = Vec::new();
    paths(
        f,
        state,
        &mut code,
        inner,
        0,
        window,
        Value::Undefined,
        &frame,
        &mut Join::Leave {
            value,
            local: &local,
            label: &label,
        },
    );
    out.push(W::block(label.as_str(), Default::default(), code));
    value
}

/// Emits the steps from `start` to the end of every path. What `state` has
/// afterwards was established before the first branch, so it holds after the
/// paths join.
#[allow(clippy::too_many_arguments)]
fn paths(
    f: &mut WatFunction,
    state: &mut State,
    out: &mut Vec<W>,
    plan: &Plan,
    start: usize,
    mut regs: Vec<Value>,
    mut acc: Value,
    frame: &Frame,
    join: &mut Join<'_>,
) {
    for (index, (pc, step)) in plan.steps.iter().enumerate().skip(start) {
        match *step {
            Step::Return => {
                leave(out, acc, join);
                return;
            }
            Step::Exit { .. } => {
                out.push(W::br("$spec_deopt"));
                return;
            }
            Step::Branch(test, other) => {
                let mut arms = [Vec::new(), Vec::new()];
                for (arm, at) in arms.iter_mut().zip([index + 1, other as usize]) {
                    let mut own = state.clone();
                    paths(f, &mut own, arm, plan, at, regs.clone(), acc, frame, join);
                    state.next = own.next;
                }
                let [taken, fallthrough] = arms;
                acc.condition(test, out);
                out.push(W::r#if(taken, Some(fallthrough)));
                return;
            }
            _ => {
                let slot = frame.base + index as u16;
                acc = operation(f, state, out, plan, &mut regs, acc, slot, *pc, step, frame);
            }
        }
    }
}

fn leave(out: &mut Vec<W>, acc: Value, join: &mut Join<'_>) {
    match join {
        Join::Probe(results) => results.push(acc),
        Join::Leave {
            value,
            local,
            label,
        } => {
            match (*value, acc) {
                (Value::Double(_), Value::Literal(x)) => out.push(W::f64_const(x)),
                (Value::Boolean(_), Value::Tag(tag)) => out.push(W::i32_const(tag)),
                (Value::Double(_), Value::Double(n)) | (Value::Boolean(_), Value::Boolean(n)) => {
                    out.push(W::local_get(format!("$spec_v{n}")));
                }
                _ => acc.boxed(out),
            }
            out.extend([W::local_set(*local), W::br(*label)]);
        }
    }
}

/// Leaves the called function in `local`, or branches to `$spec_deopt`.
fn guard(out: &mut Vec<W>, callee: Value, id: u32, local: &str) {
    let cell = format!("$spec_code_{id}");
    let mut check = Vec::new();
    callee.boxed(&mut check);
    check.extend([
        W::global_get(cell.clone()),
        W::call("$fs_direct_target"),
        W::local_tee(local),
        is_null(),
        W::I32Eqz,
        W::br_if("$spec_code_ok"),
    ]);
    callee.boxed(&mut check);
    check.extend([
        W::i32_const(id as i32),
        W::call(format!("${CALLEE}")),
        W::local_tee(local),
        is_null(),
        W::br_if("$spec_deopt"),
        // It was installed after this unit was linked.
        W::local_get(local),
        W::struct_get("$Function", "$func"),
        W::global_get("$fs_tier0_trampoline_code"),
        W::I32Ne,
        W::r#if(
            vec![
                W::local_get(local),
                W::struct_get("$Function", "$func"),
                W::global_set(cell),
            ],
            None,
        ),
    ]);
    out.push(W::block("$spec_code_ok", Default::default(), check));
}

/// Adds the unit's copy of the slow half of the guard. The bits are those of
/// `fs_direct_target` (src/call_protocol.rs): a function that enters the
/// interpreter differs in having a source id (16) and no plain body (32).
pub(super) fn install(module: &mut WatModule) {
    if module.get_function(CALLEE).is_some() {
        return;
    }
    crate::ecmascript::raw(
        module,
        CALLEE,
        &[("$callee", T::Anyref), ("$id", T::I32)],
        Some(T::ref_null("$Function")),
        &[
            ("$function", T::ref_null("$Function")),
            ("$bits", T::I32),
            ("$code", T::I32),
        ],
        "block $miss
           block $case (result (ref $Function))
             local.get $callee br_on_cast $case anyref (ref $Function)
             drop br $miss
           end
           local.tee $function struct.get $Function $strict
           global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.xor
           local.set $bits
           local.get $function struct.get $Function $func local.tee $code
           global.get $fs_tier0_trampoline_code i32.eq
           if
             local.get $bits i32.const 16 i32.xor i32.const -207 i32.and br_if $miss
             local.get $function struct.get $Function $source i32.load offset=16
             local.get $id i32.ne br_if $miss
             local.get $function return
           end
           local.get $code local.get $id call $fs_lazy_scalar_code i32.ne br_if $miss
           local.get $bits i32.const 32 i32.xor i32.const -223 i32.and br_if $miss
           local.get $function return
         end
         ref.null $Function",
    );
}

fn is_null() -> W {
    W::Identifier("ref.is_null\n".into())
}
