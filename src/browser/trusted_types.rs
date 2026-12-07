//! Browser-only Trusted Types primitives. The GC record is never a JS property;
//! prototypes, proxies and JSON cannot manufacture its private per-store brand.
use crate::ecmascript::raw;
use anyhow::{Context, Result, ensure};
use tarnik_ast::{Global, StructField, WasmType as T, WatInstruction as W, WatModule};
const MAX_TEXT: usize = 128 * 1024 * 1024 + 65541;
fn error(m: &mut WatModule, kind: &str, message: &str) -> String {
    let k = super::data(m, kind);
    let s = super::data(m, message);
    format!(
        "i32.const {k} i32.const {s} i32.const {} call $new_static_string call $ToString call $create_error throw $JSException",
        message.encode_utf16().count()
    )
}
fn argument(n: usize) -> String {
    format!("local.get $arguments i32.const {n} call $get_arguments_element")
}
pub(super) fn install(m: &mut WatModule) -> Result<()> {
    let js = [
        ("$scope", T::r#ref("$Scope")),
        ("$this", T::Anyref),
        ("$arguments", T::r#ref("$JSArgs")),
        ("$meta", T::Anyref),
    ];
    let bad = error(m, "TypeError", "Invalid Trusted Types operation");
    let csp = error(
        m,
        "EvalError",
        "Content Security Policy blocked dynamic JavaScript compilation",
    );
    let quota = error(
        m,
        "RangeError",
        "Trusted Types text exceeds the browser quota",
    );
    m.add_type(
        "$bp_TrustedData",
        T::Struct(vec![
            StructField {
                name: Some("$brand".into()),
                ty: T::Anyref,
                mutable: false,
            },
            StructField {
                name: Some("$kind".into()),
                ty: T::I32,
                mutable: false,
            },
            StructField {
                name: Some("$text".into()),
                ty: T::Anyref,
                mutable: false,
            },
        ]),
    );
    for name in [
        "bp_tt_brand",
        "bp_tt_eval",
        "bp_tt_function",
        "bp_tt_dynamic_function",
    ] {
        m.globals.insert(
            format!("${name}"),
            Global {
                name: format!("${name}"),
                ty: T::Anyref,
                mutable: true,
                init: vec![W::ref_null_any()],
            },
        );
    }
    m.globals.insert(
        "$bp_eval_allowed".into(),
        Global {
            name: "$bp_eval_allowed".into(),
            ty: T::I32,
            mutable: true,
            init: vec![W::i32_const(1)],
        },
    );
    for name in ["bp_tt_buffer", "bp_tt_capacity"] {
        m.globals.insert(
            format!("${name}"),
            Global {
                name: format!("${name}"),
                ty: T::I32,
                mutable: true,
                init: vec![W::i32_const(0)],
            },
        );
    }
    m.get_function_mut("bp_install")
        .context("page bootstrap")?
        .add_instructions(vec![
            W::global_get("$bp_tt_brand"),
            W::Identifier("ref.is_null\n".into()),
            W::r#if(vec![W::call("$create_object"), W::global_set("$bp_tt_brand")], None),
        ]);
    raw(m,"bp_tt_kind",&[("$v",T::Anyref)],Some(T::I32),&[("$d",T::Anyref)],
        "local.get $v ref.test (ref $Object) i32.eqz if i32.const 0 return end
         local.get $v ref.cast (ref $Object) struct.get $Object $value local.tee $d ref.test (ref $bp_TrustedData) i32.eqz if i32.const 0 return end
         local.get $d ref.cast (ref $bp_TrustedData) struct.get $bp_TrustedData $brand ref.cast (ref eq)
         global.get $bp_tt_brand ref.cast (ref eq) ref.eq i32.eqz if i32.const 0 return end
         local.get $d ref.cast (ref $bp_TrustedData) struct.get $bp_TrustedData $kind");
    raw(m,"bp_tt_length_js",&js,Some(T::Anyref),&[("$text",T::r#ref("$String")),("$i",T::I32),("$n",T::I32),("$len",T::I32),("$cp",T::I32),("$low",T::I32)],&format!(
        "{} call $ToString local.tee $text struct.get $String $length local.set $len
         block $done loop $chars local.get $i local.get $len i32.ge_u br_if $done
          local.get $text local.get $i call $fs_string_code local.set $cp local.get $i i32.const 1 i32.add local.set $i
          local.get $n
          local.get $cp i32.const 128 i32.lt_u if (result i32) i32.const 1 else
           local.get $cp i32.const 2048 i32.lt_u if (result i32) i32.const 2 else
            local.get $cp i32.const 55296 i32.ge_u local.get $cp i32.const 56319 i32.le_u i32.and local.get $i local.get $len i32.lt_u i32.and
            if (result i32)
             local.get $text local.get $i call $fs_string_code local.tee $low i32.const 56320 i32.ge_u local.get $low i32.const 57343 i32.le_u i32.and
             if (result i32) local.get $i i32.const 1 i32.add local.set $i i32.const 4 else i32.const 3 end
            else i32.const 3 end
           end
          end i32.add local.set $n br $chars end end
         local.get $n f64.convert_i32_u call $new_number",argument(0)));
    raw(
        m,
        "bp_tt_kind_js",
        &js,
        Some(T::Anyref),
        &[],
        &format!(
            "{} call $bp_tt_kind f64.convert_i32_s call $new_number",
            argument(0)
        ),
    );
    raw(m,"bp_tt_data_js",&js,Some(T::Anyref),&[("$v",T::Anyref),("$k",T::I32)],&format!(
        "{} local.set $v {} call $ToInt32 local.set $k local.get $k i32.const 1 i32.lt_s local.get $k i32.const 3 i32.gt_s i32.or if {bad} end
         local.get $v call $bp_tt_kind local.get $k i32.ne if {bad} end
         local.get $v ref.cast (ref $Object) struct.get $Object $value ref.cast (ref $bp_TrustedData) struct.get $bp_TrustedData $text",argument(0),argument(1)));
    raw(m,"bp_tt_mint_js",&js,Some(T::Anyref),&[("$text",T::Anyref),("$k",T::I32),("$p",T::Anyref),("$o",T::r#ref("$Object"))],&format!(
        "{} local.tee $text ref.test (ref $String) local.get $text ref.test (ref $StaticString) i32.or i32.eqz if {bad} end
         {} call $ToInt32 local.tee $k i32.const 1 i32.lt_s local.get $k i32.const 3 i32.gt_s i32.or if {bad} end
         {} local.set $p call $create_object local.set $o
         local.get $o local.get $p struct.set $Object $own_prototype
         local.get $o global.get $bp_tt_brand local.get $k local.get $text struct.new $bp_TrustedData struct.set $Object $value local.get $o",argument(0),argument(1),argument(2)));
    // The internal __es binding is not a global-object property, but script
    // identifier lookup can reach it. Retain the trusted constructor adapter
    // natively and remove its raw compiler capabilities before author code.
    // The module entries compile caller-supplied source (`module_link_entry`
    // with a source text) and run it; only the CLI and Test262 use them.
    // Loader-resolved entries (module_import, module_host for
    // embedding::import_module) and the natives that compiled module units
    // call (module_register, module_native, module_parse) stay.
    let es = super::data(m, "__es");
    let dynamic_function = super::data(m, "dynamic_function");
    let mut hide_compilers = String::new();
    for name in [
        "dynamic_compile",
        "dynamic_function",
        "scoped_function",
        "module_compile",
        "module_set_compile",
        "module_link_entry",
        "module_evaluate_entry",
        "module_check",
    ] {
        let key = super::data(m, name);
        hide_compilers.push_str(&format!(
            " local.get $es i32.const {key} call $delete_property "
        ));
    }
    // Validate every input before the first write: a rejected call leaves the
    // realm uninstalled, and a later valid call still succeeds.
    raw(m,"bp_tt_install_js",&js,Some(T::Anyref),&[("$es",T::Anyref),("$eval",T::Anyref),("$function",T::Anyref),("$dynamic",T::Anyref)],&format!(
        "global.get $bp_tt_eval ref.is_null i32.eqz if {bad} end
         {} local.tee $eval ref.test (ref $Function) i32.eqz if {bad} end
         {} local.tee $function ref.test (ref $Function) i32.eqz if {bad} end
         global.get $global_scope ref.cast (ref $Scope) i32.const {es} call $get_variable local.tee $es
         i32.const {dynamic_function} call $get_property_value local.tee $dynamic ref.test (ref $Function) i32.eqz if {bad} end
         local.get $dynamic global.set $bp_tt_dynamic_function
         {hide_compilers}
         local.get $eval global.set $bp_tt_eval local.get $function global.set $bp_tt_function ref.null any",argument(0),argument(1)));
    raw(m,"bp_eval_value",&[("$v",T::Anyref)],Some(T::Anyref),&[("$result",T::Anyref)],&format!(
        "global.get $bp_tt_eval ref.is_null if {bad} end
         global.get $bp_tt_eval ref.cast (ref $Function) ref.null any local.get $v call $create_arguments_1 ref.null any call $call_function local.tee $result
         ref.test (ref $String) local.get $result ref.test (ref $StaticString) i32.or global.get $bp_eval_allowed i32.eqz i32.and if {csp} end local.get $result"));
    raw(m,"bp_function_arguments",&[("$v",T::Anyref),("$kind",T::I32)],Some(T::Anyref),&[],&format!(
        "global.get $bp_tt_function ref.is_null if {bad} end
         global.get $bp_tt_function ref.cast (ref $Function) ref.null any local.get $v local.get $kind f64.convert_i32_s call $new_number call $create_arguments_2 ref.null any call $call_function
         global.get $bp_eval_allowed i32.eqz if {csp} end"));
    // Only the browser runtime has these hooks. CLI/app code remains unchanged.
    for name in ["fs_eval_builtin", "fs_direct_eval"] {
        let f = m.get_function_mut(name).context("native eval")?;
        let mut found = false;
        for w in f.body.borrow_mut().iter_mut() {
            if let W::Identifier(text) = w {
                let from = "call $get_arguments_element local.tee $x";
                if text.contains(from) {
                    *text = text.replace(
                        from,
                        "call $get_arguments_element call $bp_eval_value local.tee $x",
                    );
                    found = true;
                }
            }
        }
        ensure!(found, "eval hook placement changed: {name}");
    }
    for name in ["Function_constructor", "Generator_constructor"] {
        let f = m
            .get_function_mut(name)
            .context("native function constructor")?;
        let lookup = format!(
            "global.get $global_scope ref.cast (ref $Scope) i32.const {es} call $get_variable i32.const {dynamic_function} call $get_property_value"
        );
        let mut found = false;
        let mut private = false;
        for w in f.body.borrow_mut().iter_mut() {
            if let W::Identifier(text) = w {
                if text.contains(&lookup) {
                    // Before __offscriptTTInstall the adapter is null: throw
                    // the same TypeError as eval instead of failing the cast.
                    *text = text.replace(&lookup, &format!(
                        "global.get $bp_tt_dynamic_function ref.is_null if {bad} end global.get $bp_tt_dynamic_function"));
                    private = true;
                }
                let from = "local.get $arguments call $fs_proxy_argument_array";
                if text.contains(from) {
                    *text=text.replace(from,"local.get $arguments call $fs_proxy_argument_array local.get $kind call $bp_function_arguments");
                    found = true;
                }
            }
        }
        ensure!(found && private, "function hook placement changed: {name}");
    }
    // A grow-on-demand, per-store scratch slot. No source is retained in a host
    // cache. Its maximum is covered by the embedding host's linear-memory cap.
    raw(m,"bp_tt_reserve",&[("$n",T::I32)],Some(T::I32),&[],&format!(
        "local.get $n i32.const {MAX_TEXT} i32.gt_u if {quota} end
         local.get $n global.get $bp_tt_capacity i32.gt_u if
           global.get $bp_tt_buffer global.get $bp_tt_capacity i32.const 4 local.get $n call $cabi_realloc global.set $bp_tt_buffer
           local.get $n global.set $bp_tt_capacity end global.get $bp_tt_buffer"));
    // The regular bridge has a 64 KiB slot. Trusted staged HTML / prepared
    // script text needs a separately bounded encoder, never that shared slot.
    super::encoder(m, "bp_tt_encode", MAX_TEXT as u32);
    raw(m,"bp_tt_text",&[("$text",T::Anyref)],Some(T::I32),&[("$n",T::I32)],&format!(
        "local.get $text call $ToString struct.get $String $length local.tee $n i32.const {MAX_TEXT} i32.gt_u if {quota} end
         local.get $n i64.extend_i32_u i64.const 3 i64.mul i64.const {MAX_TEXT} i64.gt_u
         if (result i32) i32.const {MAX_TEXT} else local.get $n i32.const 3 i32.mul end
         call $bp_tt_reserve drop local.get $text global.get $bp_tt_buffer call $bp_tt_encode"));
    for (name, params, result) in [
        ("authorize_trusted_sink", vec![T::I32; 2], T::I32),
        ("authorize_trusted_staged", vec![T::I32; 4], T::I32),
        ("trusted_script_next", vec![T::I64, T::I32, T::I32], T::I32),
        (
            "trusted_script_finish",
            vec![T::I64, T::I32, T::I32, T::I32],
            T::I32,
        ),
    ] {
        m.add_import(
            "bowser_document_v1",
            name,
            T::Func {
                name: Some(format!("$bp_tt_host_{name}").into()),
                signature: Box::new(tarnik_ast::Signature {
                    params: params.into_iter().map(|t| (None, t)).collect(),
                    result: Some(result),
                }),
            },
        );
    }
    raw(m,"bp_tt_call_js",&js,Some(T::Anyref),&[("$n",T::I32),("$s",T::Anyref),("$sn",T::I32)],&format!(
        "{} global.get $br_memory call $br_encode local.set $n
         {} local.tee $s ref.test (ref $String) local.get $s ref.test (ref $StaticString) i32.or
         if (result i32)
           local.get $s call $bp_tt_text local.set $sn
           global.get $br_memory local.get $n global.get $bp_tt_buffer local.get $sn call $bp_tt_host_authorize_trusted_staged
         else global.get $br_memory local.get $n call $bp_tt_host_authorize_trusted_sink end
         if {bad} end
         global.get $br_memory local.get $n global.get $br_memory i32.const 65536 i32.add i32.const 65536 call $bp_host___offscriptDocument local.set $n
         local.get $n i32.const 65536 i32.gt_u if {bad} end
         global.get $br_memory i32.const 65536 i32.add local.get $n call $br_decode",argument(0),argument(1)));
    let meta = super::data(m, "meta");
    let text = super::data(m, "text");
    raw(m,"bp_tt_next_js",&js,Some(T::Anyref),&[("$n",T::I32),("$p",T::I32),("$h",T::I32),("$o",T::r#ref("$Object"))],&format!(
        "i64.const 0 i32.const 0 i32.const 0 call $bp_tt_host_trusted_script_next local.tee $n i32.const 0 i32.lt_s if ref.null any return end
         local.get $n i32.const 5 i32.lt_u if {bad} end
         local.get $n call $bp_tt_reserve local.set $p
         i64.const 0 local.get $p local.get $n call $bp_tt_host_trusted_script_next local.get $n i32.ne if {bad} end
         local.get $p i32.load local.tee $h local.get $n i32.const 5 i32.sub i32.gt_u if {bad} end
         call $create_object local.set $o
         local.get $o i32.const {meta} local.get $p i32.const 4 i32.add local.get $h call $br_decode i32.const 7 i32.const 0 struct.new $Property call $set_property
         local.get $o i32.const {text} local.get $p local.get $h i32.add i32.const 5 i32.add local.get $n local.get $h i32.sub i32.const 5 i32.sub call $br_decode i32.const 7 i32.const 0 struct.new $Property call $set_property
         local.get $o"));
    raw(m,"bp_tt_finish_js",&js,Some(T::Anyref),&[("$n",T::I32),("$accept",T::I32)],&format!(
        "{} call $ToBoolean i31.get_s local.set $accept local.get $accept
         if {} call $bp_tt_text local.set $n end
         i64.const 0 global.get $bp_tt_buffer local.get $n local.get $accept call $bp_tt_host_trusted_script_finish i32.eqz call $new_boolean",argument(1),argument(0)));
    for (name, target) in [
        ("__offscriptTTLength", "bp_tt_length_js"),
        ("__offscriptTTMint", "bp_tt_mint_js"),
        ("__offscriptTTKind", "bp_tt_kind_js"),
        ("__offscriptTTData", "bp_tt_data_js"),
        ("__offscriptTTInstall", "bp_tt_install_js"),
        ("__offscriptTTCall", "bp_tt_call_js"),
        ("__offscriptTTNext", "bp_tt_next_js"),
        ("__offscriptTTFinish", "bp_tt_finish_js"),
    ] {
        let key = super::data(m, name);
        m.get_function_mut("bp_install")
            .unwrap()
            .add_instructions(vec![
                W::global_get("$global_this"),
                W::i32_const(key as i32),
                W::global_get("$global_scope"),
                W::ref_cast(T::r#ref("$Scope")),
                W::ref_func(format!("${target}")),
                W::ref_null_any(),
                W::call("$new_function"),
                W::i32_const(7),
                W::i32_const(0),
                W::struct_new("$Property"),
                W::call("$set_property"),
            ]);
    }
    Ok(())
}
