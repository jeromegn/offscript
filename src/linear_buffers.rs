//! Raw memory operations for large ArrayBuffers held in the runtime's linear
//! memory (`LinearBytes`, docs/memory.md): they replace the stubs that
//! `vendor/jawsm/src/wasm.rs` declares, since the `wasm!` language has no
//! 64-bit, bulk or `memory.grow` memory operations. All act on memory 0, the
//! runtime's `memory`.
use anyhow::{Context, Result};
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule};

fn replace(module: &mut WatModule, name: &str, params: &[(&str, T)], result: Option<T>, body: &str) -> Result<()> {
    let mut function = tarnik_ast::WatFunction::new(name);
    for (param, ty) in params {
        function.add_param(*param, ty);
    }
    if let Some(ty) = result {
        function.add_result(ty);
    }
    function.add_instruction(W::Identifier(crate::allocator::flat_body(body)));
    module
        .get_function_mut(name)
        .with_context(|| format!("missing linear buffer stub {name}"))?
        .replace(function);
    Ok(())
}

pub(crate) fn install(module: &mut WatModule) -> Result<()> {
    if module.get_function("fs_linear_load").is_none() {
        return Ok(());
    }
    replace(module, "fs_linear_grow", &[("$pages", T::I32)], Some(T::I32), "local.get $pages memory.grow")?;
    replace(
        module,
        "fs_linear_load",
        &[("$address", T::I32), ("$size", T::I32)],
        Some(T::I64),
        "local.get $size i32.const 8 i32.eq if local.get $address i64.load return end
         local.get $size i32.const 4 i32.eq if local.get $address i64.load32_u return end
         local.get $size i32.const 2 i32.eq if local.get $address i64.load16_u return end
         local.get $address i64.load8_u",
    )?;
    replace(
        module,
        "fs_linear_store",
        &[("$address", T::I32), ("$size", T::I32), ("$bits", T::I64)],
        None,
        "local.get $size i32.const 8 i32.eq if local.get $address local.get $bits i64.store return end
         local.get $size i32.const 4 i32.eq if local.get $address local.get $bits i64.store32 return end
         local.get $size i32.const 2 i32.eq if local.get $address local.get $bits i64.store16 return end
         local.get $address local.get $bits i64.store8",
    )?;
    replace(
        module,
        "fs_linear_copy",
        &[("$destination", T::I32), ("$source", T::I32), ("$length", T::I32)],
        None,
        "local.get $destination local.get $source local.get $length memory.copy",
    )?;
    replace(
        module,
        "fs_linear_fill",
        &[("$address", T::I32), ("$value", T::I32), ("$length", T::I32)],
        None,
        "local.get $address local.get $value local.get $length memory.fill",
    )?;
    for (name, params, result, body) in [
        ("fs_linear_f64", &[("$address", T::I32)][..], Some(T::F64), "local.get $address f64.load"),
        ("fs_linear_set_f64", &[("$address", T::I32), ("$value", T::F64)][..], None, "local.get $address local.get $value f64.store"),
        ("fs_linear_i32", &[("$address", T::I32)][..], Some(T::I32), "local.get $address i32.load"),
        ("fs_linear_set_i32", &[("$address", T::I32), ("$value", T::I32)][..], None, "local.get $address local.get $value i32.store"),
        ("fs_linear_u8", &[("$address", T::I32)][..], Some(T::I32), "local.get $address i32.load8_u"),
        ("fs_linear_set_u8", &[("$address", T::I32), ("$value", T::I32)][..], None, "local.get $address local.get $value i32.store8"),
    ] {
        replace(module, name, params, result, body)?;
    }
    Ok(())
}
