//! Project-only host services. The result record and SQLite use a string
//! exchange. Web Crypto uses the runtime's existing binary callback.
use super::*;

pub(super) fn install(translator: &mut WasmTranslator) -> Result<()> {
    let (key, _) = translator.insert_data_string("__offscriptInput");
    let (host, _) = translator.insert_data_string("__offscriptHost");
    let module = &mut translator.module;
    // GC byte arrays are opaque to a browser host. The worker allocates an
    // exact-size result and uses the runtime's bulk copy routines below.
    if module
        .imports
        .iter()
        .any(|(ns, _, _)| ns == "offscript:compression")
    {
        crate::ecmascript::raw(
            module,
            "fs_project_bytes",
            &[("$length", T::I32)],
            Some(T::r#ref("$ArrayBufferBytes")),
            &[],
            "i32.const 0 local.get $length array.new $ArrayBufferBytes",
        );
    }
    // Bind the same callback the native host sets before runtime startup.
    // This leaves BufferSource handling, promises and errors in Offscript.
    if let Some(callback) = module.globals.get_mut("$fs_web_crypto_host_callback") {
        callback.init = vec![W::ref_func("$fs_project_crypto")];
        let Some(T::Func { signature, .. }) = module.get_type_by_name("$fs_web_crypto_host_type")
        else {
            anyhow::bail!("missing Web Crypto callback signature");
        };
        module.add_import(
            "offscript:project",
            "crypto",
            T::Func {
                name: Some("$fs_project_crypto".into()),
                signature,
            },
        );
    }
    module.add_import(
        "offscript:project",
        "exchange",
        T::Func {
            name: Some("$fs_project_exchange".into()),
            signature: Box::new(tarnik_ast::Signature {
                params: vec![(None, T::I32); 3],
                result: Some(T::I32),
            }),
        },
    );
    // Scratch is borrowed for exactly one call. The host may grow memory
    // to return a longer string. Copy the reply into GC memory immediately.
    crate::ecmascript::raw(
        module,
        "fs_project_call",
        &[
            ("$scope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ],
        Some(T::Anyref),
        &[
            ("$op", T::I32),
            ("$value", T::Anyref),
            ("$length", T::I32),
            ("$at", T::I32),
            ("$pages", T::I32),
        ],
        "local.get $arguments i32.const 0 call $get_arguments_element call $ToNumber
         struct.get $Number $value i32.trunc_sat_f64_s local.set $op
         local.get $arguments i32.const 1 call $get_arguments_element call $ToString local.set $value
         local.get $value ref.test (ref $StaticString)
         if (result i32) local.get $value ref.cast (ref $StaticString) struct.get $StaticString $length
         else local.get $value ref.cast (ref $String) struct.get $String $length end
         local.tee $length i32.const 524288 i32.gt_u if ref.null any return end
         global.get $free_memory_offset local.set $at
         local.get $at local.get $length i32.const 1 i32.shl i32.add
         i32.const 65535 i32.add i32.const 16 i32.shr_u
         memory.size i32.sub local.tee $pages i32.const 0 i32.gt_s
         if local.get $pages memory.grow i32.const -1 i32.eq if unreachable end end
         local.get $value ref.test (ref $StaticString)
         if
           local.get $at local.get $value ref.cast (ref $StaticString) struct.get $StaticString $offset
           local.get $length i32.const 1 i32.shl memory.copy
         else
           local.get $value ref.cast (ref $String) local.get $at call $fs_string_store_utf16
         end
         local.get $op local.get $at local.get $length call $fs_project_exchange
         local.tee $length i32.eqz if ref.null any return end
         local.get $at local.get $length call $fs_memory_utf16_string",
    );

    // The worker places input as immutable UTF-16 between bytecode and
    // scratch. Bootstrap consumes both globals before project code runs.
    crate::ecmascript::raw(
        module,
        "fs_project_input",
        &[("$offset", T::I32), ("$length", T::I32)],
        None,
        &[],
        &format!(
            "global.get $global_this i32.const {key}
            local.get $offset local.get $length call $new_static_string
            i32.const 5 i32.const 0 struct.new $Property call $set_property"
        ),
    );
    module
        .get_function_mut("fs_project_input")
        .context("project initializer")?
        .add_instructions(vec![
            W::global_get("$global_this"),
            W::i32_const(host),
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func("$fs_project_call"),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    Ok(())
}
