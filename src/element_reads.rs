//! Element reads whose value feeds arithmetic (docs/typedarray-storage.md).
//!
//! The numeric-locals pass replaces such a read's call with a split producer
//! returning the `Repr::Element` pair of src/addition_pairs.rs: `(number,
//! null)` for a Number, `(0, other)` otherwise. A typed-array element of a
//! non-BigInt kind is read without a box; every other read runs the original
//! runtime function, once, at the read's position, and only the box of a
//! Number result is dropped. Pair helpers materialize the value on slow paths.
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

/// The key representation at an indexed read. Keep signedness for a miss:
/// 0xffffffff from `>>>` names "4294967295", while signed -1 names "-1".
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Index { Key, Number, Signed, Unsigned }

impl Index {
    pub(crate) fn helper(self, split: bool) -> &'static str {
        match (self, split) {
            (Self::Key, _) => "$fs_unit_dense_key_boxed",
            (Self::Number, false) => "$fs_unit_dense_number",
            (Self::Signed, false) => "$fs_unit_dense_i32",
            (Self::Unsigned, false) => "$fs_unit_dense_u32",
            (Self::Number, true) => "$fs_unit_split_number",
            (Self::Signed, true) => "$fs_unit_split_i32",
            (Self::Unsigned, true) => "$fs_unit_split_u32",
        }
    }
}

/// The typed-array half of the unit's split element read: a Number element
/// of `$target` at the signed index `$i`, without a box, then `hit` (which
/// consumes the f64 and leaves the reader); anything else falls through.
/// A stored NaN is a hit. No call can detach the buffer between reading its
/// current storage and loading from it. Only fixed-length buffers hold wide
/// (I32Array, I64Array) or linear storage, and detachment replaces storage
/// with the empty ArrayBufferBytes, which fails those casts: one proves a
/// fixed, attached buffer. Each storage is read only by views of its own
/// element width, tested by kind: a view of another width (a Uint8Array of
/// a Float64Array's buffer) converts the storage to bytes when it first
/// needs them, so until then it can see wide storage, which its index does
/// not address. 4-byte words belong to Float32Array (64), Int32Array (34)
/// or Uint32Array (32); 8-byte words are Float64Array's (128) only after an
/// exact test, since BigInt kinds share the width. Byte storage serves the
/// 1-byte kinds of an attached fixed-length buffer; a resizable buffer can
/// shrink below a view.
/// Two-byte, BigInt and DataView kinds, shared and external storage fall
/// through to the original read. The reader is never small enough to
/// inline, so this body adds no call of its own. Uses i32 locals `$kind`,
/// `$shift` and `$at` and a `(ref $Uint8ArrayRecord)` local `$view`.
fn typed_body(hit: &str) -> String {
    format!("block $fs_typed_miss
       block $fs_typed_byte
       block $fs_word (result i32)
         block $object (result (ref $Object))
           local.get $target br_on_cast $object anyref (ref $Object) drop br $fs_typed_miss
         end
         struct.get $Object $value
         block $view_case (param anyref) (result (ref $Uint8ArrayRecord))
           br_on_cast $view_case anyref (ref $Uint8ArrayRecord) drop br $fs_typed_miss
         end
         local.tee $view struct.get $Uint8ArrayRecord $owner br_on_null $fs_typed_miss
         struct.get $ArrayBufferRecord $storage
         local.get $view struct.get $Uint8ArrayRecord $length_tracking local.tee $kind
         i32.const 12 i32.shr_u local.set $shift
         local.get $i local.get $view struct.get $Uint8ArrayRecord $byte_length
         local.get $shift i32.shr_u i32.ge_u br_if $fs_typed_miss
         local.get $kind i32.const 2047 i32.and local.set $kind
         block $quads (param anyref) (result (ref $I32Array))
           br_on_cast $quads anyref (ref $I32Array)
           block $linear (param anyref) (result (ref $LinearBytes))
             br_on_cast $linear anyref (ref $LinearBytes)
             block $words (param anyref) (result (ref $I64Array))
               br_on_cast $words anyref (ref $I64Array)
               local.get $kind i32.const 2041 i32.and br_if $fs_typed_miss
               local.get $view struct.get $Uint8ArrayRecord $owner ref.as_non_null
               struct.get $ArrayBufferRecord $resizable br_if $fs_typed_miss
               local.get $view struct.get $Uint8ArrayRecord $owner ref.as_non_null
               struct.get $ArrayBufferRecord $detached br_if $fs_typed_miss
               block $bytes (param anyref) (result (ref $ArrayBufferBytes))
                 br_on_cast $bytes anyref (ref $ArrayBufferBytes) drop br $fs_typed_miss
               end
               local.get $view struct.get $Uint8ArrayRecord $byte_offset local.get $i i32.add
               array.get_u $ArrayBufferBytes local.set $at
               br $fs_typed_byte
             end
             local.get $kind i32.const 128 i32.ne br_if $fs_typed_miss
             local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.const 3 i32.shr_u
             local.get $i i32.add array.get $I64Array f64.reinterpret_i64 {hit}
           end
           struct.get $LinearBytes $address local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.add
           local.get $i local.get $shift i32.shl i32.add local.set $at
           local.get $kind i32.const 128 i32.eq if local.get $at f64.load {hit} end
           local.get $kind i32.const 96 i32.and if local.get $at i32.load br $fs_word end
           local.get $kind i32.const 2041 i32.and br_if $fs_typed_miss
           local.get $at i32.load8_u local.set $at
           br $fs_typed_byte
         end
         local.get $kind i32.const 96 i32.and i32.eqz br_if $fs_typed_miss
         local.get $view struct.get $Uint8ArrayRecord $byte_offset i32.const 2 i32.shr_u
         local.get $i i32.add array.get $I32Array br $fs_word
       end
       local.set $at
       local.get $kind i32.const 64 i32.eq
       if local.get $at f32.reinterpret_i32 f64.promote_f32 {hit} end
       local.get $at f64.convert_i32_s local.get $at f64.convert_i32_u local.get $kind i32.const 2 i32.and select {hit}
       end
       local.get $kind i32.const 2 i32.and
       if local.get $at i32.const 24 i32.shl i32.const 24 i32.shr_s local.set $at end
       local.get $at f64.convert_i32_s {hit}
     end")
}

// The same realm and prototype check as fs_array_plain_hole_safe. The
// intrinsic chain's flag is invalidated by indexed definitions and prototype
// changes. A properties map can contain a sparse own element or descriptor.
const CLEAN_ARRAY_MISS: &str = "global.get $fs_array_indexed_prototype_clean i32.eqz br_if $miss
   local.get $a struct.get $Array $properties ref.is_null i32.eqz br_if $miss
   global.get $global_array_prototype br_on_null $miss
   local.get $a struct.get $Array $own_prototype
   block $ordinary_prototype (param anyref) (result (ref $Object))
     br_on_cast $ordinary_prototype anyref (ref $Object) drop br $miss
   end ref.eq i32.eqz br_if $miss";

/// Keep the generic-key entry small. Names, symbols and coercible objects
/// continue through the original property read with their untouched key.
pub(crate) fn local_key(module: &mut tarnik_ast::WatModule) {
    crate::ecmascript::raw(module, "fs_unit_dense_key_boxed", &[("$target", T::Anyref), ("$key", T::Anyref)],
        Some(T::Anyref), &[("$a", T::r#ref("$Array")), ("$i", T::I32), ("$v", T::Anyref)],
        &format!("block $miss
           block $array (result (ref $Array))
             local.get $target br_on_cast $array anyref (ref $Array) drop br $miss
           end
           local.tee $a struct.get $Array $numbers ref.is_null i32.eqz br_if $miss
           local.get $key call $fs_is_small_integer i32.eqz br_if $miss
           local.get $key call $fs_small_integer_value local.tee $i
           local.get $a struct.get $Array $length i32.ge_u br_if $miss
           local.get $a struct.get $Array $array local.get $i array.get $AnyrefArray
           local.tee $v {hole} br_if $miss local.get $v return
         end local.get $target local.get $key return_call $get_property_or_array_value",
         hole=crate::linear_buffers::BOXED_HOLE_TEST));
}

/// Names, symbols and coercible objects go to the original read with their
/// untouched key.
fn local_key_checked(module: &mut WatModule) {
    crate::ecmascript::raw(module, "fs_unit_dense_key", &[("$target", T::Anyref), ("$key", T::Anyref)],
        Some(T::Anyref), &[("$a", T::r#ref("$Array")), ("$i", T::I32), ("$v", T::Anyref), ("$n", T::F64)],
        &format!("block $miss
           block $array (result (ref $Array))
             local.get $target br_on_cast $array anyref (ref $Array) drop br $miss
           end local.set $a
           local.get $key call $fs_is_small_integer i32.eqz br_if $miss
           local.get $key call $fs_small_integer_value local.set $i
           block $absent
             local.get $i local.get $a struct.get $Array $length i32.ge_u br_if $absent
             block $boxed
               local.get $a struct.get $Array $numbers br_on_null $boxed
               local.get $i array.get $F64Array local.tee $n i64.reinterpret_f64
               i64.const {ARRAY_HOLE} i64.eq br_if $absent
               local.get $n struct.new $Number return
             end
             local.get $a struct.get $Array $array local.get $i array.get $AnyrefArray
             local.tee $v {hole} br_if $absent local.get $v return
           end
           local.get $i i32.const 0 i32.lt_s br_if $miss
           {CLEAN_ARRAY_MISS} ref.null any return
         end local.get $target local.get $key return_call $get_property_or_array_value",
         hole=crate::linear_buffers::BOXED_HOLE_TEST));
}

/// Localize computed stores in linked JS. A populated dense cell is an own
/// data property. Holes, sparse properties, growth and rejection still take
/// the original entry, as do custom key conversions and typed-array stores
/// (src/native_ops.rs keeps those in loops that read a length; elsewhere a
/// typed-array path would add its larger helper to every unit with a store).
/// A numeric pair (`Pair`, src/numeric_locals.rs) stores a Number through the
/// unboxed index store and any other value through the original.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Store {
    Key,
    Index,
    NumberKey,
    NumberIndex,
    Pair,
}

impl Store {
    fn original(self) -> &'static str {
        match self {
            Self::Key => "$set_property_or_array_value",
            Self::Index => "$fs_set_numeric_index",
            Self::NumberKey => "$fs_set_number_key",
            Self::NumberIndex => "$fs_set_numeric_number",
            Self::Pair => "$fs_set_numeric_pair",
        }
    }

    fn local(self) -> &'static str {
        match self {
            Self::Key => "$fs_unit_dense_store_key",
            Self::Index => "$fs_unit_dense_store_index",
            Self::NumberKey => "$fs_unit_dense_store_number_key",
            Self::NumberIndex => "$fs_unit_dense_store_number_index",
            Self::Pair => "$fs_unit_dense_store_pair",
        }
    }

    fn install(self, module: &mut WatModule) {
        if self == Self::Pair {
            crate::ecmascript::raw(module, &self.local()[1..],
                &[("$target", T::Anyref), ("$key", T::F64), ("$number", T::F64), ("$other", T::Anyref)],
                None, &[],
                &format!("local.get $other ref.is_null
                   if local.get $target local.get $key local.get $number return_call {number} end
                   local.get $target local.get $key local.get $number local.get $other return_call {original}",
                   number=Self::NumberIndex.local(), original=self.original()));
            return;
        }
        let keyed = matches!(self, Self::Key | Self::NumberKey);
        let number = matches!(self, Self::NumberKey | Self::NumberIndex);
        let index = if keyed {
            "local.get $key call $fs_is_small_integer i32.eqz br_if $miss
             local.get $key call $fs_small_integer_value local.tee $i"
        } else {
            "local.get $key i32.trunc_sat_f64_s local.tee $i
             f64.convert_i32_s local.get $key f64.ne br_if $miss local.get $i"
        };
        let numeric_value = if number { "local.get $value" } else {
            "block $number (result (ref $Number))
               local.get $value br_on_cast $number anyref (ref $Number) drop br $miss
             end struct.get $Number $value"
        };
        // Numeric writes also reset the callback-transition counters in
        // fs_numbers_store. Defer whenever those bits or the frozen bit are set.
        let boxed_value = if number { "local.get $value struct.new $Number" } else { "local.get $value" };
        crate::ecmascript::raw(module, &self.local()[1..],
            &[("$target", T::Anyref), ("$key", if keyed { T::Anyref } else { T::F64 }),
              ("$value", if number { T::F64 } else { T::Anyref })],
            None, &[("$a", T::r#ref("$Array")), ("$numbers", T::r#ref("$F64Array")),
                ("$data", T::r#ref("$AnyrefArray")), ("$i", T::I32), ("$n", T::F64)],
            &format!("block $miss
               block $array (result (ref $Array))
                 local.get $target br_on_cast $array anyref (ref $Array) drop br $miss
               end local.set $a
               {index} local.get $a struct.get $Array $length i32.ge_u br_if $miss
               block $boxed
                 local.get $a struct.get $Array $numbers br_on_null $boxed local.set $numbers
                 local.get $a struct.get $Array $length_writable i32.const 26 i32.and br_if $miss
                 local.get $numbers local.get $i array.get $F64Array i64.reinterpret_f64
                 i64.const {ARRAY_HOLE} i64.eq br_if $miss
                 local.get $numbers local.get $i {numeric_value} local.tee $n local.get $n f64.ne
                 if (result f64) f64.const nan else local.get $n end
                 array.set $F64Array return
               end
               local.get $a struct.get $Array $length_writable i32.const 2 i32.and br_if $miss
               local.get $a struct.get $Array $array local.tee $data
               local.get $i array.get $AnyrefArray {hole} br_if $miss
               local.get $data local.get $i {boxed_value} array.set $AnyrefArray return
             end local.get $target local.get $key local.get $value return_call {original}",
             hole=crate::linear_buffers::BOXED_HOLE_TEST, original=self.original()));
    }
}

pub(crate) fn localize_stores(module: &mut WatModule) {
    if !module.is_frozen("get_property_or_array_value") { return; }

    const STORES: [Store; 5] = [Store::Key, Store::Index, Store::NumberKey, Store::NumberIndex, Store::Pair];
    fn rewrite(list: &mut [W], stores: &mut std::collections::BTreeSet<Store>, key_read: &mut bool) {
        for at in 0..list.len() {
            let direct_operands = at >= 2 && matches!(&list[at - 2..at], [W::LocalGet(_), W::LocalGet(_)]);
            let w = &mut list[at];
            if let W::Call(name) = w {
                if let Some(store) = STORES.into_iter().find(|s| s.original() == name.as_str()) {
                    *w = W::call(store.local());
                    stores.insert(store);
                } else if direct_operands && matches!(name.as_str(), "$get_property_or_array_value" | "$fs_unit_dense_key_boxed") {
                    // Keep the small existing reader for compound receivers
                    // such as obj.elements[i], whose surrounding property
                    // lookup competes for Wasmtime's inlining budget.
                    *w = W::call("$fs_unit_dense_key");
                    *key_read = true;
                }
            } else {
                crate::late_cleanup::for_each_list(w, |body| rewrite(body, stores, key_read));
            }
        }
    }
    let mut stores = std::collections::BTreeSet::new();
    let mut key_read = false;
    for function in module.functions_mut() {
        // Existing emitted helpers may call these original entries as a
        // fallback. Rewrite JS bodies, including promoted batch definitions.
        if function.name == "init" || function.name.rsplit_once('-').is_some_and(|(_, id)| id.parse::<u32>().is_ok()) {
            rewrite(&mut function.body.borrow_mut(), &mut stores, &mut key_read);
        }
    }
    // A pair's Number takes the unboxed index store.
    if stores.contains(&Store::Pair) { stores.insert(Store::NumberIndex); }
    for store in stores { store.install(module); }
    if key_read && module.get_function("fs_unit_dense_key").is_none() { local_key_checked(module); }
}

/// Float and unsigned call sites delegate integral, signed-range indices to
/// one shared implementation. Preserve the original key on other accesses.
pub(crate) fn index_adapter(module: &mut tarnik_ast::WatModule, index: Index, split: bool) {
    let mut f = WatFunction::new(&index.helper(split)[1..]);
    f.add_param("$target", &T::Anyref);
    f.add_param("$key", &if index == Index::Number { T::F64 } else { T::I32 });
    f.results = if split { vec![T::F64, T::Anyref] } else { vec![T::Anyref] };
    f.add_local_exact("$i", T::I32);
    let (check, fallback) = if index == Index::Number {
        ("local.get $key i32.trunc_sat_f64_s local.tee $i f64.convert_i32_s local.get $key f64.ne", "local.get $key")
    } else {
        ("local.get $key local.tee $i i32.const 0 i32.lt_s", "local.get $key f64.convert_i32_u")
    };
    let original = if split { "$fs_element_split_index" } else { "$fs_get_numeric_index" };
    let entry = Index::Signed.helper(split);
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "block $miss {check} br_if $miss local.get $target local.get $i return_call {entry}
         end local.get $target {fallback} return_call {original}"))));
    module.add_function(f);
}

pub(crate) fn local_dense(module: &mut tarnik_ast::WatModule, split: bool) {
    let mut f = WatFunction::new(&Index::Signed.helper(split)[1..]);
    f.add_param("$target", &T::Anyref);
    f.add_param("$i", &T::I32);
    f.results = if split { vec![T::F64, T::Anyref] } else { vec![T::Anyref] };
    for (local, ty) in [("$a", T::r#ref("$Array")), ("$n", T::F64), ("$value", T::Anyref)] {
        f.add_local_exact(local, ty);
    }
    if split {
        for (local, ty) in [("$view", T::r#ref("$Uint8ArrayRecord")), ("$kind", T::I32),
            ("$shift", T::I32), ("$at", T::I32)] { f.add_local_exact(local, ty); }
    }
    // Keep allocation and multi-value calls outside the boxed reference-cell
    // path. Its inline hit is just a bounds check, cell load and hole test.
    let array = if split { format!(
        "block $boxed
           local.get $a struct.get $Array $numbers br_on_null $boxed local.get $i array.get $F64Array
           local.tee $n i64.reinterpret_f64 i64.const {ARRAY_HOLE} i64.eq br_if $slow
           local.get $n ref.null any return
         end") } else { "local.get $a struct.get $Array $numbers ref.is_null i32.eqz br_if $cold".to_owned() };
    let cell = if split { split_value() } else { "" };
    let cold = if split { typed_body("ref.null any return") } else {
        "local.get $target local.get $i return_call $fs_unit_box_i32".to_owned()
    };
    let miss = if !split { "return_call $fs_get_numeric_index".into() }
        else if module.get_function("fs_element_split_index").is_some() {
            "return_call $fs_element_split_index".into()
        } else {
            format!("call $fs_get_numeric_index {}", split_value())
        };
    f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
        "block $slow
           block $cold
             block $array (result (ref $Array))
               local.get $target br_on_cast $array anyref (ref $Array) drop br $cold
             end
             local.set $a
             local.get $i local.get $a struct.get $Array $length i32.ge_u br_if $slow
             {array}
             local.get $a struct.get $Array $array local.get $i array.get $AnyrefArray
             local.tee $value {hole} br_if $slow local.get $value {cell} return
           end {cold}
         end local.get $target local.get $i f64.convert_i32_s {miss}",
         hole=crate::linear_buffers::BOXED_HOLE_TEST))));
    module.add_function(f);
    if !split {
        crate::ecmascript::raw(module, "fs_unit_box_i32", &[("$target", T::Anyref), ("$i", T::I32)],
            Some(T::Anyref), &[("$n", T::F64), ("$other", T::Anyref)],
            "local.get $target local.get $i call $fs_unit_split_i32 local.set $other local.set $n
             local.get $other ref.is_null if local.get $n struct.new $Number return end
             local.get $other return_call $fs_element_value");
    }
}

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
pub(crate) fn split_value() -> &'static str {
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
    // Int32 consumers prioritize typed views; ordinary split reads keep Arrays
    // first to avoid penalizing numeric Array kernels.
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
    // Most Number elements fit below 2^63. Inline ToInt32 here instead
    // of crossing to the imported runtime conversion on every Array/float
    // read. The shared helper keeps modulo behavior for larger/nonfinite values.
    let int32_finish = "local.tee $number f64.abs f64.const 9223372036854775808 f64.lt
         if
           local.get $number i64.trunc_f64_s i32.wrap_i64 f64.convert_i32_s return
         end
         local.get $number call $fs_number_to_int32 f64.convert_i32_s return";
    let finish = if int32 {
        int32_finish
    } else {
        "ref.null any return"
    };
    let linear = if int32 {
        crate::linear_buffers::int32_body().to_owned()
    } else {
        crate::linear_buffers::number_load_body("ref.null any return", false)
    };
    // Integer storage can reject all non-integer kinds in one guard. Only
    // after that direct load declines do we distinguish ordinary Number
    // views from BigInt/DataView records for the shared numeric fallback.
    let kind_guard = "local.get $flags i32.const 776 i32.and br_if $miss";
    let kind_guard_before = if int32 { "" } else { kind_guard };
    let kind_guard_after = if int32 { kind_guard } else { "" };
    let original = if index { "$fs_get_numeric_index" } else { "$get_property_or_array_value" };
    let typed_finish = if int32 {
        int32_finish
    } else {
        "local.tee $number local.get $number f64.ne br_if $miss
             local.get $number ref.null any return"
    };
    // Borrow format fragments; render once into the final body rather than
    // allocating two temporary Strings for every generated helper.
    let typed = format_args!("           block $not_object
             block $object_case (result (ref $Object))
               local.get $target br_on_cast $object_case anyref (ref $Object)
               drop br $not_object
             end
             struct.get $Object $value
             block $record_case (param anyref) (result (ref $Uint8ArrayRecord))
               br_on_cast $record_case anyref (ref $Uint8ArrayRecord)
               drop br $miss
             end
             local.tee $view struct.get $Uint8ArrayRecord $length_tracking local.set $flags
             {kind_guard_before}
             {linear}
             {kind_guard_after}
             local.get $view local.get $index call $fs_typedarray_get_f64_fast
             {typed_finish}
           end
");
    // A boxed non-Number cell can flow straight to the existing result
    // coercion; rereading the Array through the general helper repeats work.
    // Check mutable realm/prototype state at the read itself. No cache or
    // helper call is needed for a missing own element of a pristine Array.
    let missing_finish = if int32 { "return" } else { "i32.const 7300731 ref.i31 return" };
    let boxed_hole = crate::linear_buffers::BOXED_HOLE_TEST;
    let missing_guard = "local.get $i i32.const 0 i32.lt_s br_if $miss
             global.get $fs_array_indexed_prototype_clean i32.eqz br_if $miss
             local.get $array struct.get $Array $properties ref.is_null i32.eqz br_if $miss
             global.get $global_array_prototype br_on_null $miss
             local.get $array struct.get $Array $own_prototype
             block $plain_array_prototype (param anyref) (result (ref $Object))
               br_on_cast $plain_array_prototype anyref (ref $Object)
               drop br $miss
             end
             ref.eq i32.eqz br_if $miss";
    // The extra reference parameter makes inline hole guards spill a saved
    // register in key readers (Crypto +0.5%). Keep their compact Array path.
    let general_array = format_args!("           block $not_array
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
");
    let indexed_array = format_args!("           block $not_array
             block $array_case (result (ref $Array))
               local.get $target br_on_cast $array_case anyref (ref $Array)
               drop br $not_array
             end
             local.set $array
             local.get $index i32.trunc_sat_f64_s local.tee $i
             f64.convert_i32_s local.get $index f64.ne br_if $miss
             block $array_hole
             local.get $i local.get $array struct.get $Array $length i32.ge_u br_if $array_hole
             block $boxed_array
               local.get $array struct.get $Array $numbers br_on_null $boxed_array
               local.get $i array.get $F64Array local.tee $number
               i64.reinterpret_f64 i64.const {ARRAY_HOLE} i64.eq br_if $array_hole
               local.get $number {finish}
             end
             block $boxed_number (result (ref $Number))
               local.get $array struct.get $Array $array
               local.get $i array.get $AnyrefArray
               br_on_cast $boxed_number anyref (ref $Number)
               local.tee $value {boxed_hole} br_if $array_hole
               local.get $value br $read_result
             end
             struct.get $Number $value {finish}
             end
             {missing_guard}
             f64.const 0 {missing_finish}
           end
");
    let array = if index { &indexed_array } else { &general_array };
    let (first, second) = if int32 { (&typed, array) } else { (array, &typed) };
    let result_start = if index { "block $read_result (result anyref)" } else { "" };
    let result_end = if index { "end" } else { "" };
    // Formatting borrowed fragments writes their pieces incrementally. Reserve
    // the fixed dispatch text plus variable fragments once, avoiding geometric
    // buffer growth and copies while generating each unit's helper.
    use std::fmt::Write as _;
    let mut body = String::with_capacity(
        2500 + key.len() + linear.len() + 2 * finish.len() + typed_finish.len()
            + if index { missing_guard.len() + boxed_hole.len() + missing_finish.len() } else { 0 },
    );
    write!(body,
        "{result_start}
         block $miss
           {key}
           {first}
           {second}
         end
         local.get $target local.get $key call {original}
         {result_end}",
    ).expect("format element dispatch");
    function.add_instruction(W::Identifier(crate::allocator::flat_body(&body)));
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
