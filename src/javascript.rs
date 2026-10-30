//! Additional host capabilities used by classic JavaScript benchmarks.
use anyhow::{Context, Result};
use jawsm::WasmTranslator;
use num_bigint::BigUint;
use tarnik_ast::{Nullable, Signature, WasmType as T, WatFunction, WatInstruction as W};
use wasmtime::{Caller, Linker};

pub fn install(translator: &mut WasmTranslator) -> Result<()> {
    crate::collections::install(translator)?;
    let scope = T::Ref("$Scope".into(), Nullable::False);
    let args = T::Ref("$JSArgs".into(), Nullable::False);
    let mut setup = WatFunction::new("fs_js_install");
    let (namespace, _) = translator.module.add_data(utf16("JAWSM"));
    let (math_namespace, _) = translator.module.add_data(utf16("Math"));
    for (name, property, parameters, result) in [
        ("now", "hostNow", vec![], T::F64),
        ("random", "hostRandom", vec![], T::F64),
        ("log", "hostLog", vec![T::F64], T::F64),
        ("log2", "hostLog2", vec![T::F64], T::F64),
        ("log10", "hostLog10", vec![T::F64], T::F64),
        ("exp", "hostExp", vec![T::F64], T::F64),
        ("cbrt", "hostCbrt", vec![T::F64], T::F64),
        ("atan2", "hostAtan2", vec![T::F64, T::F64], T::F64),
        ("sin", "hostSin", vec![T::F64], T::F64),
        ("cos", "hostCos", vec![T::F64], T::F64),
        ("tan", "hostTan", vec![T::F64], T::F64),
        ("asin", "hostAsin", vec![T::F64], T::F64),
        ("acos", "hostAcos", vec![T::F64], T::F64),
        ("atan", "hostAtan", vec![T::F64], T::F64),
        ("expm1", "hostExpm1", vec![T::F64], T::F64),
        ("log1p", "hostLog1p", vec![T::F64], T::F64),
        ("sinh", "hostSinh", vec![T::F64], T::F64),
        ("cosh", "hostCosh", vec![T::F64], T::F64),
        ("tanh", "hostTanh", vec![T::F64], T::F64),
        ("asinh", "hostAsinh", vec![T::F64], T::F64),
        ("acosh", "hostAcosh", vec![T::F64], T::F64),
        ("atanh", "hostAtanh", vec![T::F64], T::F64),
        ("pow", "hostPow", vec![T::F64, T::F64], T::F64),
        (
            "format",
            "hostFormat",
            vec![T::F64, T::F64, T::F64, T::I32],
            T::I32,
        ),
    ] {
        translator.module.add_import(
            "ferroscript:js",
            name,
            T::Func {
                name: Some(format!("$fs_js_host_{name}")),
                signature: Box::new(Signature {
                    params: parameters.iter().cloned().map(|ty| (None, ty)).collect(),
                    result: Some(result),
                }),
            },
        );
        let function_name = format!("fs_js_{name}");
        let mut function = WatFunction::new(&function_name);
        for (name, ty) in [
            ("$scope", scope.clone()),
            ("$this", T::Anyref),
            ("$arguments", args.clone()),
            ("$meta", T::Anyref),
        ] {
            function.add_param(name, &ty);
        }
        function.add_result(T::Anyref);
        let math_builtin = matches!(
            name,
            "random"
                | "log"
                | "log2"
                | "log10"
                | "exp"
                | "cbrt"
                | "atan2"
                | "sin"
                | "cos"
                | "tan"
                | "asin"
                | "acos"
                | "atan"
                | "expm1"
                | "log1p"
                | "sinh"
                | "cosh"
                | "tanh"
                | "asinh"
                | "acosh"
                | "atanh"
                | "pow"
        );
        if math_builtin {
            function.add_instructions(vec![W::local_get("$meta"), W::call("$fs_require_call")]);
        }
        for (index, ty) in parameters.iter().enumerate() {
            if *ty == T::I32 {
                function.add_instruction(W::global_get("$free_memory_offset"));
            } else {
                function.add_instructions(vec![
                    W::local_get("$arguments"),
                    W::i32_const(index as i32),
                    W::call("$get_arguments_element"),
                    W::call("$ToNumber"),
                    W::struct_get("$Number", "$value"),
                ]);
            }
        }
        function.add_instruction(W::call(format!("$fs_js_host_{name}")));
        if name == "format" {
            function.add_local_exact("$length", T::I32);
            function.add_instructions(vec![
                W::local_set("$length"),
                W::global_get("$free_memory_offset"),
                W::local_get("$length"),
                W::call("$memory_to_string"),
            ]);
        } else {
            function.add_instruction(W::call("$new_number"));
        }
        translator.module.add_function(function);
        let (key, _) = translator.module.add_data(utf16(if math_builtin { name } else { property }));
        setup.add_instructions(vec![
            W::global_get("$global_scope"),
            W::ref_cast(scope.clone()),
            W::i32_const(if math_builtin { math_namespace } else { namespace } as i32),
            W::call("$get_variable"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(scope.clone()),
            W::ref_func(format!("${function_name}")),
            W::ref_null_any(),
        ]);
        if math_builtin {
            setup.add_instructions(vec![
                W::call("$new_function"), W::i32_const(key as i32),
                W::i32_const(parameters.len() as i32), W::call("$fs_named_builtin"),
                W::i32_const(5), W::i32_const(0), W::struct_new("$Property"),
            ]);
        } else {
            setup.add_instruction(W::call("$create_property_function"));
        }
        setup.add_instruction(W::call("$set_property"));
    }
    // Bulk numeric builtins stay in Wasm. Fold in source order and coerce every
    // argument, including those after NaN; f64.min/max preserve signed zero.
    for (name, initial, operation) in [
        ("min", "inf", "min"),
        ("max", "-inf", "max"),
    ] {
        let function_name = format!("fs_js_math_{name}");
        let mut function = WatFunction::new(&function_name);
        for (name, ty) in [
            ("$scope", scope.clone()),
            ("$this", T::Anyref),
            ("$arguments", args.clone()),
            ("$meta", T::Anyref),
        ] {
            function.add_param(name, &ty);
        }
        function.add_result(T::Anyref);
        function.add_instructions(vec![W::local_get("$meta"), W::call("$fs_require_call")]);
        function.add_local_exact("$i", T::I32);
        function.add_local_exact("$length", T::I32);
        function.add_local_exact("$result", T::F64);
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            r#"
            local.get $arguments array.len local.set $length
            f64.const {initial} local.set $result
            block $done loop $values
                local.get $i local.get $length i32.ge_u br_if $done
                local.get $result
                local.get $arguments local.get $i array.get $JSArgs
                call $ToNumber struct.get $Number $value
                f64.{operation} local.set $result
                local.get $i i32.const 1 i32.add local.set $i br $values
            end end
            local.get $result call $new_number
            "#
        ))));
        translator.module.add_function(function);
        let (key, _) = translator.module.add_data(utf16(name));
        setup.add_instructions(vec![
            W::global_get("$global_scope"),
            W::ref_cast(scope.clone()),
            W::i32_const(math_namespace as i32),
            W::call("$get_variable"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(scope.clone()),
            W::ref_func(format!("${function_name}")),
            W::ref_null_any(),
            W::call("$new_function"),
            W::i32_const(key as i32),
            W::i32_const(2),
            W::call("$fs_named_builtin"),
            W::i32_const(5),
            W::i32_const(0),
            W::struct_new("$Property"),
            W::call("$set_property"),
        ]);
    }
    // A scaled sum of squares avoids intermediate overflow and underflow while
    // retaining one guest-side pass and no temporary argument collection.
    let mut hypot = WatFunction::new("fs_js_math_hypot");
    for (name, ty) in [
        ("$scope", scope.clone()),
        ("$this", T::Anyref),
        ("$arguments", args.clone()),
        ("$meta", T::Anyref),
    ] {
        hypot.add_param(name, &ty);
    }
    hypot.add_result(T::Anyref);
    hypot.add_instructions(vec![W::local_get("$meta"), W::call("$fs_require_call")]);
    for (name, ty) in [
        ("$i", T::I32),
        ("$length", T::I32),
        ("$nan", T::I32),
        ("$infinite", T::I32),
        ("$value", T::F64),
        ("$magnitude", T::F64),
        ("$scale", T::F64),
        ("$sum", T::F64),
        ("$ratio", T::F64),
    ] {
        hypot.add_local_exact(name, ty);
    }
    hypot.add_instruction(W::Identifier(crate::allocator::flat_body(r#"
        local.get $arguments array.len local.set $length
        block $done loop $values
            local.get $i local.get $length i32.ge_u br_if $done
            local.get $arguments local.get $i array.get $JSArgs
            call $ToNumber struct.get $Number $value local.set $value
            local.get $value local.get $value f64.ne
            if i32.const 1 local.set $nan end
            local.get $value f64.abs local.tee $magnitude
            f64.const inf f64.eq
            if
                i32.const 1 local.set $infinite
            else
                local.get $magnitude f64.const 0 f64.gt
                if
                    local.get $magnitude local.get $scale f64.gt
                    if
                        local.get $scale local.get $magnitude f64.div local.set $ratio
                        local.get $ratio local.get $ratio f64.mul
                        local.get $sum f64.mul f64.const 1 f64.add local.set $sum
                        local.get $magnitude local.set $scale
                    else
                        local.get $magnitude local.get $scale f64.div local.set $ratio
                        local.get $ratio local.get $ratio f64.mul
                        local.get $sum f64.add local.set $sum
                    end
                end
            end
            local.get $i i32.const 1 i32.add local.set $i br $values
        end end
        local.get $infinite if f64.const inf call $new_number return end
        local.get $nan if f64.const nan call $new_number return end
        local.get $scale local.get $sum f64.sqrt f64.mul call $new_number
    "#)));
    translator.module.add_function(hypot);
    let (hypot_key, _) = translator.module.add_data(utf16("hypot"));
    setup.add_instructions(vec![
        W::global_get("$global_scope"), W::ref_cast(scope.clone()),
        W::i32_const(math_namespace as i32), W::call("$get_variable"),
        W::i32_const(hypot_key as i32),
        W::global_get("$global_scope"), W::ref_cast(scope.clone()),
        W::ref_func("$fs_js_math_hypot"), W::ref_null_any(),
        W::call("$new_function"), W::i32_const(hypot_key as i32),
        W::i32_const(2), W::call("$fs_named_builtin"),
        W::i32_const(5), W::i32_const(0), W::struct_new("$Property"),
        W::call("$set_property"),
    ]);
    // Square root is a core Wasm operation; avoid a host crossing per call.
    let mut sqrt = WatFunction::new("fs_js_math_sqrt");
    for (name, ty) in [
        ("$scope", scope.clone()),
        ("$this", T::Anyref),
        ("$arguments", args.clone()),
        ("$meta", T::Anyref),
    ] {
        sqrt.add_param(name, &ty);
    }
    sqrt.add_result(T::Anyref);
    sqrt.add_instructions(vec![
        W::local_get("$meta"), W::call("$fs_require_call"),
        W::local_get("$arguments"), W::i32_const(0), W::call("$get_arguments_element"),
        W::call("$ToNumber"), W::struct_get("$Number", "$value"),
        W::Identifier(crate::allocator::flat_body("f64.sqrt")), W::call("$new_number"),
    ]);
    translator.module.add_function(sqrt);
    let (sqrt_key, _) = translator.module.add_data(utf16("sqrt"));
    setup.add_instructions(vec![
        W::global_get("$global_scope"), W::ref_cast(scope.clone()),
        W::i32_const(math_namespace as i32), W::call("$get_variable"),
        W::i32_const(sqrt_key as i32),
        W::global_get("$global_scope"), W::ref_cast(scope.clone()),
        W::ref_func("$fs_js_math_sqrt"), W::ref_null_any(), W::call("$new_function"),
        W::i32_const(sqrt_key as i32), W::i32_const(1), W::call("$fs_named_builtin"),
        W::i32_const(5), W::i32_const(0), W::struct_new("$Property"), W::call("$set_property"),
    ]);
    // Round binary64 directly to binary16, then widen the exact half value
    // back to binary64. This uses the source significand bits so an f32
    // intermediate cannot introduce double rounding around half-way cases.
    let mut f16round = WatFunction::new("fs_js_math_f16round");
    for (name, ty) in [
        ("$scope", scope.clone()),
        ("$this", T::Anyref),
        ("$arguments", args.clone()),
        ("$meta", T::Anyref),
    ] {
        f16round.add_param(name, &ty);
    }
    f16round.add_result(T::Anyref);
    for (name, ty) in [
        ("$number", T::Ref("$Number".into(), Nullable::False)),
        ("$value", T::F64),
        ("$bits", T::I64),
        ("$sign", T::I64),
        ("$expbits", T::I32),
        ("$exponent", T::I32),
        ("$shift", T::I32),
        ("$mantissa", T::I64),
        ("$remainder", T::I64),
        ("$halfway", T::I64),
        ("$significand", T::I32),
        ("$wide_exp", T::I32),
        ("$result_bits", T::I64),
    ] {
        f16round.add_local_exact(name, ty);
    }
    f16round.add_instructions(vec![W::local_get("$meta"), W::call("$fs_require_call")]);
    f16round.add_instruction(W::Identifier(crate::allocator::flat_body(r#"
        local.get $arguments i32.const 0 call $get_arguments_element call $ToNumber local.set $number
        local.get $number struct.get $Number $value local.tee $value
        i64.reinterpret_f64 local.tee $bits
        i64.const -9223372036854775808 i64.and local.set $sign
        local.get $bits i64.const 52 i64.shr_u i64.const 2047 i64.and i32.wrap_i64 local.set $expbits
        local.get $expbits i32.const 2047 i32.eq
        if local.get $number return end
        local.get $value f64.const 0 f64.eq
        if local.get $number return end
        local.get $expbits i32.eqz
        if
            local.get $sign f64.reinterpret_i64 call $new_number return
        end
        local.get $expbits i32.const 1023 i32.sub local.set $exponent
        local.get $exponent i32.const 15 i32.gt_s
        if
            local.get $sign i64.const 9218868437227405312 i64.or f64.reinterpret_i64 call $new_number return
        end
        local.get $bits i64.const 4503599627370495 i64.and
        i64.const 4503599627370496 i64.or local.set $mantissa
        local.get $exponent i32.const -14 i32.ge_s
        if
            local.get $mantissa i64.const 42 i64.shr_u i32.wrap_i64 local.set $significand
            local.get $mantissa i64.const 4398046511103 i64.and local.set $remainder
            local.get $remainder i64.const 2199023255552 i64.gt_u
            local.get $remainder i64.const 2199023255552 i64.eq
            local.get $significand i32.const 1 i32.and i32.const 1 i32.eq i32.and
            i32.or
            if local.get $significand i32.const 1 i32.add local.set $significand end
            local.get $significand i32.const 2048 i32.eq
            if
                i32.const 1024 local.set $significand
                local.get $exponent i32.const 1 i32.add local.set $exponent
            end
            local.get $exponent i32.const 15 i32.gt_s
            if
                local.get $sign i64.const 9218868437227405312 i64.or f64.reinterpret_i64 call $new_number return
            end
            local.get $exponent i32.const 1023 i32.add i64.extend_i32_u
            i64.const 52 i64.shl
            local.get $significand i32.const 1024 i32.sub i64.extend_i32_u
            i64.const 42 i64.shl i64.or
            local.get $sign i64.or local.set $result_bits
            local.get $result_bits local.get $bits i64.eq
            if local.get $number return end
            local.get $result_bits f64.reinterpret_i64 call $new_number return
        end
        local.get $exponent i32.const -25 i32.lt_s
        if local.get $sign f64.reinterpret_i64 call $new_number return end
        i32.const 28 local.get $exponent i32.sub local.set $shift
        local.get $mantissa local.get $shift i64.extend_i32_u i64.shr_u
        i32.wrap_i64 local.set $significand
        local.get $mantissa
        i64.const 1 local.get $shift i64.extend_i32_u i64.shl i64.const 1 i64.sub i64.and
        local.set $remainder
        i64.const 1 local.get $shift i32.const 1 i32.sub i64.extend_i32_u i64.shl local.set $halfway
        local.get $remainder local.get $halfway i64.gt_u
        local.get $remainder local.get $halfway i64.eq
        local.get $significand i32.const 1 i32.and i32.const 1 i32.eq i32.and
        i32.or
        if local.get $significand i32.const 1 i32.add local.set $significand end
        local.get $significand i32.eqz
        if local.get $sign f64.reinterpret_i64 call $new_number return end
        i32.const -14 local.set $wide_exp
        block $normalized
            loop $normalize
                local.get $significand i32.const 1024 i32.ge_u br_if $normalized
                local.get $significand i32.const 1 i32.shl local.set $significand
                local.get $wide_exp i32.const 1 i32.sub local.set $wide_exp
                br $normalize
            end
        end
        local.get $wide_exp i32.const 1023 i32.add i64.extend_i32_u
        i64.const 52 i64.shl
        local.get $significand i32.const 1024 i32.sub i64.extend_i32_u
        i64.const 42 i64.shl i64.or
        local.get $sign i64.or local.set $result_bits
        local.get $result_bits local.get $bits i64.eq
        if local.get $number return end
        local.get $result_bits f64.reinterpret_i64 call $new_number
    "#)));
    translator.module.add_function(f16round);
    let (f16round_key, _) = translator.module.add_data(utf16("f16round"));
    setup.add_instructions(vec![
        W::global_get("$global_scope"), W::ref_cast(scope.clone()),
        W::i32_const(math_namespace as i32), W::call("$get_variable"),
        W::i32_const(f16round_key as i32),
        W::global_get("$global_scope"), W::ref_cast(scope.clone()),
        W::ref_func("$fs_js_math_f16round"), W::ref_null_any(), W::call("$new_function"),
        W::i32_const(f16round_key as i32), W::i32_const(1), W::call("$fs_named_builtin"),
        W::i32_const(5), W::i32_const(0), W::struct_new("$Property"), W::call("$set_property"),
    ]);
    // Replace the standalone JAWSM TypeError stub with Ferroscript's Number
    // host operation and shared BigInt implementation. The base runtime itself
    // never references Ferroscript-only host imports.
    let mut exponentiation_module = tarnik_ast::WatModule::new();
    crate::ecmascript::raw(
        &mut exponentiation_module,
        "exp",
        &[("$arg1", T::Anyref), ("$arg2", T::Anyref)],
        Some(T::Anyref),
        &[],
        r#"
            local.get $arg1 ref.test (ref $Number)
            local.get $arg2 ref.test (ref $Number)
            i32.and
            if
                local.get $arg1 ref.cast (ref $Number) struct.get $Number $value
                local.get $arg2 ref.cast (ref $Number) struct.get $Number $value
                call $fs_js_host_pow call $new_number return
            end
            local.get $arg1 call $ToNumeric local.set $arg1
            local.get $arg2 call $ToNumeric local.set $arg2
            local.get $arg1 ref.test (ref $Number)
            local.get $arg2 ref.test (ref $Number)
            i32.and
            if
                local.get $arg1 ref.cast (ref $Number) struct.get $Number $value
                local.get $arg2 ref.cast (ref $Number) struct.get $Number $value
                call $fs_js_host_pow call $new_number return
            end
            local.get $arg1 ref.test (ref $BigInt)
            local.get $arg2 ref.test (ref $BigInt)
            i32.and
            if
                local.get $arg1 ref.cast (ref $BigInt)
                local.get $arg2 ref.cast (ref $BigInt)
                call $fs_bigint_pow return
            end
            call $fs_exp_mixed_type_error
        "#,
    );
    let replacement = exponentiation_module
        .get_function("exp")
        .context("failed to build Ferroscript exponentiation function")?
        .clone();
    translator
        .module
        .get_function_mut("exp")
        .context("missing base exponentiation function")?
        .replace(replacement);
    translator.module.add_function(setup);
    translator
        .function_stack
        .last_mut()
        .context("missing script body")?
        .prepend_instructions(vec![W::call("$fs_js_install")]);
    Ok(())
}

fn ecma_number_exponentiate(base: f64, exponent: f64) -> f64 {
    if exponent.is_nan() {
        return f64::NAN;
    }
    if exponent == 0.0 {
        return 1.0;
    }
    if base.is_nan() {
        return f64::NAN;
    }
    let odd_integer = exponent.is_finite()
        && exponent.fract() == 0.0
        && exponent.abs() < 9_007_199_254_740_992.0
        && ((exponent as i64) & 1) != 0;

    if base.is_infinite() {
        let negative_result = base.is_sign_negative() && odd_integer;
        if exponent > 0.0 {
            return if negative_result { f64::NEG_INFINITY } else { f64::INFINITY };
        }
        return if negative_result { -0.0 } else { 0.0 };
    }
    if base == 0.0 {
        let negative_result = base.is_sign_negative() && odd_integer;
        if exponent > 0.0 {
            return if negative_result { -0.0 } else { 0.0 };
        }
        return if negative_result { f64::NEG_INFINITY } else { f64::INFINITY };
    }
    if exponent.is_infinite() {
        let magnitude = base.abs();
        if magnitude == 1.0 {
            return f64::NAN;
        }
        if exponent.is_sign_positive() {
            return if magnitude > 1.0 { f64::INFINITY } else { 0.0 };
        }
        return if magnitude > 1.0 { 0.0 } else { f64::INFINITY };
    }
    if base < 0.0 && exponent.fract() != 0.0 {
        return f64::NAN;
    }
    base.powf(exponent)
}

pub fn link_host(linker: &mut Linker<crate::host::Host>) -> wasmtime::Result<()> {
    linker.func_wrap(
        "ferroscript:weak",
        "sentinel",
        |mut caller: Caller<'_, crate::host::Host>,
         kind: i32,
         id: f64,
         order: f64|
         -> wasmtime::Result<Option<wasmtime::Rooted<wasmtime::AnyRef>>> {
            caller.data_mut().import_calls += 1;
            let sentinel = crate::host::Sentinel {
                kind,
                id: id as u64,
                order: order as u64,
                deaths: caller.data().weak.clone(),
            };
            let extern_ref = wasmtime::ExternRef::new(&mut caller, sentinel)?;
            Ok(Some(wasmtime::AnyRef::convert_extern(&mut caller, extern_ref)?))
        },
    )?;
    linker.func_wrap(
        "ferroscript:weak",
        "pop_slot",
        |caller: Caller<'_, crate::host::Host>| -> i32 {
            caller.data().weak.pop_slot().map_or(-1, |slot| slot as i32)
        },
    )?;
    linker.func_wrap(
        "ferroscript:weak",
        "pop_cell",
        |caller: Caller<'_, crate::host::Host>, kind: i32| -> f64 {
            caller.data().weak.pop_cell(kind).map_or(-1.0, |cell| cell as f64)
        },
    )?;
    linker.func_wrap(
        "ferroscript:weak",
        "collect",
        |mut caller: Caller<'_, crate::host::Host>| -> wasmtime::Result<()> {
            caller.data_mut().import_calls += 1;
            caller.gc(None)
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "random",
        |mut caller: Caller<'_, crate::host::Host>| {
            caller.data_mut().import_calls += 1;
            rand::random::<f64>()
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "now",
        |mut caller: Caller<'_, crate::host::Host>| -> f64 {
            caller.data_mut().import_calls += 1;
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock before Unix epoch")
                .as_millis() as f64
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "log",
        |mut caller: Caller<'_, crate::host::Host>, value: f64| {
            caller.data_mut().import_calls += 1;
            value.ln()
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "log2",
        |mut caller: Caller<'_, crate::host::Host>, value: f64| {
            caller.data_mut().import_calls += 1;
            value.log2()
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "log10",
        |mut caller: Caller<'_, crate::host::Host>, value: f64| {
            caller.data_mut().import_calls += 1;
            value.log10()
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "exp",
        |mut caller: Caller<'_, crate::host::Host>, value: f64| {
            caller.data_mut().import_calls += 1;
            value.exp()
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "cbrt",
        |mut caller: Caller<'_, crate::host::Host>, value: f64| {
            caller.data_mut().import_calls += 1;
            value.cbrt()
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "atan2",
        |mut caller: Caller<'_, crate::host::Host>, y: f64, x: f64| {
            caller.data_mut().import_calls += 1;
            ecmascript_atan2(y, x)
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "sin",
        |mut caller: Caller<'_, crate::host::Host>, value: f64| {
            caller.data_mut().import_calls += 1;
            value.sin()
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "cos",
        |mut caller: Caller<'_, crate::host::Host>, value: f64| {
            caller.data_mut().import_calls += 1;
            value.cos()
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "tan",
        |mut caller: Caller<'_, crate::host::Host>, value: f64| {
            caller.data_mut().import_calls += 1;
            value.tan()
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "asin",
        |mut caller: Caller<'_, crate::host::Host>, value: f64| {
            caller.data_mut().import_calls += 1;
            value.asin()
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "acos",
        |mut caller: Caller<'_, crate::host::Host>, value: f64| {
            caller.data_mut().import_calls += 1;
            value.acos()
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "atan",
        |mut caller: Caller<'_, crate::host::Host>, value: f64| {
            caller.data_mut().import_calls += 1;
            value.atan()
        },
    )?;
    macro_rules! host_unary_math {
        ($name:literal, $method:ident) => {
            linker.func_wrap(
                "ferroscript:js",
                $name,
                |mut caller: Caller<'_, crate::host::Host>, value: f64| {
                    caller.data_mut().import_calls += 1;
                    value.$method()
                },
            )?;
        };
    }
    host_unary_math!("expm1", exp_m1);
    host_unary_math!("log1p", ln_1p);
    host_unary_math!("sinh", sinh);
    host_unary_math!("cosh", cosh);
    host_unary_math!("tanh", tanh);
    host_unary_math!("asinh", asinh);
    host_unary_math!("acosh", acosh);
    host_unary_math!("atanh", atanh);
    linker.func_wrap(
        "ferroscript:js",
        "sqrt",
        |mut caller: Caller<'_, crate::host::Host>, value: f64| {
            caller.data_mut().import_calls += 1;
            value.sqrt()
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "pow",
        |mut caller: Caller<'_, crate::host::Host>, base: f64, exponent: f64| {
            caller.data_mut().import_calls += 1;
            ecma_number_exponentiate(base, exponent)
        },
    )?;
    linker.func_wrap(
        "ferroscript:js",
        "format",
        |mut caller: Caller<'_, crate::host::Host>,
         value: f64,
         digits: f64,
         precision: f64,
         pointer: i32|
         -> wasmtime::Result<i32> {
            caller.data_mut().import_calls += 1;
            let text = format_number(value, digits, precision as i32)
                .map_err(|e| wasmtime::Error::msg(e.to_string()))?;
            let memory = caller
                .get_export("memory")
                .and_then(|e| e.into_memory())
                .ok_or_else(|| wasmtime::Error::msg("missing guest memory"))?;
            let start = usize::try_from(pointer)
                .map_err(|_| wasmtime::Error::msg("invalid format pointer"))?;
            let end = start
                .checked_add(text.len())
                .ok_or_else(|| wasmtime::Error::msg("format pointer overflow"))?;
            if end > memory.data_size(&caller) {
                let pages = (end - memory.data_size(&caller)).div_ceil(65536);
                memory.grow(&mut caller, pages as u64)?;
            }
            memory.write(&mut caller, start, text.as_bytes())?;
            Ok(text.len() as i32)
        },
    )?;
    Ok(())
}

fn ecmascript_atan2(y: f64, x: f64) -> f64 {
    use std::f64::consts::PI;

    if y.is_nan() || x.is_nan() {
        return f64::NAN;
    }
    let negative_y = y.is_sign_negative();
    let signed = |magnitude: f64| {
        if negative_y {
            -magnitude
        } else {
            magnitude
        }
    };
    if y == 0.0 {
        return if x.is_sign_negative() {
            signed(PI)
        } else {
            y
        };
    }
    if x == 0.0 {
        return signed(PI / 2.0);
    }
    if y.is_infinite() {
        return if x.is_infinite() {
            signed(if x.is_sign_negative() {
                3.0 * PI / 4.0
            } else {
                PI / 4.0
            })
        } else {
            signed(PI / 2.0)
        };
    }
    if x.is_infinite() {
        return if x.is_sign_negative() {
            signed(PI)
        } else {
            signed(0.0)
        };
    }
    y.atan2(x)
}

// Exact binary64 -> decimal rounding. ECMAScript breaks ties toward the larger
// magnitude here; Rust's default formatting uses ties to even.
fn rounded_decimal(value: f64, scale: i32) -> String {
    let (numerator, denominator) = binary_ratio(value);
    rounded_decimal_ratio(numerator, denominator, scale)
}

fn binary_ratio(value: f64) -> (BigUint, BigUint) {
    let bits = value.abs().to_bits();
    let exponent = ((bits >> 52) & 2047) as i32;
    let mantissa = (bits & ((1_u64 << 52) - 1)) | if exponent == 0 { 0 } else { 1_u64 << 52 };
    let shift = if exponent == 0 {
        -1074
    } else {
        exponent - 1023 - 52
    };
    let mut numerator = BigUint::from(mantissa);
    let mut denominator = BigUint::from(1_u8);
    if shift >= 0 {
        numerator <<= shift as usize;
    } else {
        denominator <<= (-shift) as usize;
    }
    (numerator, denominator)
}

fn rounded_decimal_ratio(mut numerator: BigUint, mut denominator: BigUint, scale: i32) -> String {
    let factor = BigUint::from(10_u8).pow(scale.unsigned_abs());
    if scale >= 0 {
        numerator *= factor;
    } else {
        denominator *= factor;
    }
    ((&numerator * 2_u8 + &denominator) / (denominator * 2_u8)).to_string()
}

fn compare_with_power_of_ten(value: f64, power: i32) -> std::cmp::Ordering {
    let (numerator, denominator) = binary_ratio(value);
    let ten = BigUint::from(10_u8).pow(power.unsigned_abs());
    if power >= 0 {
        numerator.cmp(&(denominator * ten))
    } else {
        (numerator * ten).cmp(&denominator)
    }
}

// mode: 0 fixed, 1 precision, 2 exponential with `digits` fraction digits,
// 3 exponential with the shortest round-trip digits (digits ignored).
fn format_number(value: f64, digits: f64, mode: i32) -> Result<String> {
    let digits = if digits.is_nan() { 0 } else { digits as i32 };
    let precision = mode == 1;
    anyhow::ensure!(
        (if precision { 1 } else { 0 }..=100).contains(&digits),
        "invalid formatting digits"
    );
    if !value.is_finite() {
        return Ok(if value.is_nan() {
            "NaN"
        } else if value < 0.0 {
            "-Infinity"
        } else {
            "Infinity"
        }
        .into());
    }
    let sign = if value < 0.0 { "-" } else { "" };
    if mode == 3 {
        if value == 0.0 {
            return Ok("0e+0".into());
        }
        let text = format!("{:e}", value.abs());
        let (mantissa, exponent) = text.split_once('e').context("missing decimal exponent")?;
        return Ok(format!("{sign}{mantissa}e{:+}", exponent.parse::<i32>()?));
    }
    if precision || mode == 2 {
        // Exponential output rounds to digits + 1 significant digits.
        let digits = if mode == 2 { digits + 1 } else { digits };
        let mut exponent = if value == 0.0 {
            0
        } else {
            value.abs().log10().floor() as i32
        };
        let mut rounded = rounded_decimal(value, digits - 1 - exponent);
        let mut exponent_rounded_up = false;
        while value != 0.0 {
            if rounded.len() > digits as usize {
                exponent += 1;
                exponent_rounded_up = true;
            } else if rounded.len() < digits as usize {
                exponent -= 1;
            } else {
                // A rounded significand exactly equal to 1 followed by zeros
                // is ambiguous: the input may lie just below the estimated
                // power of ten. Resolve only this boundary with exact binary
                // arithmetic; all other cases are determined by the rounded
                // integer's digit count.
                let is_power_boundary = rounded.as_bytes().first() == Some(&b'1')
                    && rounded.as_bytes()[1..].iter().all(|digit| *digit == b'0');
                if exponent_rounded_up
                    || !is_power_boundary
                    || compare_with_power_of_ten(value, exponent) != std::cmp::Ordering::Less
                {
                    break;
                }
                exponent -= 1;
            }
            rounded = rounded_decimal(value, digits - 1 - exponent);
        }
        while rounded.len() < digits as usize {
            rounded.insert(0, '0');
        }
        if mode == 2 || exponent < -6 || exponent >= digits {
            let fraction = if digits > 1 {
                format!(".{}", &rounded[1..])
            } else {
                String::new()
            };
            return Ok(format!("{sign}{}{fraction}e{exponent:+}", &rounded[..1]));
        }
        return Ok(format!(
            "{sign}{}",
            decimal_point(rounded, digits - 1 - exponent)
        ));
    }
    if value.abs() >= 1e21 {
        let text = format!("{value:e}");
        let (mantissa, exponent) = text.split_once('e').context("missing decimal exponent")?;
        return Ok(format!("{mantissa}e{:+}", exponent.parse::<i32>()?));
    }
    Ok(format!(
        "{sign}{}",
        decimal_point(rounded_decimal(value, digits), digits)
    ))
}

fn decimal_point(mut digits: String, scale: i32) -> String {
    if scale <= 0 {
        digits.extend(std::iter::repeat_n('0', (-scale) as usize));
    } else {
        while digits.len() <= scale as usize {
            digits.insert(0, '0');
        }
        digits.insert(digits.len() - scale as usize, '.');
    }
    digits
}

fn utf16(value: &str) -> Vec<u8> {
    value.encode_utf16().flat_map(u16::to_le_bytes).collect()
}
