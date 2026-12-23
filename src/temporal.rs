//! Temporal: the runtime half.
//!
//! A program that can reach `Temporal` (src/feature_use.rs) gets three
//! pieces that no other program carries, so other programs compile to the
//! same bytes as before:
//!
//! - the JavaScript layer, [`SOURCE`] (src/temporal.js), lowered as a
//!   prelude: constructors, prototypes, argument conversion, property bags
//!   and options, in the order the specification observes them;
//! - the natives installed here on the private `__es` object, which marshal
//!   operands into the engine's memory, call it, and turn its results into
//!   values, Temporal objects or exceptions;
//! - the engine itself (crates/temporal, temporal_rs), linked by
//!   `regex_engine::link` into the placeholder memory and stubs declared
//!   here. Its imports are the `offscript:temporal` host functions
//!   declared here (time zone data and the clock, src/host.rs).
//!
//! A Temporal object is an ordinary object whose value slot holds a
//! `$TemporalRecord`: its kind (`Kind` in crates/temporal/lib.rs) and its
//! fields as numbers.
#[cfg(not(offscript_compact))]
use anyhow::{Context, Result};
#[cfg(not(offscript_compact))]
use jawsm::WasmTranslator;
#[cfg(not(offscript_compact))]
use tarnik_ast::{Global, Signature, StructField, WasmType as T, WatFunction, WatInstruction as W};

/// The JavaScript layer.
#[cfg(not(offscript_compact))]
pub(crate) const SOURCE: &str = include_str!("temporal.js");

/// The engine's exports that the runtime calls, with their parameter counts.
#[cfg(not(offscript_compact))]
const ENGINE_EXPORTS: [(&str, usize); 5] = [
    ("fs_temporal_io", 0),
    ("fs_temporal_text", 2),
    ("fs_temporal_call", 2),
    ("fs_temporal_output", 0),
    ("fs_temporal_output_length", 0),
];

/// The host functions the engine imports (crates/temporal/zones.rs), with
/// their parameter and result types.
#[cfg(not(offscript_compact))]
const HOST_IMPORTS: [(&str, &[T], T); 8] = [
    ("tz_get", &[T::I32, T::I32], T::I32),
    ("tz_name", &[T::I32, T::I32, T::I32], T::I32),
    ("tz_primary", &[T::I32], T::I32),
    ("tz_offset", &[T::I32, T::I64], T::I32),
    ("tz_candidates", &[T::I32, T::I64, T::I32], T::I32),
    ("tz_transition", &[T::I32, T::I64, T::I32, T::I32], T::I32),
    ("now_ns", &[], T::I64),
    ("system_time_zone", &[T::I32, T::I32], T::I32),
];

/// The host import module.
pub(crate) const HOST_MODULE: &str = "offscript:temporal";
/// The export through which the host reads and writes the engine's memory.
pub(crate) const MEMORY_EXPORT: &str = "offscript.temporal.memory";

#[cfg(not(offscript_compact))]
fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// Add Temporal to a module whose program can reach it.
#[cfg(not(offscript_compact))]
pub(crate) fn install(translator: &mut WasmTranslator) -> Result<()> {
    if !translator.may_use_temporal {
        return Ok(());
    }
    let m = &mut translator.module;
    m.add_memory("$fs_temporal_memory", 0, None);
    m.add_export(crate::regex_engine::TEMPORAL.memory_export, "memory", "$fs_temporal_memory");
    m.add_export(MEMORY_EXPORT, "memory", "$fs_temporal_memory");
    for (name, params, result) in HOST_IMPORTS {
        m.add_import(
            HOST_MODULE,
            name,
            T::Func {
                name: Some(format!("$fs_temporal_host_{name}").into()),
                signature: Box::new(Signature {
                    params: params.iter().cloned().map(|ty| (None, ty)).collect(),
                    result: Some(result),
                }),
            },
        );
    }
    // The engine's stubs: the linker replaces each body with a call into
    // the engine. An unlinked module reports the bug instead of trapping on
    // the empty placeholder memory.
    let (message_type, _) = m.add_data(utf16("TypeError"));
    let missing = m.add_data(utf16("Temporal engine not linked; this is an Offscript bug"));
    crate::ecmascript::raw(
        m,
        "fs_temporal_engine_missing",
        &[],
        None,
        &[],
        &format!(
            "i32.const {message_type} i32.const {} i32.const {} call $new_static_string call $ToString call $create_error throw $JSException",
            missing.0,
            missing.1 / 2
        ),
    );
    for (name, params) in ENGINE_EXPORTS {
        let parameters: Vec<(String, T)> = (0..params).map(|index| (format!("$p{index}"), T::I32)).collect();
        let parameters: Vec<(&str, T)> = parameters.iter().map(|(name, ty)| (name.as_str(), ty.clone())).collect();
        crate::ecmascript::raw(
            m,
            &format!("{name}_stub"),
            &parameters,
            Some(T::I32),
            &[],
            "call $fs_temporal_engine_missing i32.const 0",
        );
        m.add_export(format!("{}{name}", crate::regex_engine::TEMPORAL.function_prefix), "func", format!("${name}_stub"));
    }
    // TemporalFields holds a record's numbers; the i64 brand keeps the
    // record's shape distinct from every other struct (Wasm GC types are
    // structural).
    m.add_type("$TemporalFields", T::Array { mutable: true, ty: Box::new(T::F64) });
    m.add_type(
        "$TemporalRecord",
        T::Struct(vec![
            StructField { name: Some("$temporal_kind".into()), ty: T::I32, mutable: false },
            StructField { name: Some("$temporal_fields".into()), ty: T::r#ref("$TemporalFields"), mutable: false },
            StructField { name: Some("$temporal_brand".into()), ty: T::I64, mutable: false },
        ]),
    );
    for (name, ty, init) in [
        ("$fs_temporal_base", T::I32, W::i32_const(-1)),
        ("$fs_temporal_slot", T::I32, W::i32_const(0)),
        ("$fs_temporal_prototypes", T::ref_null("$AnyrefArray"), W::ref_null(T::Ref("$AnyrefArray".into(), tarnik_ast::Nullable::True))),
    ] {
        m.globals.insert(name.into(), Global { name: name.into(), ty, init: vec![init], mutable: true });
    }
    helpers(m);
    natives(m)?;
    m.get_function_mut("install_globals")
        .context("Temporal initialization")?
        .add_instruction(W::call("$fs_temporal_setup"));
    Ok(())
}

/// Marshalling between values and the engine's memory.
#[cfg(not(offscript_compact))]
fn helpers(m: &mut tarnik_ast::WatModule) {
    use crate::ecmascript::raw;
    let (range_error, _) = m.add_data(utf16("RangeError"));
    let (type_error, _) = m.add_data(utf16("TypeError"));
    // The I/O area's address, fetched once.
    raw(
        m,
        "fs_temporal_io_base",
        &[],
        Some(T::I32),
        &[],
        "global.get $fs_temporal_base i32.const -1 i32.eq if call $fs_temporal_io_stub global.set $fs_temporal_base end global.get $fs_temporal_base",
    );
    // Copy `length` UTF-16 units of a string into the engine's memory.
    raw(
        m,
        "fs_temporal_write_units",
        &[("$text", T::Anyref), ("$pointer", T::I32), ("$length", T::I32)],
        None,
        &[
            ("$i", T::I32),
            ("$offset", T::I32),
            ("$string", T::ref_null("$String")),
            ("$data", T::Anyref),
            ("$from", T::I32),
            ("$bytes", T::ref_null("$StringBytes")),
            ("$chars", T::ref_null("$StringChars")),
        ],
        r#"
        local.get $text ref.test (ref $StaticString)
        if
          local.get $text ref.cast (ref $StaticString) struct.get $StaticString $offset local.set $offset
          block $done loop $copy
            local.get $i local.get $length i32.ge_s br_if $done
            local.get $pointer local.get $i i32.const 1 i32.shl i32.add
            local.get $offset local.get $i i32.const 1 i32.shl i32.add i32.load16_u
            i32.store16 $fs_temporal_memory
            local.get $i i32.const 1 i32.add local.set $i
            br $copy
          end end
          return
        end
        local.get $text ref.cast (ref $String) local.set $string
        local.get $string ref.as_non_null call $fs_string_flat local.set $data
        local.get $string struct.get $String $info global.get $FS_STRING_START i32.and local.set $from
        local.get $data ref.test (ref $StringBytes)
        if
          local.get $data ref.cast (ref $StringBytes) local.set $bytes
          block $done loop $copy
            local.get $i local.get $length i32.ge_s br_if $done
            local.get $pointer local.get $i i32.const 1 i32.shl i32.add
            local.get $bytes local.get $from local.get $i i32.add array.get_u $StringBytes
            i32.store16 $fs_temporal_memory
            local.get $i i32.const 1 i32.add local.set $i
            br $copy
          end end
          return
        end
        local.get $data ref.cast (ref $StringChars) local.set $chars
        block $done loop $copy
          local.get $i local.get $length i32.ge_s br_if $done
          local.get $pointer local.get $i i32.const 1 i32.shl i32.add
          local.get $chars local.get $from local.get $i i32.add array.get_u $StringChars
          i32.store16 $fs_temporal_memory
          local.get $i i32.const 1 i32.add local.set $i
          br $copy
        end end
        "#,
    );
    // Write one operand at slot `at`; return the next free slot. Numbers as
    // themselves, strings as the text slot they were copied to, Temporal
    // objects as their kind and fields, booleans as 0 or 1, anything else
    // (undefined, null) as NaN.
    raw(
        m,
        "fs_temporal_put",
        &[("$value", T::Anyref), ("$at", T::I32)],
        Some(T::I32),
        &[
            ("$base", T::I32),
            ("$length", T::I32),
            ("$pointer", T::I32),
            ("$record", T::ref_null("$TemporalRecord")),
            ("$fields", T::ref_null("$TemporalFields")),
            ("$i", T::I32),
            ("$count", T::I32),
            ("$small", T::I32),
        ],
        r#"
        call $fs_temporal_io_base local.get $at i32.const 3 i32.shl i32.add local.set $base
        local.get $value ref.test (ref $Number)
        if
          local.get $base local.get $value ref.cast (ref $Number) struct.get $Number $value f64.store $fs_temporal_memory
          local.get $at i32.const 1 i32.add return
        end
        local.get $value ref.test (ref $StaticString) local.get $value ref.test (ref $String) i32.or
        if
          local.get $value call $fs_regex_string_length local.set $length
          global.get $fs_temporal_slot local.get $length call $fs_temporal_text_stub local.set $pointer
          local.get $value local.get $pointer local.get $length call $fs_temporal_write_units
          local.get $base global.get $fs_temporal_slot f64.convert_i32_s f64.store $fs_temporal_memory
          global.get $fs_temporal_slot i32.const 1 i32.add global.set $fs_temporal_slot
          local.get $at i32.const 1 i32.add return
        end
        local.get $value ref.test (ref $Object)
        if
          local.get $value ref.cast (ref $Object) struct.get $Object $value ref.test (ref $TemporalRecord)
          if
            local.get $value ref.cast (ref $Object) struct.get $Object $value ref.cast (ref $TemporalRecord) local.set $record
            local.get $base local.get $record struct.get $TemporalRecord $temporal_kind f64.convert_i32_s f64.store $fs_temporal_memory
            local.get $record struct.get $TemporalRecord $temporal_fields local.set $fields
            local.get $fields array.len local.set $count
            block $done loop $copy
              local.get $i local.get $count i32.ge_s br_if $done
              local.get $base local.get $i i32.const 1 i32.add i32.const 3 i32.shl i32.add
              local.get $fields local.get $i array.get $TemporalFields
              f64.store $fs_temporal_memory
              local.get $i i32.const 1 i32.add local.set $i
              br $copy
            end end
            local.get $at local.get $count i32.add i32.const 1 i32.add return
          end
        end
        local.get $value ref.test (ref i31)
        if
          local.get $value ref.cast (ref i31) i31.get_u local.set $small
          local.get $small i32.const 2 i32.lt_u
          if
            local.get $base local.get $small f64.convert_i32_u f64.store $fs_temporal_memory
            local.get $at i32.const 1 i32.add return
          end
        end
        local.get $base f64.const nan f64.store $fs_temporal_memory
        local.get $at i32.const 1 i32.add
        "#,
    );
    // The engine's output text as a string.
    raw(
        m,
        "fs_temporal_output_string",
        &[],
        Some(T::Anyref),
        &[("$pointer", T::I32), ("$length", T::I32), ("$bits", T::I32), ("$i", T::I32), ("$data", T::Anyref)],
        r#"
        call $fs_temporal_output_stub local.set $pointer
        call $fs_temporal_output_length_stub local.set $length
        block $done loop $scan
          local.get $i local.get $length i32.ge_s br_if $done
          local.get $bits local.get $pointer local.get $i i32.const 1 i32.shl i32.add i32.load16_u $fs_temporal_memory i32.or local.set $bits
          local.get $i i32.const 1 i32.add local.set $i
          br $scan
        end end
        local.get $length local.get $bits i32.const 256 i32.ge_u call $fs_string_alloc local.set $data
        i32.const 0 local.set $i
        block $done loop $copy
          local.get $i local.get $length i32.ge_s br_if $done
          local.get $data local.get $i local.get $pointer local.get $i i32.const 1 i32.shl i32.add i32.load16_u $fs_temporal_memory call $fs_units_set
          local.get $i i32.const 1 i32.add local.set $i
          br $copy
        end end
        local.get $data local.get $length local.get $bits i32.const 128 i32.lt_u call $fs_string_wrap
        "#,
    );
    // Call operation `op` with the operands `arguments[first..]` and return
    // its result; a Temporal object result fills `target` if it is not
    // undefined, else a new object with the kind's registered prototype.
    raw(
        m,
        "fs_temporal_invoke",
        &[("$op", T::I32), ("$arguments", T::r#ref("$JSArgs")), ("$first", T::I32), ("$target", T::Anyref)],
        Some(T::Anyref),
        &[
            ("$at", T::I32),
            ("$i", T::I32),
            ("$code", T::I32),
            ("$results", T::I32),
            ("$count", T::I32),
            ("$kind", T::I32),
            ("$fields", T::ref_null("$TemporalFields")),
            ("$object", T::ref_null("$Object")),
            ("$record", T::ref_null("$TemporalRecord")),
            ("$array", T::ref_null("$Array")),
        ],
        &format!(
            r#"
        i32.const 0 global.set $fs_temporal_slot
        local.get $first local.set $i
        block $done loop $operands
          local.get $i local.get $arguments array.len i32.ge_s br_if $done
          local.get $arguments local.get $i array.get $JSArgs local.get $at call $fs_temporal_put local.set $at
          local.get $i i32.const 1 i32.add local.set $i
          br $operands
        end end
        local.get $op local.get $at call $fs_temporal_call_stub local.set $code
        call $fs_temporal_io_base i32.const 512 i32.add local.set $results
        local.get $code i32.const 0 i32.lt_s
        if
          local.get $code i32.const -1 i32.eq
          if (result i32) i32.const {range_error} else i32.const {type_error} end
          call $fs_temporal_output_string ref.cast (ref $String) call $create_error throw $JSException
        end
        local.get $code i32.eqz if ref.null any return end
        local.get $code i32.const 1 i32.eq if local.get $results f64.load $fs_temporal_memory call $new_number return end
        local.get $code i32.const 2 i32.eq if call $fs_temporal_output_string return end
        local.get $code i32.const 3 i32.eq if local.get $results f64.load $fs_temporal_memory f64.const 0 f64.ne call $new_boolean return end
        local.get $code i32.const 4 i32.eq if i32.const 2 ref.i31 return end
        local.get $code i32.const 4 i32.shr_u local.set $count
        local.get $code i32.const 15 i32.and i32.const 5 i32.eq
        if
          local.get $results f64.load $fs_temporal_memory i32.trunc_f64_s local.set $kind
          local.get $count array.new_default $TemporalFields local.set $fields
          i32.const 0 local.set $i
          block $done loop $copy
            local.get $i local.get $count i32.ge_s br_if $done
            local.get $fields local.get $i
            local.get $results local.get $i i32.const 1 i32.add i32.const 3 i32.shl i32.add f64.load $fs_temporal_memory
            array.set $TemporalFields
            local.get $i i32.const 1 i32.add local.set $i
            br $copy
          end end
          local.get $kind local.get $fields ref.as_non_null i64.const 0 struct.new $TemporalRecord local.set $record
          local.get $target ref.test (ref $Object)
          if
            local.get $target ref.cast (ref $Object) local.get $record struct.set $Object $value
            local.get $target return
          end
          call $create_object local.set $object
          local.get $object global.get $fs_temporal_prototypes ref.as_non_null local.get $kind array.get $AnyrefArray struct.set $Object $own_prototype
          local.get $object local.get $record struct.set $Object $value
          local.get $object return
        end
        local.get $count call $create_array local.set $array
        i32.const 0 local.set $i
        block $done loop $copy
          local.get $i local.get $count i32.ge_s br_if $done
          local.get $array ref.as_non_null local.get $i
          local.get $results local.get $i i32.const 3 i32.shl i32.add f64.load $fs_temporal_memory call $new_number
          call $fs_create_array_data_property
          local.get $i i32.const 1 i32.add local.set $i
          br $copy
        end end
        local.get $array
        "#
        ),
    );
}

/// The natives on `__es`, and `fs_temporal_setup`, which installs them.
#[cfg(not(offscript_compact))]
fn natives(m: &mut tarnik_ast::WatModule) -> Result<()> {
    let (temporal, _) = m.add_data(utf16("Temporal"));
    let (get_prefix, _) = m.add_data(utf16("get "));
    let define = format!(
        r#"local.get $arguments i32.const 0 call $get_arguments_element local.set $value
        local.get $arguments i32.const 1 call $get_arguments_element ref.cast (ref $Array) local.set $list
        local.get $arguments i32.const 2 call $get_arguments_element call $ToNumber struct.get $Number $value f64.const 0 f64.ne local.set $getter
        block $done loop $next
          local.get $i local.get $list struct.get $Array $length i32.ge_s br_if $done
          local.get $list ref.as_non_null call $fs_array_cells local.get $i array.get $AnyrefArray local.set $name
          local.get $list ref.as_non_null call $fs_array_cells local.get $i i32.const 1 i32.add array.get $AnyrefArray ref.cast (ref $Function) local.set $function
          local.get $name ref.test (ref $StaticString)
          if (result i32) local.get $name ref.cast (ref $StaticString) struct.get $StaticString $offset
          else local.get $name ref.cast (ref $String) call $get_data_offset_str end
          local.set $key
          local.get $function local.get $function struct.get $Function $builtin i32.const 11 i32.or struct.set $Function $builtin
          local.get $getter
          if
            local.get $function i32.const {get_prefix} i32.const 4 call $new_static_string local.get $name call $fs_string_concat struct.set $Function $properties
            local.get $value local.get $key local.get $function ref.null $Function struct.new $AccessorMethod i32.const 12 i32.const 0 struct.new $Property call $set_property
          else
            local.get $function local.get $name struct.set $Function $properties
            local.get $value local.get $key local.get $function i32.const 5 i32.const 0 struct.new $Property call $set_property
          end
          local.get $i i32.const 2 i32.add local.set $i
          br $next
        end end
        ref.null any"#
    );
    let natives: [(&str, &str); 8] = [
        // temporal_define(target, [name, function, ...], getters): built-in
        // methods (writable, configurable), or getters named "get name",
        // without descriptor objects. Functions are fresh, so their names
        // are still lazy.
        ("temporal_define", &define),
        // temporal_date_value(value): a Date's time value, else undefined
        // (Date.prototype.toTemporalInstant; the Date prelude's own natives
        // are gone from __es by then).
        (
            "temporal_date_value",
            r#"local.get $arguments i32.const 0 call $get_arguments_element local.set $value
            local.get $value ref.test (ref $Object)
            if
              local.get $value ref.cast (ref $Object) struct.get $Object $value ref.test (ref $DateRecord)
              if
                local.get $value ref.cast (ref $Object) struct.get $Object $value ref.cast (ref $DateRecord) struct.get $DateRecord $time_value return
              end
            end
            ref.null any"#,
        ),
        // temporal_call(op, ...operands)
        (
            "temporal_call",
            "local.get $arguments i32.const 0 call $get_arguments_element call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s local.get $arguments i32.const 1 ref.null any call $fs_temporal_invoke",
        ),
        // temporal_init(target, op, ...operands): a constructor's result.
        (
            "temporal_init",
            "local.get $arguments i32.const 1 call $get_arguments_element call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s local.get $arguments i32.const 2 local.get $arguments i32.const 0 call $get_arguments_element call $fs_temporal_invoke",
        ),
        // temporal_kind(value): the kind of a Temporal object, else 0.
        (
            "temporal_kind",
            r#"local.get $arguments i32.const 0 call $get_arguments_element local.set $value
            local.get $value ref.test (ref $Object)
            if
              local.get $value ref.cast (ref $Object) struct.get $Object $value ref.test (ref $TemporalRecord)
              if
                local.get $value ref.cast (ref $Object) struct.get $Object $value ref.cast (ref $TemporalRecord) struct.get $TemporalRecord $temporal_kind f64.convert_i32_s call $new_number return
              end
            end
            f64.const 0 call $new_number"#,
        ),
        // temporal_field(object, index): a field of a Temporal object.
        (
            "temporal_field",
            "local.get $arguments i32.const 0 call $get_arguments_element ref.cast (ref $Object) struct.get $Object $value ref.cast (ref $TemporalRecord) struct.get $TemporalRecord $temporal_fields local.get $arguments i32.const 1 call $get_arguments_element call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s array.get $TemporalFields call $new_number",
        ),
        // temporal_register(kind, prototype)
        (
            "temporal_register",
            r#"global.get $fs_temporal_prototypes ref.is_null
            if i32.const 16 array.new_default $AnyrefArray global.set $fs_temporal_prototypes end
            global.get $fs_temporal_prototypes ref.as_non_null
            local.get $arguments i32.const 0 call $get_arguments_element call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s
            local.get $arguments i32.const 1 call $get_arguments_element
            array.set $AnyrefArray ref.null any"#,
        ),
        // temporal_install(namespace): the global Temporal property.
        (
            "temporal_install",
            &format!(
                "global.get $global_this i32.const {temporal} local.get $arguments i32.const 0 call $get_arguments_element i32.const 5 i32.const 0 struct.new $Property call $set_property ref.null any"
            ),
        ),
    ];
    let scope = T::r#ref("$Scope");
    let mut setup = WatFunction::new("fs_temporal_setup");
    setup.add_local_exact("$object", T::Anyref);
    let (es, _) = m.add_data(utf16("__es"));
    setup.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(scope.clone()),
        W::i32_const(es as i32),
        W::call("$get_variable"),
        W::local_set("$object"),
    ]);
    for (native, body) in natives {
        let mut function = WatFunction::new(format!("fs_es_{native}"));
        for (name, ty) in [
            ("$scope", scope.clone()),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            function.add_param(name, &ty);
        }
        function.add_result(T::Anyref);
        function.add_local_exact("$value", T::Anyref);
        function.add_local_exact("$function", T::ref_null("$Function"));
        function.add_local_exact("$list", T::ref_null("$Array"));
        function.add_local_exact("$name", T::Anyref);
        function.add_local_exact("$key", T::I32);
        function.add_local_exact("$i", T::I32);
        function.add_local_exact("$getter", T::I32);
        function.add_instruction(W::Identifier(crate::allocator::flat_body(body)));
        m.add_function(function);
        let (key, _) = m.add_data(utf16(native));
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(scope.clone()),
            W::ref_func(format!("$fs_es_{native}")),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    m.add_function(setup);
    Ok(())
}

// ==== The host's time zones and clock (the `offscript:temporal` imports) ====

/// The system time zone database: TZif files, and the links of its
/// `tzdata.zi` for primary identifiers. Loaded once per process.
struct Database {
    zones: jiff::tz::TimeZoneDatabase,
    /// ASCII-lowercased link name to its target zone.
    links: std::collections::HashMap<String, String>,
}

fn database() -> Option<&'static Database> {
    static DATABASE: std::sync::OnceLock<Option<Database>> = std::sync::OnceLock::new();
    DATABASE
        .get_or_init(|| {
            let directories = std::env::var_os("TZDIR")
                .map(std::path::PathBuf::from)
                .into_iter()
                .chain(["/etc/zoneinfo", "/usr/share/zoneinfo", "/usr/lib/zoneinfo", "/usr/share/lib/zoneinfo"].map(Into::into));
            for directory in directories {
                if !directory.is_dir() {
                    continue;
                }
                let Ok(zones) = jiff::tz::TimeZoneDatabase::from_dir(&directory) else { continue };
                let mut links = std::collections::HashMap::new();
                if let Ok(text) = std::fs::read_to_string(directory.join("tzdata.zi")) {
                    for line in text.lines() {
                        let mut words = line.split_ascii_whitespace();
                        if let (Some("L"), Some(target), Some(link)) = (words.next(), words.next(), words.next()) {
                            links.insert(link.to_ascii_lowercase(), target.to_owned());
                        }
                    }
                }
                return Some(Database { zones, links });
            }
            None
        })
        .as_ref()
}

struct Zone {
    /// The case-normalized identifier.
    name: String,
    /// The id of its primary identifier.
    primary: i32,
    zone: jiff::tz::TimeZone,
}

/// The named zones one store has looked up, by id. Ids are indices, so they
/// stay valid for the store's life; a store keeps at most one entry per
/// distinct zone it named.
#[derive(Default)]
pub(crate) struct Zones {
    zones: Vec<Zone>,
    ids: std::collections::HashMap<String, i32>,
    /// Date's local time zone: the system zone,
    /// read on first use and kept for the store's life, or the zone a
    /// test selected (`local_zone_select`).
    local: Option<jiff::tz::TimeZone>,
    /// The name `local_zone_push` is assembling.
    pending: String,
}

impl Zones {
    /// Date's local zone: TZ or the system's, UTC when there is none.
    fn local(&mut self) -> &jiff::tz::TimeZone {
        self.local.get_or_insert_with(|| jiff::tz::TimeZone::try_system().unwrap_or(jiff::tz::TimeZone::UTC))
    }
}

/// The local zone's offset at `time` (milliseconds since the epoch) and the
/// period [start, end) in which it holds, in milliseconds.
fn local_period(zone: &jiff::tz::TimeZone, time: f64) -> (f64, f64, f64) {
    if !time.is_finite() {
        return (0.0, f64::NEG_INFINITY, f64::INFINITY);
    }
    let seconds = (time / 1000.0).floor() as i64;
    let offset = zone_offset(zone, seconds);
    let end = transition(zone, seconds, true).map_or(f64::INFINITY, |second| second as f64 * 1000.0);
    // The previous change is where this offset began, unless `seconds` is
    // itself a transition (the previous change is then an earlier one):
    // start the period at this second instead.
    let start = match transition(zone, seconds, false) {
        Some(second) if zone_offset(zone, second) == offset => second as f64 * 1000.0,
        Some(_) => seconds as f64 * 1000.0,
        None => f64::NEG_INFINITY,
    };
    (f64::from(offset) * 1000.0, start, end)
}

impl Zones {
    fn get(&mut self, name: &str) -> Option<i32> {
        if name.is_empty()
            || name.len() > 256
            || !name.bytes().all(|byte| byte.is_ascii_graphic())
            || name.starts_with('/')
            || name.contains("..")
        {
            return None;
        }
        let key = name.to_ascii_lowercase();
        if let Some(&id) = self.ids.get(&key) {
            return Some(id);
        }
        let database = database()?;
        let zone = database.zones.get(name).ok()?;
        let normalized = zone.iana_name().unwrap_or(name).to_owned();
        let id = self.zones.len() as i32;
        self.ids.insert(key.clone(), id);
        self.zones.push(Zone { name: normalized, primary: id, zone });
        if let Some(target) = database.links.get(&key) {
            let target = target.clone();
            if !target.eq_ignore_ascii_case(name) {
                if let Some(primary) = self.get(&target) {
                    self.zones[id as usize].primary = primary;
                }
            }
        }
        Some(id)
    }

    fn zone(&self, id: i32) -> Option<&Zone> {
        usize::try_from(id).ok().and_then(|id| self.zones.get(id))
    }
}

/// 400 Gregorian years in seconds: time zone rules repeat with this period.
const CYCLE: i64 = 12_622_780_800;
/// Instants outside these bounds (years -7537 and 8307) are folded into
/// them: before, every zone keeps the offset it has at the lower bound,
/// since no zone has transitions that early; after, the zone's rules repeat
/// every 400 years.
const LOW: i64 = -300_000_000_000;
const HIGH: i64 = 200_000_000_000;

/// The equivalent second within the bounds, and what was subtracted to get
/// there.
fn fold(seconds: i64) -> (i64, i64) {
    if seconds > HIGH {
        let shift = ((seconds - HIGH) / CYCLE + 1) * CYCLE;
        (seconds - shift, shift)
    } else if seconds < LOW {
        (LOW, 0)
    } else {
        (seconds, 0)
    }
}

fn timestamp(seconds: i64) -> jiff::Timestamp {
    jiff::Timestamp::from_second(seconds).unwrap_or(jiff::Timestamp::UNIX_EPOCH)
}

fn zone_offset(zone: &jiff::tz::TimeZone, seconds: i64) -> i32 {
    zone.to_offset(timestamp(fold(seconds).0)).seconds()
}

/// The first offset-changing transition strictly after (`next`) or before
/// `seconds`, within Temporal's range.
fn transition(zone: &jiff::tz::TimeZone, seconds: i64, next: bool) -> Option<i64> {
    const LIMIT: i64 = 8_640_000_000_000;
    let (folded, shift) = fold(seconds);
    if seconds < LOW && !next {
        return None;
    }
    let changes = |at: &jiff::tz::TimeZoneTransition| {
        let second = at.timestamp().as_second();
        zone.to_offset(timestamp(second - 1)) != at.offset()
    };
    let found = if next {
        let start = if seconds < LOW { LOW } else { folded };
        zone.following(timestamp(start))
            .filter(|at| at.timestamp().as_second() > start)
            .find(changes)?
            .timestamp()
            .as_second()
            + shift
    } else {
        zone.preceding(timestamp(folded))
            .filter(|at| at.timestamp().as_second() < folded)
            .find(changes)?
            .timestamp()
            .as_second()
            + shift
    };
    (-LIMIT..=LIMIT).contains(&found).then_some(found)
}

/// The offsets for wall-clock `local` seconds: one or two candidates, or a
/// gap's offsets before and after and its transition.
fn candidates(zone: &jiff::tz::TimeZone, local: i64) -> (i32, [i64; 3]) {
    if local < LOW {
        return (1, [i64::from(zone_offset(zone, LOW)), 0, 0]);
    }
    let (folded, shift) = fold(local);
    let datetime = jiff::tz::Offset::UTC.to_datetime(timestamp(folded));
    match zone.to_ambiguous_timestamp(datetime).offset() {
        jiff::tz::AmbiguousOffset::Unambiguous { offset } => (1, [i64::from(offset.seconds()), 0, 0]),
        jiff::tz::AmbiguousOffset::Fold { before, after } => {
            (2, [i64::from(before.seconds()), i64::from(after.seconds()), 0])
        }
        jiff::tz::AmbiguousOffset::Gap { before, after } => {
            let earliest = folded - i64::from(after.seconds());
            let at = zone
                .following(timestamp(earliest))
                .map(|at| at.timestamp().as_second())
                .find(|&second| second > earliest)
                .unwrap_or(earliest);
            (0, [i64::from(before.seconds()), i64::from(after.seconds()), at + shift])
        }
    }
}

/// Register the `offscript:temporal` imports. Every host that runs
/// Offscript modules needs them: the Test262 executor, `run` and the REPL
/// share this linker.
pub(crate) fn link_host<T: crate::embedding::Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    use wasmtime::{Caller, Memory};
    fn memory<T: crate::embedding::Host>(caller: &mut Caller<'_, T>) -> wasmtime::Result<Memory> {
        caller
            .get_cached_export(export_key!(MEMORY_EXPORT))
            .and_then(|export| export.into_memory())
            .ok_or_else(|| wasmtime::format_err!("missing Temporal engine memory"))
    }
    fn zones<'a, T: crate::embedding::Host>(caller: &'a mut Caller<'_, T>) -> &'a mut Zones {
        caller.data_mut().offscript_mut().temporal()
    }
    fn write_bytes<T: crate::embedding::Host>(caller: &mut Caller<'_, T>, out: i32, capacity: i32, bytes: &[u8]) -> wasmtime::Result<i32> {
        if bytes.len() <= capacity as usize {
            memory(caller)?.write(&mut *caller, out as u32 as usize, bytes)?;
        }
        Ok(bytes.len() as i32)
    }
    fn write_words<T: crate::embedding::Host>(caller: &mut Caller<'_, T>, out: i32, words: &[i64]) -> wasmtime::Result<()> {
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        memory(caller)?.write(&mut *caller, out as u32 as usize, &bytes)?;
        Ok(())
    }
    linker.func_wrap(HOST_MODULE, "tz_get", |mut caller: Caller<'_, T>, name: i32, length: i32| -> wasmtime::Result<i32> {
        caller.data_mut().runtime_charge(0)?;
        let memory = memory(&mut caller)?;
        let mut bytes = vec![0; length.clamp(0, 1024) as usize];
        memory.read(&caller, name as u32 as usize, &mut bytes)?;
        let Ok(name) = String::from_utf8(bytes) else { return Ok(-1) };
        Ok(zones(&mut caller).get(&name).unwrap_or(-1))
    })?;
    linker.func_wrap(HOST_MODULE, "tz_name", |mut caller: Caller<'_, T>, id: i32, out: i32, capacity: i32| -> wasmtime::Result<i32> {
        caller.data_mut().runtime_charge(0)?;
        let Some(name) = zones(&mut caller).zone(id).map(|zone| zone.name.clone()) else { return Ok(-1) };
        write_bytes(&mut caller, out, capacity, name.as_bytes())
    })?;
    linker.func_wrap(HOST_MODULE, "tz_primary", |mut caller: Caller<'_, T>, id: i32| -> wasmtime::Result<i32> {
        caller.data_mut().runtime_charge(0)?;
        Ok(zones(&mut caller).zone(id).map_or(-1, |zone| zone.primary))
    })?;
    linker.func_wrap(HOST_MODULE, "tz_offset", |mut caller: Caller<'_, T>, id: i32, seconds: i64| -> wasmtime::Result<i32> {
        caller.data_mut().runtime_charge(0)?;
        Ok(zones(&mut caller).zone(id).map_or(i32::MIN, |zone| zone_offset(&zone.zone, seconds)))
    })?;
    linker.func_wrap(HOST_MODULE, "tz_candidates", |mut caller: Caller<'_, T>, id: i32, local: i64, out: i32| -> wasmtime::Result<i32> {
        caller.data_mut().runtime_charge(0)?;
        let Some((count, words)) = zones(&mut caller).zone(id).map(|zone| candidates(&zone.zone, local)) else { return Ok(-1) };
        write_words(&mut caller, out, &words)?;
        Ok(count)
    })?;
    linker.func_wrap(HOST_MODULE, "tz_transition", |mut caller: Caller<'_, T>, id: i32, seconds: i64, direction: i32, out: i32| -> wasmtime::Result<i32> {
        caller.data_mut().runtime_charge(0)?;
        let found = zones(&mut caller).zone(id).and_then(|zone| transition(&zone.zone, seconds, direction == 0));
        match found {
            Some(second) => {
                write_words(&mut caller, out, &[second])?;
                Ok(1)
            }
            None => Ok(0),
        }
    })?;
    // Date's local time (docs/date-local-time.md), without memory traffic.
    linker.func_wrap("offscript:js", "local_offset", |mut caller: Caller<'_, T>, time: f64| -> wasmtime::Result<f64> {
        caller.data_mut().runtime_charge(0)?;
        let zones = zones(&mut caller);
        Ok(local_period(zones.local(), time).0)
    })?;
    linker.func_wrap("offscript:js", "local_period_start", |mut caller: Caller<'_, T>, time: f64| -> wasmtime::Result<f64> {
        caller.data_mut().runtime_charge(0)?;
        let zones = zones(&mut caller);
        Ok(local_period(zones.local(), time).1)
    })?;
    linker.func_wrap("offscript:js", "local_period_end", |mut caller: Caller<'_, T>, time: f64| -> wasmtime::Result<f64> {
        caller.data_mut().runtime_charge(0)?;
        let zones = zones(&mut caller);
        Ok(local_period(zones.local(), time).2)
    })?;
    // The zone's abbreviation at `time`, up to seven ASCII bytes packed
    // little-endian with the length in the top byte; 0 when there is none.
    linker.func_wrap("offscript:js", "local_abbreviation", |mut caller: Caller<'_, T>, time: f64| -> wasmtime::Result<i64> {
        caller.data_mut().runtime_charge(0)?;
        let zones = zones(&mut caller);
        let seconds = if time.is_finite() { (time / 1000.0).floor() as i64 } else { 0 };
        let info = zones.local().to_offset_info(timestamp(fold(seconds).0));
        let text = info.abbreviation();
        if text.is_empty() || text.len() > 7 || !text.is_ascii() {
            return Ok(0);
        }
        let mut packed = (text.len() as i64) << 56;
        for (index, byte) in text.bytes().enumerate() {
            packed |= i64::from(byte) << (index * 8);
        }
        Ok(packed)
    })?;
    linker.func_wrap("offscript:js", "local_zone_push", |mut caller: Caller<'_, T>, code: f64| -> wasmtime::Result<f64> {
        caller.data_mut().runtime_charge(0)?;
        let zones = zones(&mut caller);
        if zones.pending.len() < 256 {
            zones.pending.push(char::from_u32(code as u32).unwrap_or('?'));
        }
        Ok(0.0)
    })?;
    linker.func_wrap("offscript:js", "local_zone_select", |mut caller: Caller<'_, T>| -> wasmtime::Result<f64> {
        caller.data_mut().runtime_charge(0)?;
        let zones = zones(&mut caller);
        let name = std::mem::take(&mut zones.pending);
        let zone = if name.eq_ignore_ascii_case("UTC") {
            Some(jiff::tz::TimeZone::UTC)
        } else {
            database().and_then(|database| database.zones.get(&name).ok())
        };
        Ok(match zone {
            Some(zone) => {
                zones.local = Some(zone);
                1.0
            }
            None => 0.0,
        })
    })?;
    linker.func_wrap(HOST_MODULE, "now_ns", |mut caller: Caller<'_, T>| -> wasmtime::Result<i64> {
        caller.data_mut().runtime_charge(0)?;
        Ok(std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos() as i64))
    })?;
    linker.func_wrap(HOST_MODULE, "system_time_zone", |mut caller: Caller<'_, T>, out: i32, capacity: i32| -> wasmtime::Result<i32> {
        caller.data_mut().runtime_charge(0)?;
        // Date's local zone, so that Temporal.Now and Intl's default zone
        // agree with it (including a zone a test selected).
        let name = zones(&mut caller).local().iana_name().map(str::to_owned).unwrap_or_default();
        write_bytes(&mut caller, out, capacity, name.as_bytes())
    })?;
    Ok(())
}
