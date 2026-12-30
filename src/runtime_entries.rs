//! Entries of runtime operations in a separately compiled runtime.
//!
//! Units call these operations out of line, thousands of times in a server's
//! request, and most calls need only a few loads: `text[i]`, a module table's
//! `cache[8265]`, `value instanceof Map` on a plain object, a symbol that no
//! prototype has. The complete bodies keep more values live, so their frames
//! alone cost more than those answers. Each entry here tests the live operands
//! and tail-calls the complete body, with the same arguments, for anything
//! else (docs/runtime-entries.md).
//!
//! Whole programs keep the complete bodies: their callers inline the common
//! cases, and the entries would only add code.
use crate::lookups::guard_runtime_path;
use anyhow::Result;
use tarnik_ast::{Nullable, WasmType as T, WatModule};

/// `$value` as the concrete struct `ty`, or a branch to `miss`.
fn cast(value: &str, ty: &str, miss: &str) -> String {
    format!(
        "(block $as_{label} (result (ref {ty}))
           {value} br_on_cast $as_{label} anyref (ref {ty}) drop br {miss})",
        label = &ty[1..]
    )
}

pub(crate) fn install(module: &mut WatModule) -> Result<()> {
    computed_reads(module)?;
    instance_of(module)?;
    symbol_chains(module)?;
    view_byte_length(module)?;
    bit_operations(module)
}

/// `flags & 8` and `flags | 8` of two small integers, whose result is one too.
/// The complete bodies convert every Number through a double.
fn bit_operations(module: &mut WatModule) -> Result<()> {
    for (name, operation) in [("fs_bit_and", "i32.and"), ("fs_bit_or", "i32.or")] {
        guard_runtime_path(
            module,
            name,
            &["$arg1", "$arg2"],
            &[],
            &format!(
                "(block $general
                   local.get $arg1 call $fs_is_small_integer i32.eqz br_if $general
                   local.get $arg2 call $fs_is_small_integer i32.eqz br_if $general
                   local.get $arg1 call $fs_small_integer_value
                   local.get $arg2 call $fs_small_integer_value
                   {operation} f64.convert_i32_s struct.new $Number return)"
            ),
        )?;
    }
    Ok(())
}

/// `a[i]` with a small integer: a dense element, a string's unit, or a plain
/// Object's property under the integer's pooled key text. A Symbol key goes to
/// its own read.
fn computed_reads(module: &mut WatModule) -> Result<()> {
    let reference = |name: &str| T::Ref(name.into(), Nullable::False);
    guard_runtime_path(
        module,
        "get_property_or_array_value",
        &["$target", "$prop_name"],
        &[
            ("$index", T::I32),
            ("$list", reference("$Array")),
            ("$text", reference("$String")),
            ("$literal", reference("$StaticString")),
            ("$object", reference("$Object")),
            ("$value", T::Anyref),
        ],
        &format!(
            "(block $general
               (block $integer
                 local.get $prop_name call $fs_is_small_integer br_if $integer
                 local.get $target {symbol} return_call $fs_read_symbol_key)
               local.get $prop_name call $fs_small_integer_value local.set $index
               (block $not_array
                 {array} local.tee $list struct.get $Array $numbers ref.is_null i32.eqz br_if $general
                 local.get $index local.get $list struct.get $Array $length i32.ge_u br_if $general
                 local.get $list struct.get $Array $array local.get $index array.get $AnyrefArray
                 local.tee $value {hole} br_if $general
                 local.get $value return)
               (block $not_object
                 {object} local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $general
                 local.get $object local.get $index call $fs_key_string
                 return_call $fs_get_property_or_array_value_general)
               (block $not_string
                 {string} local.tee $text struct.get $String $length local.get $index i32.le_u br_if $general
                 local.get $text local.get $index call $fs_string_code return_call $fs_char_string)
               {literal} local.tee $literal struct.get $StaticString $length local.get $index i32.le_u br_if $general
               local.get $literal struct.get $StaticString $offset local.get $index i32.const 1 i32.shl i32.add
               i32.load16_u return_call $fs_char_string)",
            symbol = cast("local.get $prop_name", "$Symbol", "$general"),
            array = cast("local.get $target", "$Array", "$not_array"),
            object = cast("local.get $target", "$Object", "$not_object"),
            string = cast("local.get $target", "$String", "$not_string"),
            literal = cast("local.get $target", "$StaticString", "$general"),
            hole = crate::linear_buffers::BOXED_HOLE_TEST,
        ),
    )
}

/// `instance instanceof constructor` for a constructor that
/// fs_remember_constructor recorded with a permanent `prototype`, and an
/// ordinary object whose direct prototype decides: it is that `prototype`, or
/// it is %Object.prototype%, which ends the chain.
fn instance_of(module: &mut WatModule) -> Result<()> {
    let reference = |name: &str| T::Ref(name.into(), Nullable::False);
    guard_runtime_path(
        module,
        "instance_of",
        &["$instance", "$constructor"],
        &[
            ("$object", reference("$Object")),
            ("$map", reference("$PropertyMap")),
            ("$parent", reference("$Object")),
        ],
        &format!(
            "(block $general
               {object} local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $general
               {map} local.tee $map struct.get $PropertyMap $value
               (block $proof (param anyref) (result (ref i31))
                 br_on_cast $proof anyref (ref i31) drop br $general)
               i31.get_s global.get $fs_hook_epoch i32.ne br_if $general
               global.get $fs_realm_count br_if $general
               {parent} local.set $parent
               {wanted} local.get $parent ref.eq
               if i32.const 1 ref.i31 return end
               local.get $parent global.get $global_object_prototype ref.eq
               i32.eqz br_if $general
               i32.const 0 ref.i31 return)",
            object = cast("local.get $instance", "$Object", "$general"),
            map = cast(
                &format!("{} struct.get $Function $properties", cast("local.get $constructor", "$Function", "$general")),
                "$PropertyMap",
                "$general"
            ),
            parent = cast("local.get $object struct.get $Object $own_prototype", "$Object", "$general"),
            wanted = cast("local.get $map struct.get $PropertyMap $own_prototype", "$Object", "$general"),
        ),
    )
}

/// A symbol that the receiver's prototypes lack, the usual result of testing
/// an object for `Symbol.iterator` or a library's marker, and of adding one.
fn symbol_chains(module: &mut WatModule) -> Result<()> {
    // Every place that adds a symbol to a watched map calls the first of
    // these, and a new prototype of globalThis the second.
    guard_runtime_path(module, "fs_pin_bump_map", &["$map"], &[], "call $fs_symbol_bump")?;
    guard_runtime_path(module, "fs_pin_bump", &[], &[], "call $fs_symbol_bump")?;
    guard_runtime_path(
        module,
        "propertymap_get_sym",
        &["$map", "$key"],
        &[],
        "local.get $map local.get $key return_call $fs_find_symbol",
    )?;
    guard_runtime_path(
        module,
        "fs_can_add_symbol",
        &["$parent", "$key"],
        &[],
        "local.get $parent local.get $key call $fs_symbol_chain_lacks
         if i32.const 1 return end",
    )?;
    // globalThis is no Proxy: its symbols are its map's, and then those of
    // its prototype.
    guard_runtime_path(
        module,
        "fs_read_symbol_chain",
        &["$holder", "$key", "$receiver"],
        &[("$held", T::ref_null("$Property")), ("$global", T::Ref("$GlobalThis".into(), Nullable::False))],
        &format!(
            "local.get $holder local.get $key call $fs_symbol_chain_lacks
             if ref.null any return end
             (block $general
               {global} local.tee $global struct.get $GlobalThis $properties local.get $key call $fs_find_symbol
               local.tee $held ref.is_null
               if
                 local.get $global struct.get $GlobalThis $own_prototype local.get $key local.get $receiver
                 return_call $fs_read_symbol_chain_general
               end
               local.get $held local.get $receiver return_call $get_value_of_property)",
            global = cast("local.get $holder", "$GlobalThis", "$general"),
        ),
    )
}

/// `view.byteLength` at a site with fs_record_view_accessor's record, of a
/// view of an ordinary buffer: fs_read_view_accessor_at's tests with the
/// accessor's own pin, and no call.
fn view_byte_length(module: &mut WatModule) -> Result<()> {
    let reference = |name: &str| T::Ref(name.into(), Nullable::False);
    guard_runtime_path(
        module,
        "fs_read_view_accessor_at",
        &["$target", "$name", "$site"],
        &[
            ("$object", reference("$Object")),
            ("$view", reference("$Uint8ArrayRecord")),
            ("$owner", reference("$ArrayBufferRecord")),
            ("$direct", reference("$Object")),
            ("$pin", reference("$ViewAccessorPin")),
        ],
        &format!(
            "(block $general
               local.get $site i32.load offset=8 i32.const -33 i32.ne br_if $general
               {object} local.tee $object struct.get $Object $size br_if $general
               {view} local.tee $view struct.get $Uint8ArrayRecord $length_tracking i32.const 9 i32.and br_if $general
               (block $owned (result (ref $ArrayBufferRecord))
                 local.get $view struct.get $Uint8ArrayRecord $owner br_on_non_null $owned br $general)
               local.tee $owner struct.get $ArrayBufferRecord $detached
               local.get $owner struct.get $ArrayBufferRecord $resizable i32.or br_if $general
               {direct} local.tee $direct struct.get $Object $value ref.is_null i32.eqz br_if $general
               (block $shaped (result (ref $PropertyShape))
                 local.get $direct struct.get $Object $shape br_on_non_null $shaped br $general)
               struct.get $PropertyShape $id i32.const 1 i32.add
               local.get $site i32.load offset=12 i32.ne br_if $general
               {pin} local.tee $pin struct.get $ViewAccessorPin $pin_epoch
               global.get $fs_pin_epoch i32.ne br_if $general
               {holder} local.get $pin struct.get $ViewAccessorPin $holder ref.eq i32.eqz br_if $general
               local.get $pin struct.get $ViewAccessorPin $holder global.get $global_typedarray_prototype ref.eq
               i32.eqz br_if $general
               local.get $view struct.get $Uint8ArrayRecord $byte_length f64.convert_i32_s struct.new $Number return)",
            object = cast("local.get $target", "$Object", "$general"),
            view = cast("local.get $object struct.get $Object $value", "$Uint8ArrayRecord", "$general"),
            direct = cast("local.get $object struct.get $Object $own_prototype", "$Object", "$general"),
            pin = cast("global.get $fs_view_pins i32.const 1 array.get $AnyrefArray", "$ViewAccessorPin", "$general"),
            holder = cast("local.get $direct struct.get $Object $own_prototype", "$Object", "$general"),
        ),
    )
}
