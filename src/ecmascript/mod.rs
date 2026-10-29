//! Guest-owned ES builtins shared by scripts, the REPL and HTTP applications.
pub(crate) mod async_lower;
mod json_strings;
pub(crate) mod numbers;
mod raw;
mod strings;
pub(crate) use raw::raw;

use anyhow::{Context, Result};
use jawsm::WasmTranslator;
use tarnik_ast::{StructField, WasmType as T, WatFunction, WatInstruction as W};

pub(crate) const SOURCE: &str = concat!(
    include_str!("strings.js"),
    "\n",
    include_str!("case_mapping.js"),
    "\n",
    include_str!("locale_compare.js"),
    "\n",
    include_str!("string_match_all.js"),
    "\n",
    include_str!("string_normalize.js"),
    "\n",
    include_str!("promises.js"),
    "\n",
    include_str!("async_disposable_stack.js"),
    "\n",
    include_str!("array_from_async.js"),
    include_str!("array_copying.js"),
    include_str!("uri.js"),
    "\n",
    include_str!("json.js"),
    "\n",
    include_str!("regexp.js"),
    "\n",
);

pub(crate) fn install(translator: &mut WasmTranslator, http: bool) -> Result<()> {
    anyhow::ensure!(
        translator.async_generator_functions.is_empty(),
        "async generators are not supported by the shared promise runtime"
    );
    anyhow::ensure!(
        !translator.has_async_iteration,
        "for-await-of is not supported by the shared promise runtime"
    );
    let m = &mut translator.module;
    // Keep this shape distinct from Number and source-lowerable records. The
    // nullable Function reference is a GC type no guest closed record can name.
    m.add_type(
        "$DateRecord",
        T::Struct(vec![
            StructField {
                name: Some("$time_value".into()),
                ty: T::r#ref("$Number"),
                mutable: true,
            },
            StructField {
                name: Some("$brand_tag".into()),
                ty: T::I32,
                mutable: false,
            },
            StructField {
                name: Some("$brand_guard".into()),
                ty: T::ref_null("$Function"),
                mutable: false,
            },
        ]),
    );
    // Brand for JSON.rawJSON objects, stored in the object's value slot.
    m.add_type(
        "$RawJSONRecord",
        T::Struct(vec![StructField {
            name: Some("$brand_tag".into()),
            ty: T::I32,
            mutable: false,
        }]),
    );
    numbers::install(m);
    strings::install(m);
    json_strings::install(m);
    async_lower::install(m, http);
    let mut setup = WatFunction::new("fs_es_install");
    setup.add_local_exact("$object", T::Anyref);
    setup.add_instructions(vec![W::call("$create_object"), W::local_set("$object")]);
    let scope = T::r#ref("$Scope");
    for (name, parameters, body) in [
        (
            "builtin",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Function) i32.const 11 struct.set $Function $builtin ref.null any",
        ),
        (
            "uppercase_scalar",
            vec![T::Anyref],
            "local.get $a0 call $ToNumber struct.get $Number $value i32.trunc_sat_f64_u call $fs_unicode_uppercase_scalar f64.convert_i32_s call $new_number",
        ),
        (
            "uppercase_expansion_length",
            vec![T::Anyref],
            "local.get $a0 call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s call $fs_unicode_uppercase_expansion_length f64.convert_i32_s call $new_number",
        ),
        (
            "uppercase_expansion_value",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s local.get $a1 call $ToNumber struct.get $Number $value i32.trunc_sat_f64_u call $fs_unicode_uppercase_expansion_value f64.convert_i32_s call $new_number",
        ),
        (
            "lowercase_scalar",
            vec![T::Anyref],
            "local.get $a0 call $ToNumber struct.get $Number $value i32.trunc_sat_f64_u call $fs_unicode_lowercase_scalar f64.convert_i32_s call $new_number",
        ),
        (
            "lowercase_expansion_length",
            vec![T::Anyref],
            "local.get $a0 call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s call $fs_unicode_lowercase_expansion_length f64.convert_i32_s call $new_number",
        ),
        (
            "lowercase_expansion_value",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s local.get $a1 call $ToNumber struct.get $Number $value i32.trunc_sat_f64_u call $fs_unicode_lowercase_expansion_value f64.convert_i32_s call $new_number",
        ),
        (
            "unicode_is_cased",
            vec![T::Anyref],
            "local.get $a0 call $ToNumber struct.get $Number $value i32.trunc_sat_f64_u call $fs_unicode_is_cased call $new_boolean",
        ),
        (
            "unicode_is_case_ignorable",
            vec![T::Anyref],
            "local.get $a0 call $ToNumber struct.get $Number $value i32.trunc_sat_f64_u call $fs_unicode_is_case_ignorable call $new_boolean",
        ),
        (
            "date_record_set",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 ref.cast (ref $Object) local.get $a1 ref.cast (ref $Number) i32.const 1146243405 ref.null $Function struct.new $DateRecord struct.set $Object $value ref.null any",
        ),
        (
            "date_record_get",
            vec![T::Anyref],
            "local.get $a0 ref.test (ref $Object) if local.get $a0 ref.cast (ref $Object) struct.get $Object $value ref.test (ref $DateRecord) if local.get $a0 ref.cast (ref $Object) struct.get $Object $value ref.cast (ref $DateRecord) struct.get $DateRecord $time_value return end end ref.null any",
        ),
        (
            "date_record_update",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 ref.cast (ref $Object) struct.get $Object $value ref.cast (ref $DateRecord) local.get $a1 ref.cast (ref $Number) struct.set $DateRecord $time_value ref.null any",
        ),
        // The helper clears inferred names, denies construction, and records
        // lazy resolving-function metadata without a prototype property.
        (
            "promise_resolver",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Function) call $fs_promise_resolver ref.null any",
        ),
        // The GetCapabilitiesExecutor: length 2, empty name, no [[Construct]].
        (
            "promise_capability_executor",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Function) call $fs_promise_capability_executor ref.null any",
        ),
        (
            "promise_finally_zero_callback",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Function) call $fs_promise_finally_zero_callback ref.null any",
        ),
        // CreateDataProperty for the fresh Promise.allSettled result array.
        // It must bypass inherited indexed setters and update Array length.
        (
            "define_array_data_property",
            vec![T::Anyref, T::I32, T::Anyref],
            "local.get $a0 ref.cast (ref $Array) local.get $a1 local.get $a2 call $fs_create_array_data_property ref.null any",
        ),
        (
            "json_define_data_property",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 ref.cast (ref $Object) local.get $a1 local.get $a2 call $fs_define_literal_property ref.null any",
        ),
        (
            "array_push3_data",
            vec![T::Anyref, T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 ref.cast (ref $Array) local.get $a1 local.get $a2 local.get $a3 call $fs_array_push3_data ref.null any",
        ),
        // Promise static methods have metadata but no own prototype.
        (
            "promise_static_builtin",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Function) local.get $a0 ref.cast (ref $Function) struct.get $Function $builtin i32.const 11 i32.or struct.set $Function $builtin ref.null any",
        ),
        (
            "promise_constructor",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Function) call $fs_register_promise_shim_constructor ref.null any",
        ),
        (
            "is_constructor",
            vec![T::Anyref],
            "local.get $a0 call $fs_is_constructor call $new_boolean",
        ),
        (
            "is_promise_object",
            vec![T::Anyref],
            "local.get $a0 call $fs_is_promise_object call $new_boolean",
        ),
        (
            "mark_promise_object",
            vec![T::Anyref],
            "local.get $a0 call $fs_mark_promise_object ref.null any",
        ),
        (
            "string_slice_builtin",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_http_string_slice_builtin",
        ),
        (
            "string_index_of",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_http_string_index_of",
        ),
        (
            "json_quote",
            vec![T::Anyref],
            "local.get $a0 call $fs_http_json_quote",
        ),
        (
            "json_string",
            vec![T::Anyref, T::I32],
            "local.get $a0 local.get $a1 call $fs_http_json_string",
        ),
        (
            "parse_decimal",
            vec![T::Anyref],
            "local.get $a0 call $fs_http_parse_decimal",
        ),
        (
            "json_is_boxed_string",
            vec![T::Anyref],
            "local.get $a0 ref.test (ref $Object) if (result i32) local.get $a0 ref.cast (ref $Object) struct.get $Object $value ref.test (ref $String) local.get $a0 ref.cast (ref $Object) struct.get $Object $value ref.test (ref $StaticString) i32.or else i32.const 0 end call $new_boolean",
        ),
        (
            "json_is_boxed_number",
            vec![T::Anyref],
            "local.get $a0 ref.test (ref $Object) if (result i32) local.get $a0 ref.cast (ref $Object) struct.get $Object $value ref.test (ref $Number) else i32.const 0 end call $new_boolean",
        ),
        (
            "json_is_boxed_boolean",
            vec![T::Anyref],
            "local.get $a0 ref.test (ref $Object) if (result i32) local.get $a0 ref.cast (ref $Object) struct.get $Object $value call $is_boolean else i32.const 0 end call $new_boolean",
        ),
        (
            "json_is_boxed_bigint",
            vec![T::Anyref],
            "local.get $a0 ref.test (ref $Object) if (result i32) local.get $a0 ref.cast (ref $Object) struct.get $Object $value ref.test (ref $BigInt) else i32.const 0 end call $new_boolean",
        ),
        (
            "json_raw_json_mark",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Object) i32.const 0 struct.new $RawJSONRecord struct.set $Object $value ref.null any",
        ),
        (
            "json_is_raw_json",
            vec![T::Anyref],
            "local.get $a0 ref.test (ref $Object) if (result i32) local.get $a0 ref.cast (ref $Object) struct.get $Object $value ref.test (ref $RawJSONRecord) else i32.const 0 end call $new_boolean",
        ),
        (
            "json_unbox_boolean",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Object) struct.get $Object $value",
        ),
        (
            "json_unbox_bigint",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Object) struct.get $Object $value",
        ),
        ("to_string", vec![T::Anyref], "local.get $a0 call $ToString"),
        ("to_number", vec![T::Anyref], "local.get $a0 call $ToNumber"),
        ("await_jobs", vec![], "call $process_thenables ref.null any"),
        (
            "call0",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 call $create_arguments_0 ref.null any call $call_function",
        ),
        (
            "call1",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $create_arguments_1 ref.null any call $call_function",
        ),
        (
            "call2",
            vec![T::Anyref, T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $create_arguments_2 ref.null any call $call_function",
        ),
        (
            "call3",
            vec![T::Anyref, T::Anyref, T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 local.get $a4 call $create_arguments_3 ref.null any call $call_function",
        ),
        (
            "iterator_helper",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 call $fs_iterator_js_helper_create",
        ),
        (
            "promise_try_call",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_promise_try_call",
        ),
        (
            "promise_prototype",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Object) global.set $promise_prototype ref.null any",
        ),
        (
            "async_stack_init",
            vec![T::Anyref],
            "local.get $a0 call $fs_async_stack_init ref.null any",
        ),
        (
            "async_stack_setup",
            vec![T::Anyref],
            "local.get $a0 call $fs_async_stack_setup ref.null any",
        ),
        (
            "async_stack_validate_active",
            vec![T::Anyref],
            "local.get $a0 call $fs_async_stack_validate_active ref.null any",
        ),
        (
            "async_stack_mark_needs_await",
            vec![T::Anyref],
            "local.get $a0 call $fs_async_stack_mark_needs_await ref.null any",
        ),
        (
            "async_stack_take_needs_await",
            vec![T::Anyref],
            "local.get $a0 call $fs_async_stack_take_needs_await call $new_boolean",
        ),
        (
            "async_stack_disposed",
            vec![T::Anyref],
            "local.get $a0 call $fs_async_stack_disposed",
        ),
        (
            "async_stack_push",
            vec![T::Anyref, T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_async_stack_push ref.null any",
        ),
        (
            "async_stack_begin",
            vec![T::Anyref],
            "local.get $a0 call $fs_async_stack_begin",
        ),
        (
            "async_resource_next",
            vec![T::Anyref],
            "local.get $a0 call $fs_async_resource_next",
        ),
        (
            "async_resource_is_sync",
            vec![T::Anyref],
            "local.get $a0 call $fs_async_resource_is_sync call $new_boolean",
        ),
        (
            "async_resource_is_plain_sync",
            vec![T::Anyref],
            "local.get $a0 call $fs_async_resource_is_plain_sync call $new_boolean",
        ),
        (
            "async_resource_is_nullish",
            vec![T::Anyref],
            "local.get $a0 call $fs_async_resource_is_nullish call $new_boolean",
        ),
        (
            "async_resource_call",
            vec![T::Anyref],
            "local.get $a0 call $fs_async_resource_call",
        ),
        // RegExp internal slots and the embedded matcher (regexp.js).
        (
            "regexp_register",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_regexp_register ref.null any",
        ),
        (
            "regexp_exec_is_builtin",
            vec![T::Anyref],
            "local.get $a0 call $fs_regexp_exec_is_builtin call $new_boolean",
        ),
        (
            "regexp_replace_global",
            vec![T::Anyref, T::Anyref, T::Anyref, T::I32],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_regexp_replace_global",
        ),
        (
            "regexp_match_global",
            vec![T::Anyref, T::Anyref, T::I32],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_regexp_match_global",
        ),
        (
            "regexp_test_at",
            vec![T::Anyref, T::Anyref, T::I32, T::I32],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_regexp_test_at call $new_boolean",
        ),
        (
            "regexp_split",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_regexp_split",
        ),
        (
            "regexp_alloc",
            vec![T::Anyref],
            "local.get $a0 call $fs_regexp_alloc ref.null any",
        ),
        (
            "regexp_initialize",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_regexp_initialize ref.null any",
        ),
        (
            "regexp_create",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 call $fs_regexp_create",
        ),
        (
            "regexp_has_slot",
            vec![T::Anyref],
            "local.get $a0 call $fs_regexp_record_of ref.is_null i32.eqz call $new_boolean",
        ),
        (
            "regexp_source",
            vec![T::Anyref],
            "local.get $a0 call $fs_regexp_record_of ref.cast (ref $RegExpRecord) struct.get $RegExpRecord $source",
        ),
        (
            "regexp_flags",
            vec![T::Anyref],
            "local.get $a0 call $fs_regexp_record_of ref.cast (ref $RegExpRecord) struct.get $RegExpRecord $flags",
        ),
        (
            "regexp_flag_bits",
            vec![T::Anyref],
            "local.get $a0 call $fs_regexp_record_of ref.cast (ref $RegExpRecord) struct.get $RegExpRecord $bits f64.convert_i32_s call $new_number",
        ),
        (
            "regexp_match_at",
            vec![T::Anyref, T::Anyref, T::I32, T::I32],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_regexp_match_at",
        ),
        (
            "regexp_last_end",
            vec![],
            "call $fs_regexp_last_end f64.convert_i32_s call $new_number",
        ),
        (
            "async_stack_move",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 call $fs_async_stack_move ref.null any",
        ),
    ] {
        let mut function = WatFunction::new(format!("fs_es_{name}"));
        for (name, ty) in [
            ("$scope", scope.clone()),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            function.add_param(name, &ty);
        }
        function.add_result(T::Anyref);
        for (index, ty) in parameters.iter().enumerate() {
            let local = format!("$a{index}");
            function.add_local_exact(&local, ty.clone());
            function.add_instructions(vec![
                W::local_get("$arguments"),
                W::i32_const(index as i32),
                W::call("$get_arguments_element"),
            ]);
            if *ty == T::I32 {
                function.add_instruction(W::call("$ToInt32"));
            }
            function.add_instruction(W::local_set(local));
        }
        function.add_instruction(W::Identifier(body.into()));
        m.add_function(function);
        let (key, _) = m.add_data(name.encode_utf16().flat_map(u16::to_le_bytes).collect());
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(scope.clone()),
            W::ref_func(format!("$fs_es_{name}")),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    // Compiler-only Wasm helpers call operations captured by the private __es
    // runtime object. They are not guest-visible properties and have direct
    // signatures for lowering.
    for (name, helper, parameters) in [
        (
            "fs_async_resource_scope_create",
            "async_resource_scope_create",
            vec![],
        ),
        (
            "fs_async_resource_scope_add_await",
            "async_resource_scope_add_await",
            vec![T::Anyref, T::Anyref],
        ),
        (
            "fs_async_resource_scope_add_sync",
            "async_resource_scope_add_sync",
            vec![T::Anyref, T::Anyref],
        ),
        (
            "fs_async_resource_scope_dispose",
            "async_resource_scope_dispose",
            vec![T::Anyref, T::I32, T::Anyref],
        ),
        (
            "fs_async_resource_scope_dispose_sync",
            "async_resource_scope_dispose_sync",
            vec![T::Anyref, T::I32, T::Anyref],
        ),
        (
            "fs_async_resource_scope_suppressed_error",
            "async_resource_scope_suppressed_error",
            vec![T::Anyref, T::Anyref],
        ),
        (
            "fs_async_resource_scope_rejected",
            "async_resource_scope_rejected",
            vec![T::Anyref],
        ),
    ] {
        let es_key = m
            .add_data("__es".encode_utf16().flat_map(u16::to_le_bytes).collect())
            .0;
        let helper_key = m
            .add_data(helper.encode_utf16().flat_map(u16::to_le_bytes).collect())
            .0;
        let mut function = WatFunction::new(name);
        function.add_result(T::Anyref);
        for (index, ty) in parameters.iter().enumerate() {
            function.add_param(format!("$a{index}"), ty);
        }
        let mut body = format!(
            "global.get $global_scope ref.cast (ref $Scope) i32.const {es_key} call $get_variable i32.const {helper_key} call $get_property_value ref.cast (ref $Function) ref.null any"
        );
        for (index, _) in parameters.iter().enumerate() {
            if matches!(
                helper,
                "async_resource_scope_dispose" | "async_resource_scope_dispose_sync"
            ) && index == 1
            {
                body.push_str(" local.get $a1 f64.convert_i32_s call $new_number");
            } else {
                body.push_str(&format!(" local.get $a{index}"));
            }
        }
        let arity = parameters.len();
        body.push_str(&format!(
            " call $create_arguments_{arity} ref.null any call $call_function"
        ));
        function.add_instruction(W::Identifier(body));
        m.add_function(function);
    }
    let (promise, _) = m.add_data(
        "Promise"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
    );
    setup.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(scope.clone()),
        W::i32_const(promise as i32),
        W::call("$delete_variable"),
    ]);
    let (key, _) = m.add_data("__es".encode_utf16().flat_map(u16::to_le_bytes).collect());
    setup.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(scope),
        W::i32_const(key as i32),
        W::local_get("$object"),
        W::i32_const(1),
        W::call("$declare_variable"),
    ]);
    m.add_function(setup);
    // Runs once per realm, before hoisted declarations replace the legacy Promise.
    m.get_function_mut("install_globals")
        .context("shared builtin initialization")?
        .add_instruction(W::call("$fs_es_install"));
    Ok(())
}

#[cfg(test)]
mod array_from_async_tests {
    #[test]
    fn from_async_is_a_nonconstructible_builtin_without_a_prototype_property() {
        let source = r#"
            var method = Array.fromAsync;
            var name = Object.getOwnPropertyDescriptor(method, 'name');
            var length = Object.getOwnPropertyDescriptor(method, 'length');
            if (name.value !== 'fromAsync' || name.writable || name.enumerable || !name.configurable) {
              throw new Error('Array.fromAsync name descriptor');
            }
            if (length.value !== 1 || length.writable || length.enumerable || !length.configurable) {
              throw new Error('Array.fromAsync length descriptor');
            }
            if (Object.getOwnPropertyDescriptor(method, 'prototype') !== undefined) {
              throw new Error('Array.fromAsync must not have an own prototype property');
            }
            if (Object.getPrototypeOf(method) !== Function.prototype) {
              throw new Error('Array.fromAsync must inherit from Function.prototype');
            }
            var rejected = false;
            try { new (Array.fromAsync)(); }
            catch (error) {
              if (!(error instanceof TypeError)) throw error;
              rejected = true;
            }
            if (!rejected) throw new Error('Array.fromAsync must not be a constructor');
        "#;
        let artifact = crate::compile_javascript(source).unwrap();
        crate::execute_javascript(&artifact.wasm).unwrap();
    }
}
