//! Five to eight arguments without changing the hot four-slot call ABI.
//!
//! Scalar-eligible functions share one runtime adapter and their sole body.
//! Functions reading arguments 4..7 get an eight-slot body and an adapter for
//! smaller calls. Escaping/observable argument vectors keep the fallback.
//!
//! The frontend emits 5/6-argument calls as six-slot `$fs_call_wide` calls
//! and 7/8-argument calls as `array.new_fixed $JSArgs n` + `$call_function`.
//! Passes before `lower` slice those sites by `$fs_call_wide`'s six-slot
//! signature, so it keeps that signature; `lower` moves both forms to the
//! eight-slot frontend `$fs_call_wide8` (`widen_sites`), and no call of up to
//! eight plain arguments allocates its argument vector.
use anyhow::{Result, ensure};
use std::collections::BTreeSet;
use tarnik_ast::{
    Global, Signature, StaticFunctionTable, WasmType as T, WatFunction, WatInstruction as W,
    WatModule,
};
pub(crate) const WIDTH: usize = 8;
/// The slots the frontend passes to `$fs_call_wide` before `widen_sites`.
const EMITTED: usize = 6;
/// The eight-slot call frontend that `widen_sites` targets.
pub(crate) const FRONTEND: &str = "$fs_call_wide8";
const COUNT: &str = "$fs_scalar_count";
const TABLE: &str = "$fs_wide_code_table";
const SIG: &str = "$fs_wide_signature";
const FALLBACK: &str = "$fs_wide_fallback";
const COLD: &str = "$fs_call_wide_cold";
const COLD_TYPE: &str = "$fs_call_wide_cold_type";
const COLD_REF: &str = "$fs_call_wide_cold_ref";
fn arg(i: usize) -> String {
    format!("$fs_scalar_arg{i}")
}
fn slots(f: &mut WatFunction) {
    slots_of(f, WIDTH);
}
fn slots_of(f: &mut WatFunction, width: usize) {
    for i in 0..width {
        f.add_param(arg(i), &T::Anyref);
    }
    f.add_param(COUNT, &T::I32);
    f.add_param("$meta", &T::Anyref);
}
fn table_function(name: &str) -> WatFunction {
    let mut f = WatFunction::new(name.trim_start_matches('$'));
    f.add_param("$scope", &T::r#ref("$Scope"));
    f.add_param("$this", &T::Anyref);
    slots(&mut f);
    f.add_result(T::Anyref);
    f
}

fn buffer(f: &mut WatFunction) -> Vec<W> {
    buffer_of(f, WIDTH)
}
fn buffer_of(f: &mut WatFunction, width: usize) -> Vec<W> {
    f.add_local_exact("$buffer", T::ref_null("$JSArgs"));
    let mut body = vec![
        W::ref_null_any(),
        W::local_get(COUNT),
        W::ArrayNew("$JSArgs".into()),
        W::local_set("$buffer"),
    ];
    for i in 0..width {
        body.extend([
            W::local_get(COUNT),
            W::i32_const(i as i32),
            W::I32GtU,
            W::r#if(
                vec![
                    W::local_get("$buffer"),
                    W::i32_const(i as i32),
                    W::local_get(arg(i)),
                    W::ArraySet("$JSArgs".into()),
                ],
                None,
            ),
        ]);
    }
    body
}

/// The frontend's six-slot entry. `lower` makes it forward to the eight-slot
/// frontend for any site it did not rewrite.
pub(crate) fn install_stub(module: &mut WatModule) {
    let mut f = WatFunction::new("fs_call_wide");
    f.add_param("$func", &T::Anyref);
    f.add_param("$this", &T::Anyref);
    slots_of(&mut f, EMITTED);
    f.add_result(T::Anyref);
    let mut body = buffer_of(&mut f, EMITTED);
    body.extend([
        W::local_get("$func"),
        W::local_get("$this"),
        W::local_get("$buffer"),
        W::ref_cast(T::r#ref("$JSArgs")),
        W::local_get("$meta"),
        W::call("$call_function"),
    ]);
    f.set_body(body);
    module.add_function(f);
}

/// Rewrite the frontend's wide call sites in `list` to the eight-slot
/// frontend: a six-slot `$fs_call_wide` site (`..a5, i32.const n, meta,
/// call`) gets two `ref.null any` slots before its count, and a 7/8-argument
/// generic call (`..a{n-1}, array.new_fixed $JSArgs n, meta, call
/// $call_function`) passes its operands in the slots instead of a vector.
/// Both keep every operand in place and in order, so no operand is
/// evaluated differently. Returns the number of sites changed.
fn widen_sites(list: &mut Vec<W>) -> usize {
    let mut changed = 0;
    let mut at = 0;
    while at < list.len() {
        match &list[at] {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                changed += widen_sites(&mut instructions.borrow_mut());
            }
            W::If { then, r#else } => {
                changed += widen_sites(&mut then.borrow_mut());
                if let Some(body) = r#else {
                    changed += widen_sites(&mut body.borrow_mut());
                }
            }
            W::Try { try_block, catches, catch_all } => {
                changed += widen_sites(&mut try_block.borrow_mut());
                for (_, body) in catches {
                    changed += widen_sites(&mut body.borrow_mut());
                }
                if let Some(body) = catch_all {
                    changed += widen_sites(&mut body.borrow_mut());
                }
            }
            W::Call(name) if at >= 2 && matches!(list[at - 1], W::RefNull(_) | W::LocalGet(_)) => {
                if name == "$fs_call_wide" {
                    if let W::I32Const(count) = list[at - 2]
                        && (0..=EMITTED as i32).contains(&count)
                    {
                        list.splice(at - 2..at - 2, (EMITTED..WIDTH).map(|_| W::ref_null_any()));
                        at += WIDTH - EMITTED;
                        list[at] = W::call(FRONTEND);
                        changed += 1;
                    }
                } else if name == "$call_function"
                    && let W::ArrayNewFixed(ty, count) = &list[at - 2]
                    && ty == "$JSArgs"
                    && (EMITTED + 1..=WIDTH).contains(&usize::from(*count))
                {
                    let count = usize::from(*count);
                    let mut slots: Vec<W> = (count..WIDTH).map(|_| W::ref_null_any()).collect();
                    slots.push(W::i32_const(count as i32));
                    let added = slots.len() - 1;
                    list.splice(at - 2..at - 1, slots);
                    at += added;
                    list[at] = W::call(FRONTEND);
                    changed += 1;
                }
            }
            _ => {}
        }
        at += 1;
    }
    changed
}

pub(crate) fn lower(
    module: &mut WatModule,
    base: Option<usize>,
    program: Option<&BTreeSet<String>>,
) -> Result<()> {
    for function in module.functions() {
        widen_sites(&mut function.body.borrow_mut());
    }
    let entries = module.function_tables[tarnik_ast::NameText::new("$fs_js_code_table")]
        .functions
        .clone();
    let scalar = module.function_tables[tarnik_ast::NameText::new("$fs_scalar_code_table")]
        .functions
        .clone();
    let mut table = Vec::with_capacity(entries.len());
    for (i, name) in entries.iter().enumerate() {
        if name == "$Function_invoke" {
            table.push("$fs_wide_invoke".into());
            continue;
        }
        // A runtime carries no adapter for a prelude/builtin that no program
        // supplied: its wide calls can use the ordinary fallback.
        if program.is_some_and(|p| !p.contains(name.trim_start_matches('$'))) {
            table.push(FALLBACK.into());
            continue;
        }
        let index = i + base.unwrap_or(0);
        let code = if module.unit_table_base.is_some() {
            W::global_get(format!("$fs_unit_code_{index}"))
        } else {
            W::i32_const(index as i32)
        };
        let adapter_name = format!("fs_wide_entry_{}", name.trim_start_matches('$'));
        // A variadic native's scalar body sees four values: wider calls keep
        // its vector body (call_arguments::VARIADIC).
        if crate::call_arguments::is_variadic(name.trim_start_matches('$')) && base.is_none() {
            table.push(FALLBACK.into());
            continue;
        }
        if scalar[i] != "$fs_scalar_fallback" {
            // The frontend set the current code immediately before table
            // dispatch. Every four-slot body has the same signature, so all
            // such entries can share this adapter instead of shipping one
            // per program function.
            table.push("$fs_wide_narrow".into());
            continue;
        }
        let original = module.get_function(name).unwrap();
        // A self tail call must not pass through an adapter, which would add
        // a frame on every iteration: the wide body calls itself instead
        // (`call_arguments::self_calls`), or the function keeps its JSFunc
        // ABI. Loops need neither: the slots are ordinary parameters.
        let self_tail = crate::call_arguments::contains_self_return_call(&original.body.borrow(), name);
        if self_tail
            && !crate::call_arguments::self_calls(&mut original.body.borrow().clone(), name, None, WIDTH, false)
        {
            table.push(FALLBACK.into());
            continue;
        }
        let parameter = original.params[2].0.clone().unwrap();
        let mut used = crate::call_arguments::ArgumentUses::default();
        let eligible = {
            let mut cursor = module.cursor();
            cursor.set_current_function(name)?;
            crate::call_arguments::reads(&mut cursor, &parameter, false, &mut used, WIDTH)
        };
        let Some(reads) = eligible else {
            table.push(FALLBACK.into());
            continue;
        };
        let mut wide = module.get_function(name).unwrap().clone();
        let wide_name = format!("fs_scalar_body_{}", name.trim_start_matches('$'));
        wide.name = wide_name.clone().into();
        wide.params.truncate(2);
        slots(&mut wide);
        if self_tail {
            let mut body = wide.body.borrow().iter().map(W::deep_clone).collect::<Vec<_>>();
            let rewritten = crate::call_arguments::self_calls(&mut body, name, Some(&format!("${wide_name}")), WIDTH, false);
            ensure!(rewritten, "wide self-call proof changed");
            wide.set_body(body);
        }
        let original = module.get_function_mut(name).unwrap();
        let mut body = vec![
            W::local_get(original.params[0].0.as_ref().unwrap()),
            W::local_get(original.params[1].0.as_ref().unwrap()),
        ];
        for slot in 0..WIDTH {
            if used.slots & (1 << slot) != 0 {
                body.extend([
                    W::local_get(&parameter),
                    W::i32_const(slot as i32),
                    W::call("$get_arguments_element"),
                ]);
            } else {
                body.push(W::ref_null_any());
            }
        }
        body.extend([
            W::local_get(&parameter),
            W::ArrayLen,
            W::local_get(original.params[3].0.as_ref().unwrap()),
            code.clone(),
            W::CallIndirect {
                table: TABLE.into(),
                signature: SIG.into(),
            },
        ]);
        original.set_body(body);
        original.locals.clear();
        original.locals_counters.clear();
        module.add_function(wide);
        let mut actual = crate::call_arguments::ArgumentUses::default();
        let mut cursor = module.cursor();
        cursor.set_current_function(&wide_name)?;
        ensure!(
            crate::call_arguments::reads(&mut cursor, &parameter, true, &mut actual, WIDTH)
                == Some(reads)
                && actual == used,
            "wide argument proof changed"
        );
        table.push(format!("${wide_name}").into());
        // <=4 actual arguments: supply undefined for the missing slots.
        let mut small = WatFunction::new(adapter_name);
        small.add_param("$scope", &T::r#ref("$Scope"));
        small.add_param("$this", &T::Anyref);
        for slot in 0..4 {
            small.add_param(arg(slot), &T::Anyref);
        }
        small.add_param(COUNT, &T::I32);
        small.add_param("$meta", &T::Anyref);
        small.add_result(T::Anyref);
        let mut body = vec![W::local_get("$scope"), W::local_get("$this")];
        body.extend((0..4).map(|i| W::local_get(arg(i))));
        body.extend((4..WIDTH).map(|_| W::ref_null_any()));
        body.extend([
            W::local_get(COUNT),
            W::local_get("$meta"),
            code,
            W::Identifier(format!("return_call_indirect {TABLE} (type {SIG})")),
        ]);
        small.set_body(body);
        module
            .function_tables
            .get_mut(tarnik_ast::NameText::new("$fs_scalar_code_table"))
            .unwrap()
            .functions[i] = format!("${}", small.name).into();
        module.add_function(small);
    }
    if base.is_none() {
        let mut fallback = table_function(FALLBACK);
        module.add_type(
            SIG,
            T::Func {
                name: None,
                signature: Box::new(Signature {
                    params: fallback.params.clone(),
                    result: Some(T::Anyref),
                }),
            },
        );
        let mut body = buffer(&mut fallback);
        body.extend([
            W::local_get("$scope"),
            W::local_get("$this"),
            W::local_get("$buffer"),
            W::ref_cast(T::r#ref("$JSArgs")),
            W::local_get("$meta"),
            // Nothing remains after dispatching to the vector body; keep
            // `global.get $fs_scalar_code` paired with `return_call_indirect`
            // so `call_adapters` sees the code channel already published.
            W::Identifier(
                "global.get $fs_scalar_code return_call_indirect $fs_js_code_table (type $JSFunc)"
                    .into(),
            ),
        ]);
        fallback.set_body(body);
        module.add_function(fallback);
        let mut narrow = table_function("fs_wide_narrow");
        let mut body = vec![W::local_get("$scope"), W::local_get("$this")];
        body.extend((0..4).map(|i| W::local_get(arg(i))));
        body.extend([
            W::local_get(COUNT),
            W::local_get("$meta"),
            W::global_get("$fs_scalar_code"),
            W::Identifier(
                "return_call_indirect $fs_scalar_code_table (type $fs_scalar_signature)".into(),
            ),
        ]);
        narrow.set_body(body);
        module.add_function(narrow);
        let mut cold = WatFunction::new(COLD.trim_start_matches('$'));
        cold.add_param("$func", &T::Anyref);
        cold.add_param("$this", &T::Anyref);
        slots(&mut cold);
        cold.add_result(T::Anyref);
        // The frontend has already normalized the receiver (including arrows).
        let mut body = buffer(&mut cold);
        body.extend([
            W::local_get("$func"),
            W::ref_cast(T::r#ref("$Function")),
            W::local_get("$this"),
            W::local_get("$buffer"),
            W::ref_cast(T::r#ref("$JSArgs")),
            W::local_get("$meta"),
            W::call("$fs_call_explicit"),
        ]);
        cold.set_body(body);
        module.add_type(
            COLD_TYPE,
            T::Func {
                name: None,
                signature: Box::new(Signature {
                    params: cold.params.clone(),
                    result: Some(T::Anyref),
                }),
            },
        );
        module.globals.insert(
            COLD_REF.into(),
            Global {
                name: COLD_REF.into(),
                ty: T::r#ref(COLD_TYPE),
                init: vec![W::RefFunc(COLD.into())],
                mutable: false,
            },
        );
        module.add_function(cold);
        module.add_function(frontend());
        // Sites `widen_sites` did not see (none are expected) still call
        // the eight-slot frontend.
        let mut forward = WatFunction::new("fs_call_wide");
        forward.add_param("$func", &T::Anyref);
        forward.add_param("$this", &T::Anyref);
        slots_of(&mut forward, EMITTED);
        forward.add_result(T::Anyref);
        let mut body = vec![W::local_get("$func"), W::local_get("$this")];
        body.extend((0..EMITTED).map(|i| W::local_get(arg(i))));
        body.extend((EMITTED..WIDTH).map(|_| W::ref_null_any()));
        body.extend([W::local_get(COUNT), W::local_get("$meta"), W::ReturnCall(FRONTEND.into())]);
        forward.set_body(body);
        module.get_function_mut("fs_call_wide").unwrap().replace(forward);
        module.add_function(invoke());
    }
    module.function_tables.insert(
        TABLE.into(),
        StaticFunctionTable {
            growable: false,
            signature: SIG.into(),
            functions: table,
        },
    );
    Ok(())
}

fn frontend() -> WatFunction {
    let mut f = WatFunction::new(FRONTEND.trim_start_matches('$'));
    f.add_param("$func", &T::Anyref);
    f.add_param("$this", &T::Anyref);
    slots(&mut f);
    f.add_result(T::Anyref);
    f.add_local_exact("$function", T::r#ref("$Function"));
    f.add_local_exact("$strict", T::I32);
    f.add_local_exact("$code", T::I32);
    let args = (0..WIDTH)
        .map(|i| format!("local.get {} ", arg(i)))
        .collect::<String>()
        + "local.get $fs_scalar_count local.get $meta";
    let plain = crate::call_protocol::PLAIN;
    let mask = !(0xff ^ plain);
    let flip = 1 | crate::call_protocol::AGNOSTIC;
    f.add_instruction(W::Identifier(format!(
        "block $not_function (result anyref)
           local.get $func br_on_cast_fail $not_function anyref (ref $Function) local.set $function
           local.get $this ref.is_null
           local.get $function struct.get $Function $builtin i32.const 0 i32.lt_s i32.or
           if
             local.get $function struct.get $Function $this local.set $this
           end
           local.get $function struct.get $Function $strict
           global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {plain} i32.or i32.xor local.set $strict
           local.get $strict i32.const {mask} i32.and
           local.get $strict i32.const {flip} i32.and i32.const 1 i32.eq i32.or
           if
             local.get $function local.get $this {args} global.get {COLD_REF} return_call_ref {COLD_TYPE}
           end
           local.get $function struct.get $Function $scope local.get $this {args}
           local.get $function struct.get $Function $func local.tee $code global.set $fs_scalar_code
           local.get $code return_call_indirect {TABLE} (type {SIG})
         end
         drop global.get $fs_throw_not_callable_ref return_call_ref $fs_throw_type")));
    f
}

fn invoke() -> WatFunction {
    let mut f = table_function("fs_wide_invoke");
    f.add_local_exact("$level", T::I32);
    // `f.call(receiver, ...)` with more than four arguments for `f` exceeds
    // `fs_call_scalar_this`'s slots: the vector body takes those.
    let mut slow = vec![W::local_get("$scope"), W::local_get("$this")];
    slow.extend((0..WIDTH).map(|i| W::local_get(arg(i))));
    slow.extend([W::local_get(COUNT), W::local_get("$meta"), W::ReturnCall(FALLBACK.into())]);
    let mut body = vec![
        W::local_get(COUNT),
        W::i32_const(6),
        W::I32GtU,
        W::r#if(slow, None),
        W::call("$fs_call_enter"),
        W::local_set("$level"),
    ];
    body.extend([
        W::local_get(arg(0)),
        W::ref_test(T::r#ref("$Function")),
        W::I32Eqz,
        W::r#if(
            vec![
                W::global_get("$fs_call_target_not_callable_ref"),
                W::CallRef("$fs_throw_type".into()),
                W::Return,
            ],
            None,
        ),
    ]);
    body.extend([W::local_get(arg(0)), W::local_get(arg(1))]);
    body.extend((2..6).map(|i| W::local_get(arg(i))));
    body.extend([
        W::local_get(COUNT),
        W::i32_const(2),
        W::I32Sub,
        W::i32_const(0),
        W::local_get(COUNT),
        W::i32_const(2),
        W::I32GtS,
        W::Identifier("select".into()),
        W::ref_null_any(),
        W::call("$fs_call_scalar_this"),
        W::local_get("$level"),
        W::call("$fs_call_leave"),
    ]);
    f.set_body(body);
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn operands(n: usize) -> Vec<W> {
        let mut list = vec![W::local_get("$callee"), W::ref_null_any()];
        list.extend((0..n).map(|i| W::local_get(format!("$a{i}"))));
        list
    }

    #[test]
    fn widen_sites_pads_six_slot_calls_and_replaces_vectors() {
        // A six-slot site with five arguments.
        let mut six = operands(5);
        six.extend([W::ref_null_any(), W::i32_const(5), W::local_get("$meta"), W::call("$fs_call_wide")]);
        // A 7-argument call through the vector, nested in a block.
        let mut seven = operands(7);
        seven.extend([W::ArrayNewFixed("$JSArgs".into(), 7), W::ref_null_any(), W::call("$call_function")]);
        // Nine arguments and four-argument vectors keep their call.
        let mut nine = operands(9);
        nine.extend([W::ArrayNewFixed("$JSArgs".into(), 9), W::ref_null_any(), W::call("$call_function")]);
        let mut list = six.clone();
        list.push(W::block("$b", Signature::default(), seven.clone()));
        list.extend(nine.clone());
        assert_eq!(widen_sites(&mut list), 2);
        let mut expected = operands(5);
        expected.extend([W::ref_null_any(), W::ref_null_any(), W::ref_null_any(), W::i32_const(5), W::local_get("$meta"), W::call(FRONTEND)]);
        assert_eq!(list[..expected.len()], expected[..]);
        let W::Block { instructions, .. } = &list[expected.len()] else { panic!("block") };
        let mut wide = operands(7);
        wide.extend([W::ref_null_any(), W::i32_const(7), W::ref_null_any(), W::call(FRONTEND)]);
        assert_eq!(*instructions.borrow(), wide);
        assert_eq!(list[expected.len() + 1..], nine[..]);
    }

    #[test]
    fn wide_adapters_use_tail_return_call_indirect() {
        let artifact = crate::compile_javascript(
            "function w(a,b,c,d,e,f){return (a|0)+(f|0);} \
             function n(a,b){return (a|0)+(b|0);} \
             print(w(1,2,3,4,5,6) + w(1,2) + n(1,2,3,4,5,6));",
        )
        .unwrap();
        assert!(
            artifact
                .wat
                .contains("return_call_indirect $fs_wide_code_table (type $fs_wide_signature)"),
            "expected fs_wide_entry_* to tail-dispatch via return_call_indirect"
        );
        assert!(
            artifact
                .wat
                .contains("return_call_indirect $fs_scalar_code_table (type $fs_scalar_signature)"),
            "expected fs_wide_narrow to tail-dispatch via return_call_indirect"
        );
        assert!(
            artifact
                .wat
                .contains("return_call_indirect $fs_js_code_table (type $JSFunc)"),
            "expected fs_wide_fallback to tail-dispatch via return_call_indirect"
        );
    }
}
