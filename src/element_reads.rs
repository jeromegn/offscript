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
    function.results = if int32 {
        vec![T::F64]
    } else {
        vec![T::F64, T::Anyref]
    };
    function.add_local_exact("$index", T::F64);
    function.add_local_exact("$number", T::F64);
    function.add_local_exact("$value", T::Anyref);
    function.add_local_exact("$array", T::ref_null("$Array"));
    function.add_local_exact("$numbers", T::ref_null("$F64Array"));
    let finish = || {
        if int32 {
            vec![W::call("$fs_number_to_int32"), W::F64ConvertI32S, W::Return]
        } else {
            vec![W::ref_null_any(), W::Return]
        }
    };
    let number = || {
        let mut code = vec![
            W::local_get("$value"),
            W::ref_cast(T::r#ref("$Number")),
            W::struct_get("$Number", "$value"),
        ];
        code.extend(finish());
        code
    };
    // A dense Array element that holds a Number: the value the general read
    // would return (holes, accessors and other values take that read).
    let mut dense = vec![
        W::local_get("$target"),
        W::ref_cast(T::r#ref("$Array")),
        W::local_set("$array"),
        W::local_get("$index"),
        W::F64Const(0.0),
        W::F64Ge,
        W::local_get("$index"),
        W::local_get("$array"),
        W::struct_get("$Array", "$length"),
        W::F64ConvertI32S,
        W::F64Lt,
        W::I32And,
    ];
    dense.push(W::r#if(
        vec![
            W::local_get("$index"),
            W::local_get("$index"),
            W::F64Floor,
            W::F64Eq,
            W::r#if(
                vec![
                    // A numeric Array (Array.numbers): the f64 itself, unless
                    // it is the hole (FS_ARRAY_HOLE), which the general read
                    // resolves.
                    W::local_get("$array"),
                    W::struct_get("$Array", "$numbers"),
                    W::local_tee("$numbers"),
                    W::ref_test(T::NullRef),
                    W::I32Eqz,
                    W::r#if(
                        vec![
                            // array.get takes the nullable reference: a
                            // concrete cast would be a full subtype check.
                            W::local_get("$numbers"),
                            W::local_get("$index"),
                            W::I32TruncF64S,
                            W::array_get("$F64Array"),
                            W::local_tee("$number"),
                            W::I64ReinterpretF64,
                            W::I64Const(ARRAY_HOLE),
                            W::I64Ne,
                            W::r#if([vec![W::local_get("$number")], finish()].concat(), None),
                        ],
                        Some(vec![
                            W::local_get("$array"),
                            W::struct_get("$Array", "$array"),
                            W::local_get("$index"),
                            W::I32TruncF64S,
                            W::array_get("$AnyrefArray"),
                            W::local_tee("$value"),
                            W::ref_test(T::r#ref("$Number")),
                            W::r#if(number(), None),
                        ]),
                    ),
                ],
                None,
            ),
        ],
        None,
    ));
    // A non-BigInt typed array: its element without a box (NaN defers to
    // the general read, which tells a NaN element from no element).
    let typed = if int32 {
        function.add_local_exact("$view", T::ref_null("$Uint8ArrayRecord"));
        function.add_local_exact("$record", T::Anyref);
        for local in ["$flags", "$i", "$length", "$base"] {
            function.add_local_exact(local, T::I32);
        }
        vec![
            W::local_get("$target"),
            W::ref_test(T::r#ref("$Object")),
            W::r#if(
                vec![
                    W::local_get("$target"),
                    W::ref_cast(T::r#ref("$Object")),
                    W::struct_get("$Object", "$value"),
                    W::local_tee("$record"),
                    W::ref_test(T::r#ref("$Uint8ArrayRecord")),
                    W::r#if(
                        vec![
                            W::local_get("$record"),
                            W::ref_cast(T::r#ref("$Uint8ArrayRecord")),
                            W::local_tee("$view"),
                            W::struct_get("$Uint8ArrayRecord", "$length_tracking"),
                            W::I32Const(776),
                            W::I32And,
                            W::I32Eqz,
                            W::r#if(
                                vec![
                                    crate::linear_buffers::int32_body(),
                                    W::local_get("$view"),
                                    W::RefAsNonNull,
                                    W::local_get("$index"),
                                    W::call("$fs_typedarray_get_f64_fast"),
                                    W::call("$fs_number_to_int32"),
                                    W::F64ConvertI32S,
                                    W::Return,
                                ],
                                None,
                            ),
                        ],
                        None,
                    ),
                ],
                None,
            ),
        ]
    } else {
        vec![
            W::local_get("$target"),
            W::ref_test(T::r#ref("$Object")),
            W::r#if(
                vec![
                    W::local_get("$target"),
                    W::local_get("$index"),
                    W::call("$fs_typedarray_index_number"),
                    W::local_tee("$number"),
                    W::local_get("$number"),
                    W::F64Eq,
                    W::r#if([vec![W::local_get("$number")], finish()].concat(), None),
                ],
                None,
            ),
        ]
    };
    let fast = vec![
        W::local_get("$target"),
        W::ref_test(T::r#ref("$Array")),
        W::r#if(dense, Some(typed)),
    ];
    if index {
        function.add_instructions(vec![W::local_get("$key"), W::local_set("$index")]);
        function.add_instructions(fast);
    } else {
        let mut key = vec![
            W::local_get("$key"),
            W::ref_cast(T::r#ref("$Number")),
            W::struct_get("$Number", "$value"),
            W::local_set("$index"),
        ];
        key.extend(fast);
        function.add_instructions(vec![
            W::local_get("$key"),
            W::ref_test(T::r#ref("$Number")),
            W::r#if(key, None),
        ]);
    }
    function.add_instructions(vec![
        W::local_get("$target"),
        W::local_get("$key"),
        W::call(if index {
            "$fs_get_numeric_index"
        } else {
            "$get_property_or_array_value"
        }),
    ]);
    if int32 {
        function.add_instructions(vec![
            W::F64Const(0.0),
            W::call("$new_number"),
            W::call("$fs_bit_or"),
            W::ref_cast(T::r#ref("$Number")),
            W::struct_get("$Number", "$value"),
        ]);
        return function;
    }
    function.add_instructions(vec![
        W::local_tee("$value"),
        W::ref_test(T::r#ref("$Number")),
        W::r#if(number(), None),
        W::F64Const(0.0),
        W::local_get("$value"),
        W::call("$fs_element_other"),
    ]);
    function
}
