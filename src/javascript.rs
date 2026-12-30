//! Additional host capabilities used by classic JavaScript benchmarks.
#[cfg(not(offscript_compact))]
use anyhow::{Context, Result};
#[cfg(not(offscript_compact))]
use jawsm::WasmTranslator;
#[cfg(not(offscript_compact))]
use tarnik_ast::{Nullable, Signature, WasmType as T, WatFunction, WatInstruction as W};
use wasmtime::{Caller, Linker};

#[cfg(not(offscript_compact))]
pub fn install(translator: &mut WasmTranslator) -> Result<()> {
    crate::collections::install(translator)?;
    crate::embedding::install_module_host(&mut translator.module);
    crate::equality::install(&mut translator.module);
    crate::lookups::install_site_paths(&mut translator.module)?;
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
        ("hypot", "hostHypot", vec![T::F64, T::F64], T::F64),
        // Tests pin the local time zone (docs/date-local-time.md): one
        // character code at a time, then select the zone by that name.
        ("local_zone_push", "hostLocalZonePush", vec![T::F64], T::F64),
        ("local_zone_select", "hostLocalZoneSelect", vec![], T::F64),
    ] {
        translator.module.add_import(
            "offscript:js",
            name,
            T::Func {
                name: Some(format!("$fs_js_host_{name}").into()),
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
        for index in 0..parameters.len() {
            function.add_instructions(vec![
                W::local_get("$arguments"),
                W::i32_const(index as i32),
                W::call("$get_arguments_element"),
                W::call("$ToNumber"),
                W::struct_get("$Number", "$value"),
            ]);
        }
        function.add_instructions(vec![
            W::call(format!("$fs_js_host_{name}")),
            W::call("$new_number"),
        ]);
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
    // Local time (docs/date-local-time.md): the runtime's stubs call the
    // host's zone, and selecting a zone empties the runtime's offset cache.
    for (name, stub, result) in [
        ("local_offset", "fs_date_host_offset", T::F64),
        ("local_period_start", "fs_date_host_period_start", T::F64),
        ("local_period_end", "fs_date_host_period_end", T::F64),
        ("local_abbreviation", "fs_date_host_abbreviation", T::I64),
    ] {
        translator.module.add_import(
            "offscript:js",
            name,
            T::Func {
                name: Some(format!("$fs_js_host_{name}").into()),
                signature: Box::new(Signature { params: vec![(None, T::F64)], result: Some(result.clone()) }),
            },
        );
        let mut function = WatFunction::new(stub);
        function.add_param("$time", &T::F64);
        function.add_result(result);
        function.add_instructions(vec![W::local_get("$time"), W::call(format!("$fs_js_host_{name}"))]);
        translator.module.get_function_mut(stub).context("local-time stub")?.replace(function);
    }
    translator
        .module
        .get_function_mut("fs_js_local_zone_select")
        .context("zone select")?
        .body
        .borrow_mut()
        .insert(0, W::call("$fs_date_cache_reset"));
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
    // Math.hypot folds the two-argument hypot from libm over its arguments, as
    // QuickJS does: hypot(hypot(a, b), c) and so on. Each argument is converted
    // in order, before any result is produced. One argument gives |a|, none gives 0.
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
        ("$value", T::F64),
        ("$sum", T::F64),
    ] {
        hypot.add_local_exact(name, ty);
    }
    hypot.add_instruction(W::Identifier(crate::allocator::flat_body(r#"
        local.get $arguments array.len local.set $length
        local.get $length i32.eqz
        if f64.const 0 call $new_number return end
        local.get $arguments i32.const 0 array.get $JSArgs
        call $ToNumber struct.get $Number $value local.set $sum
        local.get $length i32.const 1 i32.eq
        if local.get $sum f64.abs call $new_number return end
        i32.const 1 local.set $i
        block $done loop $values
            local.get $i local.get $length i32.ge_u br_if $done
            local.get $arguments local.get $i array.get $JSArgs
            call $ToNumber struct.get $Number $value local.set $value
            local.get $sum local.get $value call $fs_js_host_hypot local.set $sum
            local.get $i i32.const 1 i32.add local.set $i br $values
        end end
        local.get $sum call $new_number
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
    // Replace the standalone JAWSM TypeError stub with Offscript's Number
    // host operation and shared BigInt implementation. The base runtime itself
    // never references Offscript-only host imports.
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
        .context("failed to build Offscript exponentiation function")?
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

pub(crate) fn ecma_number_exponentiate(base: f64, exponent: f64) -> f64 {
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
    crate::musl_math::pow(base, exponent)
}

/// Discard the pages of the run `id` (first 64 KiB page times 2^17 plus the
/// page count) of the calling instance's memory, so they read as zero and are
/// no longer resident. The run lies beyond the memory's initial image (it
/// came from `memory.grow`), where discarded pages are zero-filled.
pub(crate) fn discard_linear_run<T: 'static>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, memory: wasmtime::Memory, id: u64,
) -> usize {
    let start = (id >> 17) as usize * 65536;
    let length = (id & 0x1ffff) as usize * 65536;
    discard_linear_range(store, memory, start, length)
}

/// Discard only whole anonymous pages inside a region proven unused by the
/// runtime. Never modify an external memory or a file-mapped placed-data range.
pub(crate) fn discard_linear_range<T: 'static>(
    store: &mut impl wasmtime::AsContextMut<Data = T>, memory: wasmtime::Memory,
    start: usize, length: usize,
) -> usize {
    #[cfg(target_os = "linux")]
    {
        let page = rustix::param::page_size();
        let Some(end) = start.checked_add(length) else { return 0 };
        let start = start.next_multiple_of(page);
        let end = end / page * page;
        if start >= end { return 0; }
        let data = memory.data_mut(store);
        let Some(run) = data.get_mut(start..end) else { return 0 };
        if wasmtime::offscript_file_mapped(run.as_ptr(), run.len()) { return 0; }
        // SAFETY: this checked range contains only complete pages that the
        // caller proved dead. It stays mapped and becomes zero-filled.
        if unsafe { rustix::mm::madvise(run.as_mut_ptr().cast(), run.len(),
            rustix::mm::Advice::LinuxDontNeed) }.is_ok() { run.len() } else { 0 }
    }
    #[cfg(not(target_os = "linux"))]
    { let _ = (store, memory, start, length); 0 }
}

pub fn link_host<T: crate::embedding::Host>(linker: &mut Linker<T>) -> wasmtime::Result<()> {
    #[cfg(not(offscript_compact))]
    {
        crate::host_fetch::link(linker)?;
        crate::node_compat::link(linker)?;
    }
    linker.func_wrap(
        "offscript:weak", "ref",
        |mut caller: Caller<'_, T>, operation: i32, value: Option<wasmtime::Rooted<wasmtime::AnyRef>>|
            -> wasmtime::Result<Option<wasmtime::Rooted<wasmtime::AnyRef>>> {
            match operation {
                0 | 3 => {
                    caller.data_mut().runtime_charge(0)?;
                    let target = value.ok_or_else(|| wasmtime::format_err!("missing WeakRef target"))?;
                    Ok(Some(wasmtime::offscript::weak_ref_new(&mut caller, target, operation == 3)?))
                }
                1 => {
                    let guard = value.ok_or_else(|| wasmtime::format_err!("missing WeakRef guard"))?;
                    wasmtime::offscript::weak_ref_get(&mut caller, guard)
                }
                2 => {
                    wasmtime::offscript::clear_kept_objects(&mut caller);
                    Ok(None)
                }
                _ => wasmtime::bail!("unknown WeakRef operation"),
            }
        },
    )?;
    linker.func_wrap(
        "offscript:weak",
        "sentinel",
        |mut caller: Caller<'_, T>,
         kind: i32,
         id: f64,
         order: f64|
         -> wasmtime::Result<Option<wasmtime::Rooted<wasmtime::AnyRef>>> {
            caller.data_mut().runtime_charge(0)?;
            let state = caller.data().offscript();
            wasmtime::ensure!(state.weak().reserve(state.weak_limit), "Weak-reference host quota exceeded");
            let sentinel = crate::host::Sentinel {
                kind,
                id: id as u64,
                order: order as u64,
                deaths: caller.data().offscript().weak().clone(),
            };
            let extern_ref = wasmtime::ExternRef::new(&mut caller, sentinel)?;
            Ok(Some(wasmtime::AnyRef::convert_extern(&mut caller, extern_ref)?))
        },
    )?;
    wasmtime::offscript::link_weak_table_publisher(linker, true, |state| state.runtime_charge(0))?;
    linker.func_wrap(
        "offscript:weak",
        "pop_slot",
        |caller: Caller<'_, T>| -> i32 {
            caller.data().offscript().weak().pop_slot().map_or(-1, |slot| slot as i32)
        },
    )?;
    linker.func_wrap(
        "offscript:weak",
        "pop_cell",
        |mut caller: Caller<'_, T>, kind: i32| -> f64 {
            let Some(cell) = caller.data().offscript().weak().pop_cell(kind) else {
                return -1.0;
            };
            // Kind -1 is a dead large ArrayBuffer's run of the runtime's
            // memory (docs/memory.md): return its pages to the system now.
            if kind == -1 && cell & (1u64 << 40) == 0
                && let Some(memory) = caller.get_cached_export(export_key!("memory")).and_then(|export| export.into_memory())
                && discard_linear_run(&mut caller, memory, cell) != 0 {
                return cell as f64 + (1u64 << 40) as f64;
            }
            cell as f64
        },
    )?;
    linker.func_wrap(
        "offscript:weak",
        "collect",
        |mut caller: Caller<'_, T>| -> wasmtime::Result<()> {
            caller.data_mut().runtime_charge(0)?;
            caller.gc(None)
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "random",
        |mut caller: Caller<'_, T>| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(rand::random::<f64>())
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "now",
        |mut caller: Caller<'_, T>| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0., |elapsed| elapsed.as_millis() as f64))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "log",
        |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(crate::musl_math::log(value))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "log2",
        |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(crate::musl_math::log2(value))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "log10",
        |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(libm::log10(value))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "exp",
        |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(crate::musl_math::exp(value))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "cbrt",
        |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(crate::musl_math::cbrt(value))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "atan2",
        |mut caller: Caller<'_, T>, y: f64, x: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(ecmascript_atan2(y, x))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "sin",
        |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(libm::sin(value))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "cos",
        |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(libm::cos(value))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "tan",
        |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(libm::tan(value))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "asin",
        |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(libm::asin(value))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "acos",
        |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(libm::acos(value))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "atan",
        |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(libm::atan(value))
        },
    )?;
    macro_rules! host_unary_math {
        ($name:literal, $method:path) => {
            linker.func_wrap(
                "offscript:js",
                $name,
                |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
                    caller.data_mut().runtime_charge(0)?;
                    Ok($method(value))
                },
            )?;
        };
    }
    host_unary_math!("expm1", libm::expm1);
    host_unary_math!("log1p", libm::log1p);
    host_unary_math!("sinh", crate::musl_math::sinh);
    host_unary_math!("cosh", crate::musl_math::cosh);
    host_unary_math!("tanh", libm::tanh);
    host_unary_math!("asinh", crate::musl_math::asinh);
    host_unary_math!("acosh", crate::musl_math::acosh);
    host_unary_math!("atanh", libm::atanh);
    linker.func_wrap(
        "offscript:js",
        "sqrt",
        |mut caller: Caller<'_, T>, value: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(value.sqrt())
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "hypot",
        |mut caller: Caller<'_, T>, x: f64, y: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(crate::musl_math::hypot(x, y))
        },
    )?;
    linker.func_wrap(
        "offscript:js",
        "pow",
        |mut caller: Caller<'_, T>, base: f64, exponent: f64| -> wasmtime::Result<f64> {
            caller.data_mut().runtime_charge(0)?;
            Ok(ecma_number_exponentiate(base, exponent))
        },
    )?;
    Ok(())
}

pub(crate) fn ecmascript_atan2(y: f64, x: f64) -> f64 {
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
    libm::atan2(y, x)
}

#[cfg(not(offscript_compact))]
fn utf16(value: &str) -> Vec<u8> {
    value.encode_utf16().flat_map(u16::to_le_bytes).collect()
}
