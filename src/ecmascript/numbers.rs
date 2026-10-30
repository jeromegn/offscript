//! Correct decimal conversion fallback until it is available inside the guest.
//! Safe integer conversion stays in Wasm. JSON grammar is checked in guest code.
use super::raw;
use tarnik_ast::{Signature, WasmType as T, WatInstruction as W, WatModule};
use wasmtime::{Caller, Linker, error::Context};

pub(crate) fn install(module: &mut WatModule) {
    // The table of 10^q for Eisel-Lemire decimal conversion in StringToNumber
    // (scripts/generate_pow10_table.py). The DSL reads it through the address
    // returned here, since it cannot load a binary segment by name.
    let (pow10_offset, _) = module.add_data(include_bytes!("pow10_table.bin").to_vec());
    raw(
        module,
        "fs_decimal_pow10_base",
        &[],
        Some(T::I32),
        &[],
        &format!("i32.const {pow10_offset}"),
    );
    for (name, parameters, result) in [
        ("parse_decimal", vec![T::I32, T::I32], T::F64),
        ("format_decimal", vec![T::F64, T::I32], T::I32),
    ] {
        module.add_import(
            "ferroscript:http",
            name,
            T::Func {
                name: Some(format!("$fs_http_host_{name}")),
                signature: Box::new(Signature {
                    params: parameters.into_iter().map(|t| (None, t)).collect(),
                    result: Some(result),
                }),
            },
        );
    }
    raw(
        module,
        "fs_http_parse_decimal",
        &[("$value", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$text", T::r#ref("$String")),
            ("$length", T::I32),
            ("$ptr", T::I32),
            ("$i", T::I32),
            ("$value_out", T::F64),
        ],
        r#"
      local.get $value call $ToString local.tee $text struct.get $String $length local.set $length
      local.get $length i32.const 16384 i32.gt_u if unreachable end
      i32.const 0 i32.const 0 i32.const 1 local.get $length call $cabi_realloc local.set $ptr
      block $done loop $copy
        local.get $i local.get $length i32.ge_u br_if $done
        local.get $ptr local.get $i i32.add
        local.get $text local.get $i call $fs_string_code i32.store8
        local.get $i i32.const 1 i32.add local.set $i br $copy
      end end
      local.get $ptr local.get $length call $fs_http_host_parse_decimal local.set $value_out
      local.get $ptr local.get $length call $canonical_abi_free
      local.get $value_out call $new_number
    "#,
    );
    raw(
        module,
        "fs_http_format_decimal",
        &[("$value", T::F64)],
        Some(T::r#ref("$String")),
        &[
            ("$ptr", T::I32),
            ("$length", T::I32),
            ("$text", T::r#ref("$String")),
        ],
        r#"
      i32.const 0 i32.const 0 i32.const 1 i32.const 32 call $cabi_realloc local.set $ptr
      local.get $value local.get $ptr call $fs_http_host_format_decimal local.set $length
      local.get $ptr local.get $length call $memory_to_string local.set $text
      local.get $ptr i32.const 32 call $canonical_abi_free
      local.get $text
    "#,
    );
    let mut original = module.get_function("NumberToString").unwrap().clone();
    original.name = "fs_http_integer_to_string".into();
    module.add_function(original);
    module.get_function_mut("NumberToString").unwrap().set_body(vec![W::Identifier(crate::allocator::flat_body(r#"
      local.get $radix i32.const 10 i32.eq
      if
        local.get $number struct.get $Number $value f64.abs f64.const 9007199254740991 f64.gt
        local.get $number struct.get $Number $value f64.trunc local.get $number struct.get $Number $value f64.ne i32.or
        if local.get $number struct.get $Number $value call $fs_http_format_decimal return end
      end
      local.get $number local.get $radix call $fs_http_integer_to_string
    "#))]);
}

pub(crate) fn link(linker: &mut Linker<crate::host::Host>) -> wasmtime::Result<()> {
    linker.func_wrap(
        "ferroscript:http",
        "parse_decimal",
        |mut caller: Caller<'_, crate::host::Host>,
         pointer: i32,
         length: i32|
         -> wasmtime::Result<f64> {
            caller.data_mut().import_calls += 1;
            let memory = caller
                .get_export("memory")
                .and_then(|v| v.into_memory())
                .context("numeric memory")?;
            let start = usize::try_from(pointer)?;
            let length = usize::try_from(length)?;
            let end = start.checked_add(length).context("numeric range")?;
            let text = std::str::from_utf8(
                memory
                    .data(&caller)
                    .get(start..end)
                    .context("numeric bounds")?,
            )?;
            text.parse::<f64>().context("validated JSON decimal")
        },
    )?;
    linker.func_wrap(
        "ferroscript:http",
        "format_decimal",
        |mut caller: Caller<'_, crate::host::Host>,
         value: f64,
         pointer: i32|
         -> wasmtime::Result<i32> {
            caller.data_mut().import_calls += 1;
            let text = tsrs_core::jsnum::Number(value).string();
            wasmtime::ensure!(text.len() <= 32, "decimal formatting buffer");
            let memory = caller
                .get_export("memory")
                .and_then(|v| v.into_memory())
                .context("numeric memory")?;
            memory.write(&mut caller, usize::try_from(pointer)?, text.as_bytes())?;
            Ok(text.len() as i32)
        },
    )?;
    Ok(())
}
