//! Intl (docs/intl.md): the runtime half and the host imports.
//!
//! A program that can reach Intl (src/feature_use.rs) gets three pieces
//! that no other program carries, so other programs compile to the same
//! bytes as before:
//!
//! - the JavaScript layer, [`SOURCE`] (src/intl.js), lowered as a prelude:
//!   constructors, prototypes, CanonicalizeLocaleList, ResolveLocale and
//!   option reading, in the order the specification observes them;
//! - the natives installed here on the private `__es` object, which marshal
//!   operands into the engine's memory, call it, and turn its results into
//!   values or exceptions;
//! - the engine itself (crates/intl, ICU4X 2.3), linked by
//!   `regex_engine::link` into the placeholder memory and stubs declared
//!   here. Its imports are the `offscript:intl` host functions declared
//!   here, which [`link_host`] implements with crates/intl-host: ICU4X
//!   payloads from the host's compiled data, and the locale services.
use anyhow::{Context, Result};
use jawsm::WasmTranslator;
use std::borrow::Cow;
use tarnik_ast::{Signature, WasmType as T, WatFunction, WatInstruction as W};

/// The JavaScript layer.
pub(crate) const SOURCE: &str = include_str!("intl.js");

static WHOLE_SOURCE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
/// Shared runtimes fetch new constructor bodies on first name access. Whole
/// modules have no dynamic compiler, so carry the same bodies as lazy factories.
pub(crate) fn source(runtime: bool) -> &'static str {
    if runtime {
        return SOURCE;
    }
    WHOLE_SOURCE.get_or_init(|| {
        let mut factories=String::new();
        for part in [include_str!("intl/locale.js"),include_str!("intl/supportedvaluesof.js"),include_str!("intl/displaynames.js"),include_str!("intl/segmenter.js"),include_str!("intl/durationformat.js")] {
            let start=part.find("  function create").expect("Intl factory");
            let end=part.rfind("\nreturn create").expect("Intl factory result");
            factories.push_str(&part[start..end]);
        }
        let marker="  // ==== The Intl object (8) ====";
        let mut result=SOURCE.replacen(marker,&format!("{factories}\n{marker}"),1);
        result=result.replace("  var partFactories;", "  var partFactories=[createLocale,createSupportedValuesOf,createDisplayNames,createSegmenter,createDurationFormat];");
        result
    })
}
pub(crate) fn is_source(source: &str) -> bool {
    source.len() == SOURCE.len() && (source.as_ptr() == SOURCE.as_ptr() || source == SOURCE)
        || WHOLE_SOURCE.get().is_some_and(|whole| {
            source.len() == whole.len() && (source.as_ptr() == whole.as_ptr() || source == whole)
        })
}

/// The private dynamic-compiler kind that compiles `part_source(at)` as a
/// `function (context) { ... }` (src/dynamic.rs). The guest passes only the
/// index; it cannot supply source through this kind.
pub(crate) const PART_KIND: i32 = -4;

/// Read only the requested factory; unused constructor source stays host-held.
pub(crate) fn part_source(index: usize) -> Option<&'static str> {
    [
        include_str!("intl/locale.js"),
        include_str!("intl/supportedvaluesof.js"),
        include_str!("intl/displaynames.js"),
        include_str!("intl/segmenter.js"),
        include_str!("intl/durationformat.js"),
    ]
    .get(index)
    .copied()
}

/// The engine's exports that the runtime calls, with their parameter counts.
const ENGINE_EXPORTS: [(&str, usize); 5] = [
    ("fs_intl_io", 0),
    ("fs_intl_text", 2),
    ("fs_intl_call", 2),
    ("fs_intl_output", 0),
    ("fs_intl_output_length", 0),
];

/// The host functions the engine imports (crates/intl/provider.rs and
/// host.rs), with their parameter and result types.
const HOST_IMPORTS: [(&str, &[T], Option<T>); 4] = [
    ("data_len", &[T::I32, T::I32, T::I32, T::I32], Some(T::I32)),
    ("data_read", &[T::I32], None),
    ("data_checksum", &[T::I32], Some(T::I32)),
    ("locale_op", &[T::I32, T::I32, T::I32, T::I32, T::I32], Some(T::I32)),
];

/// The host import module.
pub(crate) const HOST_MODULE: &str = "offscript:intl";
/// The export through which the host reads and writes the engine's memory.
pub(crate) const MEMORY_EXPORT: &str = "offscript.intl.memory";

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// Add Intl to a module whose program can reach it.
pub(crate) fn install(translator: &mut WasmTranslator) -> Result<()> {
    if !translator.may_use_intl {
        return Ok(());
    }
    let m = &mut translator.module;
    m.add_memory("$fs_intl_memory", 0, None);
    m.add_export(crate::regex_engine::INTL.memory_export, "memory", "$fs_intl_memory");
    m.add_export(MEMORY_EXPORT, "memory", "$fs_intl_memory");
    for (name, params, result) in HOST_IMPORTS {
        m.add_import(
            HOST_MODULE,
            name,
            T::Func {
                name: Some(format!("$fs_intl_host_{name}").into()),
                signature: Box::new(Signature {
                    params: params.iter().cloned().map(|ty| (None, ty)).collect(),
                    result,
                }),
            },
        );
    }
    // The engine's stubs: the linker replaces each body with a call into
    // the engine. An unlinked module reports the bug instead of trapping on
    // the empty placeholder memory.
    let (message_type, _) = m.add_data(utf16("TypeError"));
    let missing = m.add_data(utf16("Intl engine not linked; this is an Offscript bug"));
    crate::ecmascript::raw(
        m,
        "fs_intl_engine_missing",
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
            "call $fs_intl_engine_missing i32.const 0",
        );
        m.add_export(format!("{}{name}", crate::regex_engine::INTL.function_prefix), "func", format!("${name}_stub"));
    }
    // An Intl object's internal slots: its kind and the array that holds
    // them, in the object's value field. The i64 brands keep the shape
    // distinct from every other struct (Wasm GC types are structural).
    m.add_type(
        "$IntlState",
        T::Struct(vec![
            tarnik_ast::StructField { name: Some("$intl_brand".into()), ty: T::I64, mutable: false },
            tarnik_ast::StructField { name: Some("$intl_kind".into()), ty: T::I32, mutable: false },
            tarnik_ast::StructField { name: Some("$intl_slots".into()), ty: T::Anyref, mutable: false },
            tarnik_ast::StructField { name: Some("$intl_brand2".into()), ty: T::I64, mutable: false },
        ]),
    );
    for (name, ty, init) in [("$fs_intl_base", T::I32, W::i32_const(-1)), ("$fs_intl_slot", T::I32, W::i32_const(0))] {
        m.globals.insert(name.into(), tarnik_ast::Global { name: name.into(), ty, init: vec![init], mutable: true });
    }
    helpers(m);
    natives(m)?;
    m.get_function_mut("install_globals")
        .context("Intl initialization")?
        .add_instruction(W::call("$fs_intl_setup"));
    Ok(())
}

/// Marshalling between values and the engine's memory.
fn helpers(m: &mut tarnik_ast::WatModule) {
    use crate::ecmascript::raw;
    let (range_error, _) = m.add_data(utf16("RangeError"));
    let (type_error, _) = m.add_data(utf16("TypeError"));
    // The I/O area's address, fetched once.
    raw(
        m,
        "fs_intl_io_base",
        &[],
        Some(T::I32),
        &[],
        "global.get $fs_intl_base i32.const 0 i32.lt_s if call $fs_intl_io_stub global.set $fs_intl_base end global.get $fs_intl_base",
    );
    // Copy `length` UTF-16 units of a string into the engine's memory.
    raw(
        m,
        "fs_intl_write_units",
        &[
            ("$text", T::Anyref),
            ("$pointer", T::I32),
            ("$length", T::I32),
        ],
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
            i32.store16 $fs_intl_memory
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
            i32.store16 $fs_intl_memory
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
          i32.store16 $fs_intl_memory
          local.get $i i32.const 1 i32.add local.set $i
          br $copy
        end end
        "#,
    );
    // Write one operand at slot `at`: numbers as themselves, strings as the
    // text slot they were copied to, booleans as 0 or 1, anything else
    // (undefined, null) as NaN.
    raw(
        m,
        "fs_intl_put",
        &[("$value", T::Anyref), ("$at", T::I32)],
        None,
        &[
            ("$base", T::I32),
            ("$length", T::I32),
            ("$pointer", T::I32),
            ("$small", T::I32),
        ],
        r#"
        call $fs_intl_io_base local.get $at i32.const 3 i32.shl i32.add local.set $base
        local.get $value ref.test (ref $Number)
        if
          local.get $base local.get $value ref.cast (ref $Number) struct.get $Number $value f64.store $fs_intl_memory
          return
        end
        local.get $value ref.test (ref $StaticString) local.get $value ref.test (ref $String) i32.or
        if
          local.get $value call $fs_regex_string_length local.set $length
          global.get $fs_intl_slot local.get $length call $fs_intl_text_stub local.set $pointer
          local.get $value local.get $pointer local.get $length call $fs_intl_write_units
          local.get $base global.get $fs_intl_slot f64.convert_i32_s f64.store $fs_intl_memory
          global.get $fs_intl_slot i32.const 1 i32.add global.set $fs_intl_slot
          return
        end
        local.get $value ref.test (ref i31)
        if
          local.get $value ref.cast (ref i31) i31.get_u local.set $small
          local.get $small i32.const 2 i32.lt_u
          if
            local.get $base local.get $small f64.convert_i32_u f64.store $fs_intl_memory
            return
          end
        end
        local.get $base f64.const nan f64.store $fs_intl_memory
        "#,
    );
    // The engine's output text as a string.
    raw(
        m,
        "fs_intl_output_string",
        &[],
        Some(T::Anyref),
        &[
            ("$pointer", T::I32),
            ("$length", T::I32),
            ("$bits", T::I32),
            ("$i", T::I32),
            ("$data", T::Anyref),
        ],
        r#"
        call $fs_intl_output_stub local.set $pointer
        call $fs_intl_output_length_stub local.set $length
        block $done loop $scan
          local.get $i local.get $length i32.ge_s br_if $done
          local.get $bits local.get $pointer local.get $i i32.const 1 i32.shl i32.add i32.load16_u $fs_intl_memory i32.or local.set $bits
          local.get $i i32.const 1 i32.add local.set $i
          br $scan
        end end
        local.get $length local.get $bits i32.const 256 i32.ge_u call $fs_string_alloc local.set $data
        i32.const 0 local.set $i
        block $done loop $copy
          local.get $i local.get $length i32.ge_s br_if $done
          local.get $data local.get $i local.get $pointer local.get $i i32.const 1 i32.shl i32.add i32.load16_u $fs_intl_memory call $fs_units_set
          local.get $i i32.const 1 i32.add local.set $i
          br $copy
        end end
        local.get $data local.get $length local.get $bits i32.const 128 i32.lt_u call $fs_string_wrap
        "#,
    );
    // Call operation `op` with the operands `arguments[first..]` and return
    // its result.
    raw(
        m,
        "fs_intl_invoke",
        &[
            ("$op", T::I32),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$first", T::I32),
        ],
        Some(T::Anyref),
        &[
            ("$at", T::I32),
            ("$i", T::I32),
            ("$code", T::I32),
            ("$results", T::I32),
        ],
        &format!(
            r#"
        i32.const 0 global.set $fs_intl_slot
        local.get $first local.set $i
        block $done loop $operands
          local.get $i local.get $arguments array.len i32.ge_s br_if $done
          local.get $arguments local.get $i array.get $JSArgs local.get $at call $fs_intl_put
          local.get $at i32.const 1 i32.add local.set $at
          local.get $i i32.const 1 i32.add local.set $i
          br $operands
        end end
        local.get $op local.get $at call $fs_intl_call_stub local.set $code
        call $fs_intl_io_base i32.const 512 i32.add local.set $results
        local.get $code i32.const 0 i32.lt_s
        if
          local.get $code i32.const -1 i32.eq
          if (result i32) i32.const {range_error} else i32.const {type_error} end
          call $fs_intl_output_string ref.cast (ref $String) call $create_error throw $JSException
        end
        local.get $code i32.eqz if ref.null any return end
        local.get $code i32.const 1 i32.eq if local.get $results f64.load $fs_intl_memory call $new_number return end
        local.get $code i32.const 2 i32.eq if call $fs_intl_output_string return end
        local.get $results f64.load $fs_intl_memory f64.const 0 f64.ne call $new_boolean
        "#
        ),
    );
    // Canonicalization, default locale and lookup need only host services.
    // Avoid loading the formatter engine for supportedLocalesOf and tag probes.
    // Rust's wasm ABI reserves bytes 0..1024 below its first data segment;
    // both buffers are transient and disjoint from the engine's allocations.
    let (invalid, invalid_bytes) = m.add_data(utf16("Incorrect locale information provided"));
    let fallback =
        "local.get $op local.get $arguments local.get $first call $fs_intl_invoke return";
    raw(
        m,
        "fs_intl_locale_early",
        &[
            ("$op", T::I32),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$first", T::I32),
        ],
        Some(T::Anyref),
        &[
            ("$text", T::Anyref),
            ("$length", T::I32),
            ("$at", T::I32),
            ("$unit", T::I32),
            ("$out", T::ref_null("$StringBytes")),
        ],
        &format!(
            r#"
            local.get $op i32.const 2 i32.ne
            if
                local.get $arguments local.get $first call $get_arguments_element local.set $text
                local.get $text ref.test (ref $String) local.get $text ref.test (ref $StaticString) i32.or i32.eqz
                if {fallback} end
                local.get $text call $fs_regex_string_length local.tee $length i32.const 480 i32.gt_u
                if {fallback} end
            end
            memory.size $fs_intl_memory i32.eqz
            if i32.const 1 memory.grow $fs_intl_memory i32.const -1 i32.eq if {fallback} end end
            block $input_done loop $input
                local.get $at local.get $length i32.ge_u br_if $input_done
                local.get $text local.get $at call $fs_regex_string_code local.tee $unit i32.const 127 i32.gt_u
                if {fallback} end
                local.get $at local.get $unit i32.store8 $fs_intl_memory
                local.get $at i32.const 1 i32.add local.set $at br $input
            end end
            local.get $op i32.const 1 i32.sub i32.const 0 local.get $length i32.const 512 i32.const 512 call $fs_intl_host_locale_op local.set $length
            local.get $length i32.const 0 i32.lt_s
            if
                local.get $op i32.const 1 i32.eq
                if i32.const {range_error} i32.const {invalid} i32.const {} call $new_static_string call $ToString call $create_error throw $JSException end
                ref.null any return
            end
            local.get $length i32.const 512 i32.gt_u if {fallback} end
            local.get $length array.new_default $StringBytes local.set $out
            i32.const 0 local.set $at
            block $output_done loop $output
                local.get $at local.get $length i32.ge_u br_if $output_done
                local.get $out ref.as_non_null local.get $at local.get $at i32.load8_u $fs_intl_memory offset=512 array.set $StringBytes
                local.get $at i32.const 1 i32.add local.set $at br $output
            end end
            local.get $out ref.as_non_null call $create_string_from_array
        "#,
            invalid_bytes / 2
        ),
    );
}

/// The natives on `__es`, and `fs_intl_setup`, which installs them.
fn natives(m: &mut tarnik_ast::WatModule) -> Result<()> {
    let (intl, _) = m.add_data(utf16("Intl"));
    let (name, _) = m.add_data(utf16("name"));
    let (length_key, _) = m.add_data(utf16("length"));
    let (prototype_key, _) = m.add_data(utf16("prototype"));
    let (constructor_key, _) = m.add_data(utf16("constructor"));
    // These natives are the Intl prelude's private capabilities. Wrong
    // operand types throw a catchable TypeError instead of failing a cast,
    // and intl_install removes all five from __es once the prelude holds them.
    let bad = {
        let (kind, _) = m.add_data(utf16("TypeError"));
        let message = "Invalid Intl internal operation";
        let (text, _) = m.add_data(utf16(message));
        format!("i32.const {kind} i32.const {text} i32.const {} call $new_static_string call $ToString call $create_error throw $JSException", message.len())
    };
    let (es, _) = m.add_data(utf16("__es"));
    let mut lazy_properties = String::from(
        "ref.null $Scope call $new_scope local.set $bound_scope local.get $bound_scope ref.as_non_null local.get $arguments i32.const 2 call $get_arguments_element array.new_fixed $EntriesArray 1 struct.set $Scope $entries\n",
    );
    for (index, part) in [
        "Locale",
        "supportedValuesOf",
        "DisplayNames",
        "Segmenter",
        "DurationFormat",
    ]
    .iter()
    .enumerate()
    {
        let (offset, length) = m.add_data(utf16(part));
        let length = length / 2;
        let getter = format!("fs_intl_lazy_{index}");
        crate::ecmascript::raw(
            m,
            &getter,
            &[
                ("$scope", T::r#ref("$Scope")),
                ("$this", T::Anyref),
                ("$arguments", T::r#ref("$JSArgs")),
                ("$meta", T::Anyref),
            ],
            Some(T::Anyref),
            &[],
            &format!(
                "local.get $scope struct.get $Scope $entries i32.const 0 array.get $EntriesArray ref.cast (ref $Function) ref.null any i32.const {offset} i32.const {length} call $new_static_string f64.const {index} call $new_number call $create_arguments_2 ref.null any call $call_function"
            ),
        );
        lazy_properties.push_str(&format!(r#"
        local.get $bound_scope ref.as_non_null ref.func ${getter} ref.null any call $new_function local.set $function
        local.get $function ref.as_non_null i32.const 11 struct.set $Function $builtin
        local.get $value ref.cast (ref $Object) i32.const {offset}
        local.get $function ref.as_non_null ref.null $Function struct.new $AccessorMethod
        i32.const 76 i32.const 0 struct.new $Property call $set_property
        "#));
    }
    let initializer = format!(
        r#"local.get $arguments i32.const 1 call $get_arguments_element call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s local.set $kind
            local.get $kind i32.const -3 i32.eq if global.get $global_iterator_prototype return end
            local.get $kind i32.const -6 i32.eq
            if
              local.get $arguments i32.const 2 call $get_arguments_element call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s
              call $fs_intl_part return
            end
            local.get $arguments i32.const 0 call $get_arguments_element local.set $value
            local.get $kind i32.const -4 i32.eq
            if (result i32)
              local.get $value ref.test (ref $Function)
              local.get $arguments i32.const 2 call $get_arguments_element ref.test (ref $Object) i32.and
            else
              local.get $kind i32.const -5 i32.eq
              if (result i32) local.get $value ref.test (ref $Array) else local.get $value ref.test (ref $Object) end
            end
            i32.eqz if {bad} end
            local.get $kind i32.const -5 i32.eq
            if
              local.get $value ref.cast (ref $Array) struct.get $Array $length local.set $count
              local.get $value ref.cast (ref $Array) call $fs_array_cells local.set $cells
              local.get $count call $create_array local.set $array
              local.get $value ref.cast (ref $Array) struct.get $Array $properties ref.is_null
              if
                local.get $array ref.as_non_null call $fs_array_cells i32.const 0
                local.get $cells ref.as_non_null i32.const 0 local.get $count array.copy $AnyrefArray $AnyrefArray
              else
                local.get $array ref.as_non_null call $fs_array_cells local.set $target_cells
                i32.const 0 local.set $index
                block $copied loop $copy
                  local.get $index local.get $count i32.ge_u br_if $copied
                  local.get $target_cells ref.as_non_null local.get $index
                  local.get $value ref.cast (ref $Array) local.get $index call $get_array_element array.set $AnyrefArray
                  local.get $index i32.const 1 i32.add local.set $index br $copy
                end end
              end
              local.get $array return
            end
            local.get $kind i32.const -4 i32.eq
            if
              local.get $value i32.const {length_key} local.get $arguments i32.const 4 call $get_arguments_element i32.const 4 i32.const 0 struct.new $Property call $set_property
              local.get $value i32.const {prototype_key} local.get $arguments i32.const 2 call $get_arguments_element i32.const 0 i32.const 0 struct.new $Property call $set_property
              local.get $arguments i32.const 2 call $get_arguments_element i32.const {constructor_key} local.get $value i32.const 5 i32.const 0 struct.new $Property call $set_property
              local.get $arguments i32.const 2 call $get_arguments_element global.get $symbol_to_string_tag ref.as_non_null local.get $arguments i32.const 3 call $get_arguments_element i32.const 4 i32.const 0 struct.new $Property call $set_property_sym
              ref.null any return
            end
            local.get $kind i32.const -1 i32.eq
            if
              {lazy_properties}
              ref.null any return
            end
            local.get $kind i32.const -2 i32.eq
            if
              local.get $value local.get $arguments i32.const 2 call $get_arguments_element call $ToString ref.cast (ref $String) call $get_data_offset_str
              local.get $arguments i32.const 3 call $get_arguments_element
              i32.const 5 i32.const 0 struct.new $Property call $set_property
              global.get $fs_global_read_epoch i32.const 1 i32.add global.set $fs_global_read_epoch
              ref.null any return
            end
            local.get $value ref.cast (ref $Object)
            i64.const 0 local.get $kind
            local.get $arguments i32.const 2 call $get_arguments_element i64.const 0
            struct.new $IntlState struct.set $Object $value local.get $value"#
    );
    // intl_init(_, -6, index): the shared runtime's factory for a lazy Intl
    // constructor, compiled from host-held source. dynamic::install replaces
    // this body in runtimes with a compiler; whole modules carry the factories
    // statically and never reach it.
    crate::ecmascript::raw(m, "fs_intl_part", &[("$index", T::I32)], Some(T::Anyref), &[], "ref.null any");
    let mut hidden = String::new();
    for native in ["intl_init", "intl_slots", "intl_call", "intl_install", "intl_builtin"] {
        let (key, _) = m.add_data(utf16(native));
        hidden.push_str(&format!(" local.get $value i32.const {key} call $delete_property"));
    }
    let natives: [(&str, &str); 5] = [
        // intl_init(object, kind, slots): give a new object its slots.
        ("intl_init", &initializer),
        // intl_slots(value, kind): the slots of an Intl object of `kind`,
        // else undefined.
        (
            "intl_slots",
            r#"local.get $arguments i32.const 0 call $get_arguments_element local.set $value
            local.get $value ref.test (ref $Object)
            if
              local.get $value ref.cast (ref $Object) struct.get $Object $value ref.test (ref $IntlState)
              if
                local.get $value ref.cast (ref $Object) struct.get $Object $value ref.cast (ref $IntlState) struct.get $IntlState $intl_kind
                local.get $arguments i32.const 1 call $get_arguments_element call $ToNumber struct.get $Number $value i32.trunc_sat_f64_s
                i32.eq
                if
                  local.get $value ref.cast (ref $Object) struct.get $Object $value ref.cast (ref $IntlState) struct.get $IntlState $intl_slots return
                end
              end
            end
            ref.null any"#,
        ),
        // intl_call(op, ...operands)
        (
            "intl_call",
            &format!("local.get $arguments i32.const 0 call $get_arguments_element local.tee $value ref.test (ref $Number) i32.eqz if {bad} end local.get $value ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s local.set $op local.get $op i32.const 1 i32.sub i32.const 3 i32.lt_u if local.get $op local.get $arguments i32.const 1 call $fs_intl_locale_early return end local.get $op local.get $arguments i32.const 1 call $fs_intl_invoke"),
        ),
        // intl_install(namespace): the global Intl property.
        (
            "intl_install",
            &format!(
                "global.get $global_this i32.const {intl} local.get $arguments i32.const 0 call $get_arguments_element i32.const 5 i32.const 0 struct.new $Property call $set_property
                 global.get $global_scope ref.cast (ref $Scope) i32.const {es} call $get_variable local.set $value
                 {hidden} ref.null any"
            ),
        ),
        // intl_builtin(function, name): a built-in method, without
        // [[Construct]] or a prototype, named `name` unless that is undefined.
        (
            "intl_builtin",
            &format!(
                r#"local.get $arguments i32.const 0 call $get_arguments_element local.tee $value ref.test (ref $Function) i32.eqz if {bad} end
            local.get $value ref.cast (ref $Function) local.set $function
            local.get $function local.get $function struct.get $Function $builtin i32.const 11 i32.or struct.set $Function $builtin
            local.get $function struct.get $Function $strict i32.const 16 i32.and
            if local.get $function ref.as_non_null local.get $function struct.get $Function $source i32.load offset=12 call $fs_function_with_length drop end
            local.get $function local.get $function struct.get $Function $strict i32.const -17 i32.and struct.set $Function $strict
            local.get $arguments i32.const 1 call $get_arguments_element local.set $value
            local.get $value ref.is_null i32.eqz
            if
              local.get $function struct.get $Function $properties ref.test (ref $PropertyMap)
              if
                local.get $function i32.const {name} local.get $value i32.const 4 i32.const 0 struct.new $Property call $set_property
              else
                local.get $function local.get $value struct.set $Function $properties
              end
            end
            local.get $arguments i32.const 2 call $get_arguments_element ref.is_null i32.eqz
            if local.get $function local.get $function struct.get $Function $builtin i32.const -3 i32.and struct.set $Function $builtin end
            local.get $function"#
            ),
        ),
    ];
    let scope = T::r#ref("$Scope");
    let mut setup = WatFunction::new("fs_intl_setup");
    setup.add_local_exact("$object", T::Anyref);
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
        if native == "intl_init" {
            function.add_local_exact("$property", T::Anyref);
            function.add_local_exact("$kind", T::I32);
            function.add_local_exact("$count",T::I32);
            function.add_local_exact("$array",T::ref_null("$Array"));
            function.add_local_exact("$cells",T::ref_null("$AnyrefArray"));
            function.add_local_exact("$target_cells",T::ref_null("$AnyrefArray"));
            function.add_local_exact("$index",T::I32);
        }
        if native == "intl_call" {
            function.add_local_exact("$op", T::I32);
        }
        if native == "intl_init" {
            function.add_local_exact("$bound_scope", T::ref_null("$Scope"));
        }
        function.add_local_exact("$function", T::ref_null("$Function"));
        let mut rest = body;
        while let Some(start) = rest.find("ref.func $") {
            function.add_instruction(W::Identifier(crate::allocator::flat_body(&rest[..start])));
            // ref.func and its name are separate words.
            let name_start = start + "ref.func ".len();
            let name_end = rest[name_start..]
                .find(' ')
                .map_or(rest.len(), |end| name_start + end);
            function.add_instruction(W::ref_func(&rest[name_start..name_end]));
            rest = &rest[name_end..];
        }
        function.add_instruction(W::Identifier(crate::allocator::flat_body(rest)));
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

// ==== The host's data and locale services (the `offscript:intl` imports) ====

use crate::host::Host;
use wasmtime::{Caller, Memory};

/// Register the `offscript:intl` imports. Every host that runs compiled
/// programs links them; a program without Intl imports none of them.
pub(crate) fn link_host<T: crate::embedding::Host>(linker: &mut wasmtime::Linker<T>) -> wasmtime::Result<()> {
    fn memory<T: crate::embedding::Host>(caller: &mut Caller<'_, T>) -> wasmtime::Result<Memory> {
        caller
            .get_cached_export(export_key!(MEMORY_EXPORT))
            .and_then(|export| export.into_memory())
            .ok_or_else(|| wasmtime::format_err!("missing Intl engine memory"))
    }
    fn read_string<'a, T: crate::embedding::Host>(
        caller: &'a mut Caller<'_, T>, memory: Memory, pointer: i32, length: i32,
    ) -> wasmtime::Result<Cow<'a, str>> {
        let length = usize::try_from(length).map_err(wasmtime::Error::msg)?;
        let start = pointer as u32 as usize;
        let end = start.checked_add(length)
            .filter(|&end| length <= 65536 && end <= memory.data_size(&*caller))
            .ok_or_else(|| wasmtime::format_err!("Intl input exceeds bounds"))?;
        caller.data_mut().runtime_charge(length)?;
        Ok(String::from_utf8_lossy(&memory.data(&*caller)[start..end]))
    }
    linker.func_wrap(
        HOST_MODULE,
        "data_len",
        |mut caller: Caller<'_, T>, marker: i32, id: i32, length: i32, flags: i32| -> wasmtime::Result<i32> {
            let memory = memory(&mut caller)?;
            let id = read_string(&mut caller, memory, id, length)?;
            Ok(match offscript_intl_host::serve(marker as u32, &id, flags & 1 != 0) {
                Ok(payload) => {
                    let length = payload.bytes.len() as i32;
                    caller.data_mut().offscript_mut().intl_payload = Some(payload);
                    length
                }
                Err(code) => {
                    caller.data_mut().offscript_mut().intl_payload = None;
                    code
                }
            })
        },
    )?;
    linker.func_wrap(HOST_MODULE, "data_read", |mut caller: Caller<'_, T>, out: i32| -> wasmtime::Result<()> {
        let memory = memory(&mut caller)?;
        if let Some(payload) = caller.data().offscript().intl_payload.clone() {
            memory.write(&mut caller, out as u32 as usize, &payload.bytes)?;
        }
        Ok(())
    })?;
    linker.func_wrap(HOST_MODULE, "data_checksum", |mut caller: Caller<'_, T>, out: i32| -> wasmtime::Result<i32> {
        let memory = memory(&mut caller)?;
        let Some(checksum) = caller.data_mut().offscript_mut().intl_payload.take().and_then(|payload| payload.checksum) else {
            return Ok(0);
        };
        memory.write(&mut caller, out as u32 as usize, &checksum.to_le_bytes())?;
        Ok(1)
    })?;
    linker.func_wrap(
        HOST_MODULE,
        "locale_op",
        |mut caller: Caller<'_, T>, op: i32, input: i32, length: i32, out: i32, capacity: i32| -> wasmtime::Result<i32> {
            let memory = memory(&mut caller)?;
            let input = read_string(&mut caller, memory, input, length)?;
            // Op 12 once returned a lazy constructor's source to the guest.
            // The host now compiles that source itself (PART_KIND), so no
            // guest call can read it.
            let result = {
                let result = match op {
                    0 => offscript_intl_host::canonicalize(&input),
                    1 => Some(offscript_intl_host::default_locale().to_string()),
                    2 => offscript_intl_host::best_available(&input),
                    3 => offscript_intl_host::maximize(&input),
                    4 => offscript_intl_host::minimize(&input),
                    5 => offscript_intl_host::time_zone(&input),
                    6 => input.split_once('\x1e').and_then(|(name, epoch)| {
                        let offset = offscript_intl_host::time_zone_offset(name, epoch.parse().ok()?)?;
                        Some(offset.to_string())
                    }),
                    7 => offscript_intl_host::collations(&input),
                    8 => offscript_intl_host::region_time_zones(&input),
                    9 => offscript_intl_host::text_direction(&input),
                    10 => offscript_intl_host::supported_values(&input),
                    11 => Some(offscript_intl_host::segmenter_dictionaries().to_string()),
                    _ => None,
                };
                result
            };
            let Some(result) = result else { return Ok(-1) };
            if result.len() <= capacity.max(0) as usize {
                memory.write(&mut caller, out as u32 as usize, result.as_bytes())?;
            }
            Ok(result.len() as i32)
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    /// The direct host tag path borrows only the Rust ABI's null page.
    #[test]
    fn formatter_data_leaves_early_locale_buffers_reserved() {
        for payload in wasmparser::Parser::new(0).parse_all(include_bytes!("intl.wasm")) {
            if let wasmparser::Payload::DataSection(data) = payload.unwrap() {
                for segment in data {
                    if let wasmparser::DataKind::Active { offset_expr, .. } = segment.unwrap().kind
                    {
                        let op = offset_expr.get_operators_reader().read().unwrap();
                        let wasmparser::Operator::I32Const { value } = op else {
                            panic!("Intl data needs a constant offset")
                        };
                        assert!(
                            value as u32 >= 1024,
                            "Intl data overlaps the direct locale buffers"
                        );
                    }
                }
            }
        }
    }
}
