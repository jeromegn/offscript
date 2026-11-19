//! Five/six arguments without changing the hot four-slot call ABI.
//!
//! Scalar-eligible functions share one runtime adapter and their sole body. Functions reading arguments 4/5 get a six-slot body and an adapter
//! for smaller calls. Escaping/observable argument vectors keep the fallback.
use anyhow::{Result, ensure};
use std::collections::BTreeSet;
use tarnik_ast::{
    Global, Signature, StaticFunctionTable, WasmType as T, WatFunction, WatInstruction as W,
    WatModule,
};
const WIDTH: usize = 6;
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
    for i in 0..WIDTH {
        f.add_param(arg(i), &T::Anyref);
    }
    f.add_param(COUNT, &T::I32);
    f.add_param("$meta", &T::Anyref);
}
fn values() -> Vec<W> {
    (0..WIDTH)
        .map(|i| W::local_get(arg(i)))
        .chain([W::local_get(COUNT), W::local_get("$meta")])
        .collect()
}
fn table_function(name: &str) -> WatFunction {
    let mut f = WatFunction::new(name.trim_start_matches('$'));
    f.add_param("$scope", &T::r#ref("$Scope"));
    f.add_param("$this", &T::Anyref);
    slots(&mut f);
    f.add_result(T::Anyref);
    f
}

// A wider signature can increase spill traffic throughout a long-running
// loop, while removing its one entry buffer saves very little. Keep that ABI
// until loop liveness can establish that the extra slots die before the loop.
fn keep_argument_abi(body: &[W], name: &str) -> bool {
    body.iter().any(|instruction| match instruction {
        W::Loop { .. } => true,
        W::ReturnCall(target) => target == name,
        W::Block { instructions, .. } => keep_argument_abi(&instructions.borrow(), name),
        W::If { then, r#else } => {
            keep_argument_abi(&then.borrow(), name)
                || r#else.as_ref().is_some_and(|body| keep_argument_abi(&body.borrow(), name))
        }
        W::Try { try_block, catches, catch_all } => {
            keep_argument_abi(&try_block.borrow(), name)
                || catches.iter().any(|(_, body)| keep_argument_abi(&body.borrow(), name))
                || catch_all.as_ref().is_some_and(|body| keep_argument_abi(&body.borrow(), name))
        }
        _ => false,
    })
}
fn buffer(f: &mut WatFunction) -> Vec<W> {
    f.add_local_exact("$buffer", T::ref_null("$JSArgs"));
    let mut body = vec![
        W::ref_null_any(),
        W::local_get(COUNT),
        W::ArrayNew("$JSArgs".into()),
        W::local_set("$buffer"),
    ];
    for i in 0..WIDTH {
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

pub(crate) fn install_stub(module: &mut WatModule) {
    let mut f = WatFunction::new("fs_call_wide");
    f.add_param("$func", &T::Anyref);
    f.add_param("$this", &T::Anyref);
    slots(&mut f);
    f.add_result(T::Anyref);
    let mut body = buffer(&mut f);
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

pub(crate) fn lower(
    module: &mut WatModule,
    base: Option<usize>,
    program: Option<&BTreeSet<String>>,
) -> Result<()> {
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
        // Self tail calls must retain the JSFunc ABI: a scalar adapter in
        // their cycle adds a frame on every iteration.
        if keep_argument_abi(&original.body.borrow(), name) {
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
        // <=4 actual arguments: supply undefined for the two missing slots.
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
        body.extend([
            W::ref_null_any(),
            W::ref_null_any(),
            W::local_get(COUNT),
            W::local_get("$meta"),
            code,
            W::CallIndirect {
                table: TABLE.into(),
                signature: SIG.into(),
            },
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
            W::global_get("$fs_scalar_code"),
            W::CallIndirect {
                table: "$fs_js_code_table".into(),
                signature: "$JSFunc".into(),
            },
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
            W::CallIndirect {
                table: "$fs_scalar_code_table".into(),
                signature: "$fs_scalar_signature".into(),
            },
        ]);
        narrow.set_body(body);
        module.add_function(narrow);
        let mut cold = module.get_function("fs_call_wide").unwrap().clone();
        cold.name = COLD.trim_start_matches('$').into();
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
        module
            .get_function_mut("fs_call_wide")
            .unwrap()
            .replace(frontend());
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
    let mut f = WatFunction::new("fs_call_wide");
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
    let mut body = vec![W::call("$fs_call_enter"), W::local_set("$level")];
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
