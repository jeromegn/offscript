//! Guest-owned ES builtins shared by scripts, the REPL and HTTP applications.
pub(crate) mod async_lower;
mod json_strings;
mod node_guard;
mod node_http_end;
mod node_http_open;
mod raw;
mod regexp;
pub(crate) mod strings;
pub(crate) use raw::raw;

use anyhow::{Context, Result};
use jawsm::WasmTranslator;
use tarnik_ast::{StructField, WasmType as T, WatFunction, WatInstruction as W};

pub(crate) const SOURCE: &str = concat!(
    // Built-in functions are strict: they keep no own arguments or caller.
    "'use strict';\n",
    include_str!("strings.js"),
    "\n",
    include_str!("case_mapping.js"),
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
    "\n__es.pin_builtins();\n",
);

/// Async generator driver; compiled only into scripts using async iteration.
pub(crate) const ASYNC_ITERATION_SOURCE: &str = include_str!("async_generators.js");

pub(crate) fn install(translator: &mut WasmTranslator, http: bool) -> Result<()> {
    // The async generator driver is compiled only into scripts that use
    // async iteration (see uses_async_iteration), and so are its helpers.
    let async_iteration =
        !translator.async_generator_functions.is_empty() || translator.has_async_iteration;
    let m = &mut translator.module;
    // Brand for JSON.rawJSON objects, stored in the object's value slot.
    m.add_type(
        "$RawJSONRecord",
        T::Struct(vec![StructField {
            name: Some("$brand_tag".into()),
            ty: T::I32,
            mutable: false,
        }]),
    );
    // The general JSON serializer's rawJSON test needs that type.
    if !m.is_frozen("fs_json_is_raw_json") {
        let raw_test = m
            .get_function_mut("fs_json_is_raw_json")
            .context("JSON rawJSON test")?;
        raw_test.body.borrow_mut().clear();
        raw_test.add_instruction(W::Identifier(crate::allocator::flat_body(
            "local.get $value ref.test (ref $Object)
             if (result i32)
               local.get $value ref.cast (ref $Object) struct.get $Object $value ref.test (ref $RawJSONRecord)
             else i32.const 0 end",
        )));
    }
    node_guard::install(m);
    node_http_end::install(m);
    node_http_open::install(m);
    strings::install(m);
    regexp::install(m);
    json_strings::install(m);
    async_lower::install(m, http);
    install_destructure_helpers(m);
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
            "pin_builtins",
            vec![],
            "call $fs_pin_builtin_prototypes ref.null any",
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
            "date_field",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s local.get $a2 ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s call $fs_date_field",
        ),
        (
            "date_method_setHours",
            vec![T::Anyref, T::Anyref, T::Anyref, T::Anyref],
            "local.get $meta call $fs_require_call local.get $this i32.const 1 i32.const 4 local.get $arguments array.len local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_date_set_time",
        ),
        (
            "date_method_setUTCHours",
            vec![T::Anyref, T::Anyref, T::Anyref, T::Anyref],
            "local.get $meta call $fs_require_call local.get $this i32.const 0 i32.const 4 local.get $arguments array.len local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_date_set_time",
        ),
        (
            "date_method_setMinutes",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $meta call $fs_require_call local.get $this i32.const 1 i32.const 5 local.get $arguments array.len local.get $a0 local.get $a1 local.get $a2 ref.null any call $fs_date_set_time",
        ),
        (
            "date_method_setUTCMinutes",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $meta call $fs_require_call local.get $this i32.const 0 i32.const 5 local.get $arguments array.len local.get $a0 local.get $a1 local.get $a2 ref.null any call $fs_date_set_time",
        ),
        (
            "date_method_setSeconds",
            vec![T::Anyref, T::Anyref],
            "local.get $meta call $fs_require_call local.get $this i32.const 1 i32.const 6 local.get $arguments array.len local.get $a0 local.get $a1 ref.null any ref.null any call $fs_date_set_time",
        ),
        (
            "date_method_setUTCSeconds",
            vec![T::Anyref, T::Anyref],
            "local.get $meta call $fs_require_call local.get $this i32.const 0 i32.const 6 local.get $arguments array.len local.get $a0 local.get $a1 ref.null any ref.null any call $fs_date_set_time",
        ),
        (
            "date_method_setMilliseconds",
            vec![T::Anyref],
            "local.get $meta call $fs_require_call local.get $this i32.const 1 i32.const 7 local.get $arguments array.len local.get $a0 ref.null any ref.null any ref.null any call $fs_date_set_time",
        ),
        (
            "date_method_setUTCMilliseconds",
            vec![T::Anyref],
            "local.get $meta call $fs_require_call local.get $this i32.const 0 i32.const 7 local.get $arguments array.len local.get $a0 ref.null any ref.null any ref.null any call $fs_date_set_time",
        ),
        (
            "date_method_getFullYear",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 0 i32.const 1 call $fs_date_get",
        ),
        (
            "date_method_getMonth",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 1 i32.const 1 call $fs_date_get",
        ),
        (
            "date_method_getDate",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 2 i32.const 1 call $fs_date_get",
        ),
        (
            "date_method_getDay",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 3 i32.const 1 call $fs_date_get",
        ),
        (
            "date_method_getHours",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 4 i32.const 1 call $fs_date_get",
        ),
        (
            "date_method_getMinutes",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 5 i32.const 1 call $fs_date_get",
        ),
        (
            "date_method_getSeconds",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 6 i32.const 1 call $fs_date_get",
        ),
        (
            "date_method_getMilliseconds",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 7 i32.const 1 call $fs_date_get",
        ),
        (
            "date_method_getUTCFullYear",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 0 i32.const 0 call $fs_date_get",
        ),
        (
            "date_method_getUTCMonth",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 1 i32.const 0 call $fs_date_get",
        ),
        (
            "date_method_getUTCDate",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 2 i32.const 0 call $fs_date_get",
        ),
        (
            "date_method_getUTCDay",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 3 i32.const 0 call $fs_date_get",
        ),
        (
            "date_method_getUTCHours",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 4 i32.const 0 call $fs_date_get",
        ),
        (
            "date_method_getUTCMinutes",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 5 i32.const 0 call $fs_date_get",
        ),
        (
            "date_method_getUTCSeconds",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 6 i32.const 0 call $fs_date_get",
        ),
        (
            "date_method_getUTCMilliseconds",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 7 i32.const 0 call $fs_date_get",
        ),
        (
            "date_method_getTimezoneOffset",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 9 i32.const 0 call $fs_date_get",
        ),
        (
            "date_method_getTime",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 8 i32.const 0 call $fs_date_get",
        ),
        (
            "date_method_valueOf",
            vec![],
            "local.get $meta call $fs_require_call local.get $this i32.const 8 i32.const 0 call $fs_date_get",
        ),
        (
            "date_local_offset",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Number) struct.get $Number $value call $fs_date_local_offset call $new_number",
        ),
        (
            "date_parse",
            vec![T::Anyref],
            "local.get $a0 call $fs_date_parse",
        ),
        (
            "date_format",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 ref.cast (ref $Number) struct.get $Number $value local.get $a1 ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s call $fs_date_format",
        ),
        (
            "date_from_values",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s local.get $a1 call $fs_date_from_values call $new_number",
        ),
        (
            "date_utc_from_local",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Number) struct.get $Number $value call $fs_date_utc_from_local call $new_number",
        ),
        (
            "is_set_iterator",
            vec![T::Anyref],
            "local.get $a0 ref.test (ref $Object) if local.get $a0 ref.cast (ref $Object) struct.get $Object $value ref.test (ref $CollectionIteratorRecord) if local.get $a0 ref.cast (ref $Object) struct.get $Object $value ref.cast (ref $CollectionIteratorRecord) struct.get $CollectionIteratorRecord $kind i32.const 2 i32.shr_u i32.const 1 i32.eq call $new_boolean return end end i32.const 0 call $new_boolean",
        ),
        (
            "uri_encode",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s call $fs_uri_encode",
        ),
        (
            "uri_decode",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s call $fs_uri_decode",
        ),
        (
            "date_zone_abbreviation",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Number) struct.get $Number $value call $fs_date_zone_abbreviation",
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
        // CreateDataProperty fast path: a boolean that is true when the element was stored.
        (
            "try_define_array_data_property",
            vec![T::Anyref, T::I32, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_try_create_array_data_property_any call $new_boolean",
        ),
        // CreateDataProperty on an existing own default data property of a
        // plain compact Object; false (nothing done) otherwise.
        (
            "json_redefine_data_property",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_json_redefine_data call $new_boolean",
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
        // The native promise core (vendor/jawsm/src/wasm.rs). Callers pass
        // intrinsic promises created by promise_new or the Promise constructor.
        ("crypto_register", vec![T::Anyref], "local.get $a0 call $fs_web_crypto_algorithm_register"),

        ("fetch_register", vec![T::Anyref], "local.get $a0 call $fs_web_fetch_register"),
        ("compression_register", vec![T::Anyref], "local.get $a0 call $fs_web_compression_register ref.null any"),
        ("compression", vec![T::Anyref; 3], "local.get $a0 call $ToInt32 local.get $a1 local.get $a2 call $fs_web_compression_op"),
        // Opt-in Node.js compatibility (src/node_compat.rs); present only
        // when node_compat::configure kept its fs_node_ natives.
        ("node_env", vec![], "i32.const 0 call $fs_node_text"),
        ("node_cwd", vec![], "i32.const 1 call $fs_node_text"),
        ("node_argv", vec![], "i32.const 3 call $fs_node_text"),
        ("node_hrtime", vec![], "call $fs_node_hrtime"),
        ("node_write_std", vec![T::I32, T::Anyref], "local.get $a0 local.get $a1 call $fs_node_write_std call $new_boolean"),
        ("node_tick_push", vec![T::Anyref, T::I32, T::Anyref, T::Anyref], "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_node_tick_push"),
        ("node_tick_push_all", vec![], "local.get $arguments call $fs_node_tick_push_all"),
        ("node_events_names", vec![T::Anyref; 5], "local.get $a0 local.get $a1 local.get $a2 local.get $a3 local.get $a4 call $fs_node_events_names"),
        ("node_events_add", vec![T::Anyref; 3], "local.get $a0 local.get $a1 local.get $a2 call $fs_node_events_add call $new_boolean"),
        ("node_events_remove", vec![T::Anyref; 3], "local.get $a0 local.get $a1 local.get $a2 call $fs_node_events_remove call $new_boolean"),
        ("node_set_immediate", vec![T::Anyref], "local.get $a0 call $fs_node_set_immediate"),
        ("node_start_immediates", vec![T::Anyref], "local.get $a0 call $fs_node_batch_start f64.convert_i32_s call $new_number"),
        // The message of the last failed node:zlib/node:crypto host call.
        ("node_last_error", vec![], "i32.const 2 call $fs_node_text"),
        ("node_zlib_bind", vec![T::Anyref], "local.get $a0 call $fs_node_zlib_bind"),
        (
            "node_zlib_oneshot",
            vec![T::I32, T::I32, T::I32, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 local.get $a4 call $fs_node_zlib_oneshot",
        ),
        (
            "node_zlib_create",
            vec![T::I32, T::I32, T::I32, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_node_zlib_create",
        ),
        ("node_zlib_push", vec![T::Anyref, T::I32, T::Anyref], "local.get $a0 local.get $a1 local.get $a2 call $fs_node_zlib_push"),
        ("node_zlib_close", vec![T::Anyref], "local.get $a0 call $fs_node_zlib_close"),
        ("node_zlib_crc32", vec![T::I32, T::Anyref], "local.get $a0 local.get $a1 call $fs_node_zlib_crc32"),
        ("node_crypto_uuid", vec![], "call $fs_web_crypto_random_uuid"),
        ("node_crypto_bind", vec![T::Anyref], "local.get $a0 call $fs_node_crypto_bind"),
        ("node_crypto_call",
            vec![T::I32, T::Anyref, T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 local.get $a4 call $fs_node_crypto_call",
        ),
        ("node_io_bind", vec![T::Anyref], "local.get $a0 call $fs_node_io_bind"),
        ("node_simple_listener", vec![T::Anyref], "local.get $a0 call $fs_node_simple_listener f64.convert_i32_s call $new_number"),
        ("node_guard", vec![T::Anyref], "local.get $a0 call $fs_node_guard"),
        ("node_intact", vec![T::Anyref], "local.get $a0 call $fs_node_intact call $new_boolean"),
        ("node_matches", vec![T::Anyref; 3], "local.get $a0 local.get $a1 local.get $a2 local.get $arguments array.len call $fs_node_matches call $new_boolean"),
        ("node_header_name", vec![T::Anyref], "local.get $a0 call $fs_http_header_name"),
        ("node_invalid_header_char", vec![T::Anyref], "local.get $a0 call $fs_node_invalid_header_char call $new_boolean"),
        ("node_http_reply", vec![T::I32, T::Anyref, T::Anyref, T::Anyref], "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_node_http_reply call $new_boolean"),
        ("node_http_plan", vec![T::Anyref], "local.get $a0 call $fs_node_http_plan"),
        ("node_http_date", vec![T::Anyref; 3], "local.get $a0 local.get $a1 local.get $a2 call $fs_node_http_date ref.null any"),
        ("node_http_end", vec![T::Anyref; 3], "local.get $a0 local.get $a1 local.get $a2 call $fs_node_http_end f64.convert_i32_s call $new_number"),
        ("node_http_open_plan", vec![T::Anyref], "local.get $a0 call $fs_node_http_open_plan"),
        ("node_http_open", vec![T::Anyref; 4], "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_node_http_open"),
        ("node_http_decode", vec![T::Anyref], "local.get $a0 call $fs_node_http_decode"),
        ("node_http_ctl", vec![T::I32, T::I32, T::Anyref], "local.get $a0 local.get $a1 local.get $a2 call $fs_node_http_ctl"),
        ("node_tcp_start", vec![T::Anyref, T::Anyref], "local.get $a0 local.get $a1 call $fs_node_tcp_start"),
        ("node_tcp_ctl", vec![T::I32, T::Anyref, T::Anyref], "local.get $a0 local.get $a1 local.get $a2 call $fs_node_tcp_ctl"),
        ("node_fs_call", vec![T::I32, T::Anyref, T::Anyref], "local.get $a0 local.get $a1 local.get $a2 call $fs_node_fs_call"),
        // KeyObject.from: a CryptoKey's secret bytes (a1 = byte length) or
        // its SPKI (a1 = 1) / PKCS #8 (a1 = 2) DER, through the Web Crypto
        // export operations, whose host still enforces extractability.
        ("node_crypto_key_raw", vec![T::Anyref, T::Anyref], "i32.const 6 local.get $a0 local.get $a1 call $fs_web_crypto_algorithm_op"),
        ("node_crypto_key_der", vec![T::Anyref, T::Anyref], "i32.const 33 local.get $a0 local.get $a1 call $fs_web_crypto_algorithm_op"),
        ("node_type_of", vec![T::Anyref], "local.get $a0 call $fs_node_type_of"),
        ("node_namespace_brand", vec![T::Anyref], "local.get $a0 call $fs_node_namespace_brand_set"),
        ("node_async_frame_get", vec![], "call $fs_node_async_frame_get"),
        ("node_async_frame_set", vec![T::Anyref], "local.get $a0 call $fs_node_async_frame_set"),
        ("node_als_get", vec![T::I32, T::Anyref], "local.get $a0 local.get $a1 call $fs_node_als_get"),
        ("node_als_has", vec![T::I32], "local.get $a0 call $fs_node_als_has call $new_boolean"),
        ("node_als_enter", vec![T::I32, T::Anyref], "local.get $a0 local.get $a1 call $fs_node_als_enter"),
        ("node_als_delete", vec![T::I32], "local.get $a0 call $fs_node_als_delete"),
        (
            "node_is_uint8_array",
            vec![T::Anyref],
            "local.get $a0 ref.test (ref $Object) if (result i32) local.get $a0 ref.cast (ref $Object) struct.get $Object $value ref.test (ref $Uint8ArrayRecord) if (result i32) local.get $a0 ref.cast (ref $Object) struct.get $Object $value ref.cast (ref $Uint8ArrayRecord) struct.get $Uint8ArrayRecord $length_tracking i32.const 2046 i32.and i32.eqz else i32.const 0 end else i32.const 0 end call $new_boolean",
        ),
        (
            "node_is_typed_array",
            vec![T::Anyref],
            "local.get $a0 call $fs_is_uint8array call $new_boolean",
        ),
        (
            "node_buf_subarray",
            vec![T::Anyref; 4],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_node_buf_subarray",
        ),
        (
            "node_buf_view",
            vec![T::Anyref, T::I32, T::I32],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_node_buf_view",
        ),
        (
            "node_buf_index_of",
            vec![T::Anyref, T::Anyref, T::I32, T::I32],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_node_buf_index_of f64.convert_i32_s call $new_number",
        ),
        (
            "node_buf_is_utf8",
            vec![T::Anyref],
            "local.get $a0 i32.const 1 call $fs_node_buf_validate f64.convert_i32_s call $new_number",
        ),
        (
            "node_buf_is_ascii",
            vec![T::Anyref],
            "local.get $a0 i32.const 0 call $fs_node_buf_validate f64.convert_i32_s call $new_number",
        ),
        (
            "node_utf8_byte_length",
            vec![T::Anyref],
            "local.get $a0 call $fs_node_utf8_byte_length f64.convert_i32_s call $new_number",
        ),
        (
            "node_buf_utf8_write",
            vec![T::Anyref, T::Anyref, T::I32, T::I32],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_node_buf_utf8_write f64.convert_i32_s call $new_number",
        ),
        (
            "node_buf_utf8_slice",
            vec![T::Anyref, T::I32, T::I32],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_node_buf_utf8_slice",
        ),
        (
            "node_buf_from_utf8",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 call $fs_node_buf_from_utf8",
        ),
        ("streams_register", vec![T::Anyref; 2], "local.get $a0 local.get $a1 call $ToInt32 call $fs_web_streams_register ref.null any"),
        ("streams_codec", vec![T::Anyref; 3], "local.get $a0 call $ToInt32 local.get $a1 local.get $a2 call $fs_web_streams_codec_op"),
        ("streams_bytes", vec![T::Anyref; 2], "local.get $a0 call $ToInt32 local.get $a1 call $fs_web_streams_bytes"),
        ("streams_state", vec![T::Anyref; 2], "local.get $a0 local.get $a1 call $fs_web_streams_state"),
        ("streams_abort", vec![T::Anyref; 3], "local.get $a0 call $ToInt32 local.get $a1 local.get $a2 call $fs_web_streams_abort_op"),
        ("promise_new", vec![], "call $fs_promise_new"),
        (
            "promise_resolve",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 ref.cast (ref $Object) local.get $a1 call $fs_promise_resolve ref.null any",
        ),
        (
            "promise_fulfill",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 ref.cast (ref $Object) i32.const 1 local.get $a1 call $fs_promise_settle ref.null any",
        ),
        (
            "promise_reject",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 ref.cast (ref $Object) i32.const 2 local.get $a1 call $fs_promise_settle ref.null any",
        ),
        (
            "promise_resolve_intrinsic",
            vec![T::Anyref],
            "local.get $a0 call $fs_promise_resolve_intrinsic",
        ),
        ("promise_drain", vec![], "call $fs_promise_drain ref.null any"),
        ("vm_timer_scope", vec![T::I32], "local.get $a0 call $fs_vm_timer_scope ref.null any"),
        // A job calling fn(value) with the given owner (FinalizationRegistry
        // cleanup), and the poll a drain calls when its queue is empty.
        (
            "queue_job",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "i32.const 2 local.get $a0 local.get $a1 ref.null any local.get $a2 call $fs_job_enqueue ref.null any",
        ),
        (
            "finalization_poll",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Function) global.set $fs_finalization_poll ref.null any",
        ),
        (
            "promise_state",
            vec![T::Anyref],
            "local.get $a0 call $fs_promise_state f64.convert_i32_s call $new_number",
        ),
        (
            "promise_result",
            vec![T::Anyref],
            "local.get $a0 call $fs_promise_result",
        ),
        (
            "promise_perform_then",
            vec![T::Anyref; 6],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 local.get $a4 local.get $a5 call $fs_promise_perform_then_guest ref.null any",
        ),
        (
            "promise_await_callbacks",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_promise_await_callbacks ref.null any",
        ),
        // Installed as Promise.prototype.then itself.
        (
            "promise_then",
            vec![T::Anyref, T::Anyref],
            "local.get $this local.get $a0 local.get $a1 call $fs_promise_then",
        ),
        // Promise.prototype.finally's fast path: the child promise, or undefined.
        (
            "promise_finally",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 call $fs_promise_finally",
        ),
        (
            "promise_finally_slow",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 call $fs_promise_finally_slow ref.null any",
        ),
        (
            "promise_protect",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_promise_protect ref.null any",
        ),
        // Installed as the global queueMicrotask.
        (
            "queue_microtask",
            vec![T::Anyref],
            "local.get $a0 call $fs_queue_microtask ref.null any",
        ),
        // The Promise constructor's body after its argument checks.
        (
            "promise_construct",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 call $fs_promise_construct ref.null any",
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
        // JSON.parse and JSON.stringify's plain-data path in the runtime
        // (docs/json.md); json.js keeps the reviver walk and the general
        // stringify algorithm.
        (
            "json_parse",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 call $ToString local.get $a1 call $cast_ref_to_i32_bool call $fs_json_parse",
        ),
        // Opaque parser nodes are read only by the captured reviver helpers.
        (
            "json_node_value",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $JSONParseNode) struct.get $JSONParseNode $value",
        ),
        (
            "json_node_children",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $JSONParseNode) struct.get $JSONParseNode $children",
        ),
        (
            "json_node_source",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $JSONParseNode) call $fs_json_node_source",
        ),
        (
            "json_stringify",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 call $fs_json_stringify",
        ),
        (
            "json_stringify_at",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s call $fs_json_stringify_at",
        ),
        // The general algorithm (replacer function, property list, toJSON,
        // accessors, proxies), written natively (docs/json.md).
        (
            "json_revive",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_json_revive",
        ),
        (
            "json_stringify_general",
            vec![T::Anyref, T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 local.get $a3 call $fs_json_stringify_general",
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
        (
            "async_stack_move",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 call $fs_async_stack_move ref.null any",
        ),
    ]
    .into_iter()
    .chain(
        [
            // %AsyncGeneratorPrototype% methods: the native driver.
            (
                "async_generator_next",
                vec![T::Anyref],
                "local.get $this i32.const 0 local.get $a0 call $fs_ag_method",
            ),
            (
                "async_generator_return",
                vec![T::Anyref],
                "local.get $this i32.const 1 local.get $a0 call $fs_ag_method",
            ),
            (
                "async_generator_throw",
                vec![T::Anyref],
                "local.get $this i32.const 2 local.get $a0 call $fs_ag_method",
            ),
            // %AsyncFromSyncIteratorPrototype% methods. A missing argument
            // differs from undefined: it is not forwarded.
            (
                "async_from_sync_next",
                vec![T::Anyref],
                "local.get $this i32.const 0 local.get $a0 local.get $arguments array.len i32.const 0 i32.gt_s call $fs_afs_method",
            ),
            (
                "async_from_sync_return",
                vec![T::Anyref],
                "local.get $this i32.const 1 local.get $a0 local.get $arguments array.len i32.const 0 i32.gt_s call $fs_afs_method",
            ),
            (
                "async_from_sync_throw",
                vec![T::Anyref],
                "local.get $this i32.const 2 local.get $a0 local.get $arguments array.len i32.const 0 i32.gt_s call $fs_afs_method",
            ),
            (
                "async_from_sync_prototype",
                vec![T::Anyref],
                "local.get $a0 global.set $fs_async_from_sync_prototype ref.null any",
            ),
        ]
        .into_iter()
        .filter(|_| async_iteration),
    ) {
        if name.starts_with("compression") && m.get_function("fs_web_compression_op").is_none() { continue; }
        if name.starts_with("node_") && m.get_function("fs_node_text").is_none() { continue; }
        if matches!(
            name,
            "node_buf_is_utf8"
                | "node_buf_is_ascii"
                | "node_utf8_byte_length"
                | "node_buf_utf8_write"
                | "node_buf_utf8_slice"
                | "node_buf_from_utf8"
        ) && m.get_function("fs_node_buf_validate").is_none()
        {
            continue;
        }
        if name == "node_crypto_uuid" && m.get_function("fs_web_crypto_random_uuid").is_none() { continue; }
        if name.starts_with("node_crypto_key_") && m.get_function("fs_web_crypto_algorithm_op").is_none() { continue; }
        if name.starts_with("crypto_") && m.get_function("fs_web_crypto_algorithm_register").is_none() { continue; }
        if name == "wasm_register" && m.get_function("fs_web_asm_register").is_none() { continue; }
        if name.starts_with("fetch_") && m.get_function("fs_web_fetch_op").is_none() { continue; }
        if name == "streams_codec" && m.get_function("fs_web_streams_codec_op").is_none() { continue; }
        if name.starts_with("streams_") && m.get_function("fs_web_streams_abort_op").is_none() { continue; }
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
        // Date.prototype's getters are named for their methods.
        let method_name = name.strip_prefix("date_method_");
        let public_builtin = name == "promise_then" || method_name.is_some();
        let mut property = Vec::with_capacity(if public_builtin { 14 } else { 8 });
        property.extend([
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(scope.clone()),
            W::ref_func(format!("$fs_es_{name}")),
            W::ref_null_any(),
        ]);
        if public_builtin {
            // This function becomes Promise.prototype.then (or a Date
            // getter). Install lazy length/name metadata together, before
            // either key materializes.
            let name_key = match method_name {
                Some(method) => m.add_data(method.encode_utf16().flat_map(u16::to_le_bytes).collect()).0,
                None => key,
            };
            property.extend([
                W::call("$new_function"),
                W::i32_const(name_key as i32),
                W::i32_const(parameters.len() as i32),
                W::call("$fs_named_builtin"),
                W::i32_const(5), W::i32_const(0), W::struct_new("$Property"),
            ]);
        } else { property.push(W::call("$create_property_function")); }
        property.push(W::call("$set_property"));
        setup.add_instructions(property);
    }
    // `__es.invoke(f, receiver, ...args)`: a built-in, so that its calls take
    // the scalar entry (src/call_arguments.rs, fs_scalar_invoke).
    let (invoke_key, _) = m.add_data("invoke".encode_utf16().flat_map(u16::to_le_bytes).collect());
    setup.add_instructions(vec![
        W::local_get("$object"),
        W::i32_const(invoke_key as i32),
        W::global_get("$global_scope"),
        W::ref_cast(scope.clone()),
        W::ref_func("$Function_invoke"),
        W::ref_null_any(),
        W::call("$new_function"),
        W::i32_const(invoke_key as i32),
        W::i32_const(2),
        W::call("$fs_named_builtin"),
        W::i32_const(5),
        W::i32_const(0),
        W::struct_new("$Property"),
        W::call("$set_property"),
    ]);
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
    // `__fsDrain` runs the microtask checkpoint: compiled programs and the
    // HTTP runtime call it by name. Like __es it is a declared binding, not
    // a property of globalThis.
    let (drain, _) = m.add_data("__fsDrain".encode_utf16().flat_map(u16::to_le_bytes).collect());
    let (drain_helper, _) =
        m.add_data("promise_drain".encode_utf16().flat_map(u16::to_le_bytes).collect());
    setup.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(scope.clone()),
        W::i32_const(key as i32),
        W::local_get("$object"),
        W::i32_const(1),
        W::call("$declare_variable"),
        W::global_get("$global_scope"),
        W::ref_cast(scope),
        W::i32_const(drain as i32),
        W::local_get("$object"),
        W::i32_const(drain_helper as i32),
        W::call("$get_property_value"),
        W::i32_const(1),
        W::call("$declare_variable"),
    ]);
    m.add_function(setup);
    // Runs once per realm, before hoisted declarations replace the legacy Promise.
    m.get_function_mut("install_globals")
        .context("shared builtin initialization")?
        .add_instruction(W::call("$fs_es_install"));
    // Temporal's natives join __es, so they are installed after it; only
    // programs that can reach Temporal get them (docs/temporal.md).
    crate::temporal::install(translator)?;
    // Intl's natives join __es, so they are installed after it; only
    // programs that can reach Intl get them (docs/intl.md).
    crate::intl::install(translator)?;
    Ok(())
}

/// Runtime helpers for guarded dense-Array destructuring and unescaped `...rest`
/// parameter destructuring. Exported through the shared runtime manifest so
/// script, module, lazy, and promoted Tier-2 units all reuse one compact copy.
fn install_destructure_helpers(module: &mut tarnik_ast::WatModule) {
    raw(
        module,
        "fs_destructure_rest_guard",
        &[("$has_rest", T::I32)],
        Some(T::I32),
        &[
            ("$pins", T::ref_null("$ArrayIterationPins")),
            ("$checked", T::ref_null("$Object")),
        ],
        r#"
        block $iter_ok
          block $iter_slow
            global.get $fs_array_iteration_pins
            br_on_null $iter_slow
            local.tee $pins
            struct.get $ArrayIterationPins $pin_epoch
            global.get $fs_pin_epoch
            i32.ne
            br_if $iter_slow
            global.get $global_array_prototype
            local.get $pins
            struct.get $ArrayIterationPins $prototype
            ref.eq
            br_if $iter_ok
          end
          call $fs_array_iteration_intact
          i32.eqz
          if
            i32.const 0
            return
          end
        end
        local.get $has_rest
        i32.eqz
        if
          block $ret_ok
            global.get $fs_array_return_epoch
            global.get $fs_watch_epoch
            i32.eq
            global.get $fs_array_return_epoch
            i32.const 0
            i32.gt_s
            i32.and
            if
              global.get $fs_array_return_checked
              local.tee $checked
              ref.is_null
              i32.eqz
              if
                global.get $global_array_iterator_prototype
                local.get $checked
                ref.eq
                br_if $ret_ok
              end
            end
            global.get $global_array_iterator_prototype
            call $fs_array_iterator_chain_lacks_return
            return
          end
        end
        i32.const 1
        "#,
    );
    raw(
        module,
        "fs_destructure_array_guard",
        &[("$source", T::Anyref), ("$has_rest", T::I32)],
        Some(T::ref_null("$Array")),
        &[
            ("$arr", T::ref_null("$Array")),
            ("$props", T::ref_null("$PropertyMap")),
        ],
        r#"
        block $fail
          global.get $fs_array_indexed_prototype_clean
          i32.eqz
          br_if $fail
          block $is_array (result (ref $Array))
            local.get $source
            br_on_cast $is_array anyref (ref $Array)
            drop
            br $fail
          end
          local.tee $arr
          struct.get $Array $sparse_tail
          br_if $fail
          global.get $global_array_prototype
          br_on_null $fail
          local.get $arr
          struct.get $Array $own_prototype
          block $proto_obj (param anyref) (result (ref $Object))
            br_on_cast $proto_obj anyref (ref $Object)
            drop
            br $fail
          end
          ref.eq
          i32.eqz
          br_if $fail
          block $props_ok
            local.get $arr
            struct.get $Array $properties
            br_on_null $props_ok
            local.tee $props
            struct.get $PropertyMap $interner
            ref.is_null
            i32.eqz
            br_if $fail
            global.get $fs_match_array_shape
            br_on_null $fail
            local.get $props
            struct.get $PropertyMap $shape
            ref.eq
            i32.eqz
            br_if $fail
          end
          local.get $has_rest
          call $fs_destructure_rest_guard
          i32.eqz
          br_if $fail
          local.get $arr
          return
        end
        ref.null $Array
        "#,
    );
    raw(
        module,
        "fs_destructure_array_get",
        &[("$arr", T::ref_null("$Array")), ("$index", T::I32)],
        Some(T::Anyref),
        &[("$v", T::Anyref), ("$n", T::F64)],
        r#"
        local.get $index
        local.get $arr
        struct.get $Array $length
        i32.ge_u
        if
          ref.null any
          return
        end
        block $numeric (result (ref $F64Array))
          local.get $arr
          struct.get $Array $numbers
          br_on_non_null $numeric
          local.get $arr
          struct.get $Array $array
          local.get $index
          array.get $AnyrefArray
          local.tee $v
          block $not_i31 (param anyref) (result anyref)
            br_on_cast_fail $not_i31 anyref (ref i31)
            i31.get_u
            i32.const 3
            i32.eq
            if
              ref.null any
              return
            end
            local.get $v
            return
          end
          return
        end
        local.get $index
        array.get $F64Array
        local.tee $n
        i64.reinterpret_f64
        i64.const 9219994337134247937
        i64.eq
        if
          ref.null any
          return
        end
        local.get $n
        struct.new $Number
        "#,
    );
    raw(
        module,
        "fs_destructure_array_rest",
        &[("$arr", T::ref_null("$Array")), ("$start", T::I32)],
        Some(T::Anyref),
        &[
            ("$len", T::I32),
            ("$count", T::I32),
            ("$out", T::ref_null("$Array")),
            ("$cells", T::ref_null("$AnyrefArray")),
            ("$src_cells", T::ref_null("$AnyrefArray")),
            ("$src_nums", T::ref_null("$F64Array")),
            ("$i", T::I32),
            ("$v", T::Anyref),
            ("$n", T::F64),
        ],
        r#"
        local.get $arr
        struct.get $Array $length
        local.tee $len
        local.get $start
        i32.le_u
        if
          i32.const 0
          call $create_array
          return
        end
        local.get $len
        local.get $start
        i32.sub
        local.tee $count
        call $create_array
        local.tee $out
        struct.get $Array $array
        local.set $cells
        block $boxed
          local.get $arr
          struct.get $Array $numbers
          br_on_null $boxed
          local.set $src_nums
          loop $num_loop
            local.get $i
            local.get $count
            i32.lt_u
            if
              local.get $cells
              local.get $i
              local.get $src_nums
              local.get $start
              local.get $i
              i32.add
              array.get $F64Array
              local.tee $n
              i64.reinterpret_f64
              i64.const 9219994337134247937
              i64.eq
              if (result anyref)
                ref.null any
              else
                local.get $n
                struct.new $Number
              end
              array.set $AnyrefArray
              local.get $i
              i32.const 1
              i32.add
              local.set $i
              br $num_loop
            end
          end
          local.get $out
          return
        end
        local.get $arr
        struct.get $Array $array
        local.set $src_cells
        loop $ref_loop
          local.get $i
          local.get $count
          i32.lt_u
          if
            local.get $cells
            local.get $i
            local.get $src_cells
            local.get $start
            local.get $i
            i32.add
            array.get $AnyrefArray
            local.tee $v
            block $not_i31 (param anyref) (result anyref)
              br_on_cast_fail $not_i31 anyref (ref i31)
              i31.get_u
              i32.const 3
              i32.eq
              if (result anyref)
                ref.null any
              else
                local.get $v
              end
            end
            array.set $AnyrefArray
            local.get $i
            i32.const 1
            i32.add
            local.set $i
            br $ref_loop
          end
        end
        local.get $out
        "#,
    );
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
        crate::units::testing::run(source);
    }
}

/// The budget is the runtime's, so these run units against the shared
/// runtime rather than compiling whole modules.
#[cfg(test)]
mod microtask_budget_tests {
    fn run(budget: Option<u32>) -> anyhow::Result<String> {
        let source = r#"
            (async function () {
              var sum = 0;
              for (var i = 0; i < 300; i++) sum += await i;
              console.log(sum);
            })();
        "#;
        crate::units::testing::try_run_unit(&crate::units::testing::unit(source), budget)
    }

    // FinalizationRegistry cleanup jobs are ordinary jobs of the drain: the
    // poll queues one per registry once the queue is empty, in registration
    // order, and they count toward the budget.
    #[test]
    fn finalization_cleanup_jobs_count_toward_the_budget() {
        let source = r#"
            var cleaned = 0;
            var registries = [0, 1, 2].map(function () {
              return new FinalizationRegistry(function () { cleaned++; });
            });
            (function () { registries.forEach(function (r) { r.register({}, 1); }); })();
            var last = new FinalizationRegistry(function () { console.log('cleaned ' + cleaned); });
            (function () { last.register({}, 1); })();
            JAWSM.collectGarbage();
        "#;
        let unit = crate::units::testing::unit(source);
        let run = |budget| crate::units::testing::try_run_unit(&unit, budget);
        assert_eq!(run(None).unwrap(), "cleaned 3\n");
        assert_eq!(run(Some(4)).unwrap(), "cleaned 3\n");
        let error = run(Some(3)).unwrap_err().to_string();
        assert!(error.contains("Microtask budget exceeded"), "{error}");
    }

    #[test]
    fn hosts_set_or_remove_the_microtask_budget() {
        assert_eq!(run(None).unwrap(), "44850\n");
        assert_eq!(run(Some(0)).unwrap(), "44850\n");
        assert_eq!(run(Some(301)).unwrap(), "44850\n");
        let error = run(Some(100)).unwrap_err().to_string();
        assert!(error.contains("Microtask budget exceeded"), "{error}");
    }
}
