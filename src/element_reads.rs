//! Element reads whose value feeds arithmetic (docs/typedarray-storage.md).
//!
//! The numeric-locals pass replaces such a read's call with a split producer
//! returning the `Repr::Element` pair of src/addition_pairs.rs: `(number,
//! null)` for a Number, `(0, other)` otherwise. A typed-array element of a
//! non-BigInt kind is read without a box; every other read runs the original
//! runtime function, once, at the read's position, and only the box of a
//! Number result is dropped. Pair helpers materialize the value on slow paths.
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W};

/// The split producer for a read through `original`: `$fs_get_numeric_index`
/// (the key is a proven Number, an f64) or `$get_property_or_array_value`.
pub(crate) fn split_name(original: &str) -> Option<&'static str> {
    match original {
        "$fs_call_scalar" => Some(crate::numeric_returns::CALL),
        "$fs_get_numeric_index" => Some("$fs_element_split_index"),
        "$get_property_or_array_value" => Some("$fs_element_split_key"),
        // `o.name`: the site pass gives it a cell (`PROPERTY_SPLIT_AT`).
        "$fs_read_named_property" => Some(PROPERTY_SPLIT),
        // A call-site intrinsic's split variant (src/intrinsics.rs).
        _ => jawsm::intrinsics::split_name(original),
    }
}

/// An element read immediately coerced by `| 0`. The fallback preserves the
/// original bitwise operation, including ToNumeric and mixed-BigInt errors.
pub(crate) fn int32_name(original: &str) -> Option<&'static str> {
    match original {
        "$fs_get_numeric_index" => Some("$fs_element_int32_index"),
        "$get_property_or_array_value" => Some("$fs_element_int32_key"),
        _ => None,
    }
}

/// FS_ARRAY_HOLE in vendor/jawsm/src/wasm.rs: the bits of a numeric Array's hole.
const ARRAY_HOLE: i64 = 0x7FF4_0000_0000_0001;

/// The split producer of a named property read (`o.name` feeding an
/// operator). Without read sites it runs the general read; the site pass
/// renames its calls to [`PROPERTY_SPLIT_AT`] and gives each a cell.
pub(crate) const PROPERTY_SPLIT: &str = "$fs_property_split";
/// [`PROPERTY_SPLIT`] with a read site (`fs_read_named_property_at`).
pub(crate) const PROPERTY_SPLIT_AT: &str = "$fs_property_split_at";

/// The Number or the `(0, other)` half of a read's value on the stack, with
/// `fs_element_other` inline: undefined travels as its marker. (No `;;`
/// comments in this text: `flat_body` joins it into long lines.)
fn split_value() -> &'static str {
    "local.set $value
     block $boxed (result (ref $Number))
       local.get $value
       br_on_cast $boxed anyref (ref $Number)
       drop
       f64.const 0
       i32.const 7300731 ref.i31 local.get $value local.get $value ref.is_null
       select (result anyref)
       return
     end
     struct.get $Number $value ref.null any"
}

/// [`PROPERTY_SPLIT_AT`]: the own data slot the site recorded for the
/// receiver's shape, as `fs_read_named_property_at` reads it (an Object
/// without an internal value, a compact map whose shape id the cell holds),
/// with a Number's value taken out of its box; everything else runs
/// `fs_read_named_property_at` with the same cell.
pub(crate) fn property_split_at() -> WatFunction {
    let mut function = WatFunction::new(PROPERTY_SPLIT_AT.trim_start_matches('$'));
    function.add_param("$target", &T::Anyref);
    function.add_param("$name", &T::I32);
    function.add_param("$site", &T::I32);
    function.results = vec![T::F64, T::Anyref];
    function.add_local_exact("$object", T::r#ref("$Object"));
    function.add_local_exact("$value", T::Anyref);
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "block $miss
           block $object_case (result (ref $Object))
             local.get $target
             br_on_cast $object_case anyref (ref $Object)
             drop br $miss
           end
           local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $miss
           local.get $object struct.get $PropertyMap $shape br_on_null $miss
           struct.get $PropertyShape $id i32.const 1 i32.add
           local.get $site i32.load offset=24 i32.ne br_if $miss
           local.get $object struct.get $PropertyMap $values
           local.get $site i32.load offset=28 array.get $PropertyValuesArray
           {value} return
         end
         local.get $target local.get $name local.get $site call $fs_read_named_property_at
         {value}",
        value = split_value()
    ))));
    function
}

fn property_split() -> WatFunction {
    let mut function = WatFunction::new(PROPERTY_SPLIT.trim_start_matches('$'));
    function.add_param("$target", &T::Anyref);
    function.add_param("$name", &T::I32);
    function.results = vec![T::F64, T::Anyref];
    function.add_local_exact("$value", T::Anyref);
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "local.get $target local.get $name call $fs_read_named_property {}",
        split_value()
    ))));
    function
}

pub(crate) fn function(name: &str) -> WatFunction {
    if name == PROPERTY_SPLIT {
        return property_split();
    }
    let int32 = matches!(name, "$fs_element_int32_index" | "$fs_element_int32_key");
    let index = matches!(name, "$fs_element_split_index" | "$fs_element_int32_index");
    let mut function = WatFunction::new(name.trim_start_matches('$'));
    function.add_param("$target", &T::Anyref);
    function.add_param("$key", &if index { T::F64 } else { T::Anyref });
    function.results = if int32 { vec![T::F64] } else { vec![T::F64, T::Anyref] };
    function.add_local_exact("$index", T::F64);
    function.add_local_exact("$number", T::F64);
    function.add_local_exact("$i", T::I32);
    function.add_local_exact("$flags", T::I32);
    function.add_local_exact("$length", T::I32);
    function.add_local_exact("$base", T::I32);
    function.add_local_exact("$word", T::I32);
    function.add_local_exact("$value", T::Anyref);
    function.add_local_exact("$array", T::r#ref("$Array"));
    function.add_local_exact("$view", T::r#ref("$Uint8ArrayRecord"));
    // Cast branches keep the successful reference on the stack. In particular,
    // a typed read does not repeat Object/record tests in an intermediary helper.
    // Array lengths fit in signed i32: the unsigned bound rejects negative and
    // saturated indices, and the round-trip rejects NaN/fractions (accepting -0).
    // Large fixed linear views avoid a second helper frame. The size guard
    // leaves small GC-backed views on the compact shared path. Successful
    // floating loads return a numeric pair even for NaN; no box is needed.
    let key = if index {
        "local.get $key local.set $index"
    } else {
        "block $number_key (result (ref $Number))
           local.get $key br_on_cast $number_key anyref (ref $Number)
           drop br $miss
         end
         struct.get $Number $value local.set $index"
    };
    let finish = if int32 {
        "call $fs_number_to_int32 f64.convert_i32_s return"
    } else {
        "ref.null any return"
    };
    let linear = if int32 {
        crate::linear_buffers::int32_body()
    } else {
        "block $general_load
             local.get $view struct.get $Uint8ArrayRecord $byte_length local.tee $length
             global.get $fs_linear_threshold i32.lt_u br_if $general_load
             local.get $flags i32.const 17 i32.and br_if $general_load
             local.get $index i32.trunc_sat_f64_s local.tee $i
             f64.convert_i32_s local.get $index f64.ne br_if $general_load
             block $buffer_case (result (ref $ArrayBufferRecord))
               local.get $view struct.get $Uint8ArrayRecord $buffer struct.get $Object $value
               br_on_cast $buffer_case anyref (ref $ArrayBufferRecord)
               drop br $general_load
             end
             struct.get $ArrayBufferRecord $storage
             block $linear_case (param anyref) (result (ref $LinearBytes))
               br_on_cast $linear_case anyref (ref $LinearBytes)
               drop br $general_load
             end
             struct.get $LinearBytes $address
             local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.add local.set $base
             local.get $flags i32.const 2032 i32.and i32.eqz
             if
               local.get $i local.get $length i32.ge_u br_if $general_load
               local.get $base local.get $i i32.add local.set $base
               local.get $flags i32.const 2 i32.and
               if local.get $base i32.load8_s f64.convert_i32_s ref.null any return end
               local.get $base i32.load8_u f64.convert_i32_u ref.null any return
             end
             local.get $flags i32.const 96 i32.and
             if
               local.get $i local.get $length i32.const 2 i32.shr_u i32.ge_u br_if $general_load
               local.get $base local.get $i i32.const 2 i32.shl i32.add i32.load local.set $word
               local.get $flags i32.const 64 i32.and
               if local.get $word f32.reinterpret_i32 f64.promote_f32 ref.null any return end
               local.get $flags i32.const 2 i32.and
               if local.get $word f64.convert_i32_s ref.null any return end
               local.get $word f64.convert_i32_u ref.null any return
             end
             local.get $flags i32.const 128 i32.and i32.eqz br_if $general_load
             local.get $i local.get $length i32.const 3 i32.shr_u i32.ge_u br_if $general_load
             local.get $base local.get $i i32.const 3 i32.shl i32.add f64.load ref.null any return
           end
"
    };
    let original = if index { "$fs_get_numeric_index" } else { "$get_property_or_array_value" };
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "block $miss
           {key}
           block $not_array
             block $array_case (result (ref $Array))
               local.get $target br_on_cast $array_case anyref (ref $Array)
               drop br $not_array
             end
             local.set $array
             local.get $index i32.trunc_sat_f64_s local.tee $i
             local.get $array struct.get $Array $length i32.ge_u br_if $miss
             local.get $i f64.convert_i32_s local.get $index f64.ne br_if $miss
             block $boxed_array
               local.get $array struct.get $Array $numbers br_on_null $boxed_array
               local.get $i array.get $F64Array local.tee $number
               i64.reinterpret_f64 i64.const {ARRAY_HOLE} i64.eq br_if $miss
               local.get $number {finish}
             end
             block $boxed_number (result (ref $Number))
               local.get $array struct.get $Array $array
               local.get $i array.get $AnyrefArray
               br_on_cast $boxed_number anyref (ref $Number)
               drop br $miss
             end
             struct.get $Number $value {finish}
           end
           block $object_case (result (ref $Object))
             local.get $target br_on_cast $object_case anyref (ref $Object)
             drop br $miss
           end
           struct.get $Object $value
           block $record_case (param anyref) (result (ref $Uint8ArrayRecord))
             br_on_cast $record_case anyref (ref $Uint8ArrayRecord)
             drop br $miss
           end
           local.tee $view struct.get $Uint8ArrayRecord $length_tracking local.tee $flags
           i32.const 776 i32.and br_if $miss
           {linear}
           local.get $view local.get $index call $fs_typedarray_get_f64_fast
           {typed_finish}
         end
         local.get $target local.get $key call {original}",
        typed_finish = if int32 {
            "call $fs_number_to_int32 f64.convert_i32_s return"
        } else {
            "local.tee $number local.get $number f64.ne br_if $miss
             local.get $number ref.null any return"
        }
    ))));
    if int32 {
        // Keep zero construction visible to constant-number pooling.
        function.add_instructions(vec![
            W::F64Const(0.0),
            W::StructNew("$Number".into()),
            W::call("$fs_bit_or"),
            W::ref_cast(T::r#ref("$Number")),
            W::struct_get("$Number", "$value"),
        ]);
    } else {
        function.add_instruction(W::Identifier(crate::allocator::flat_body(split_value())));
    }
    function
}
