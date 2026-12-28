//! Reads and flag updates of properties named by a module's own symbols
//! (`OFFSCRIPT_SYMBOL_FLAGS=0` turns them off; docs/symbol-flags.md). The
//! frontend selects the sites (`jawsm::WasmTranslator::module_symbols`), and a
//! unit gets one copy of each helper it calls. Every guard is on the live
//! receiver and property, and a failed one runs the generic operation with the
//! same receiver and key.
use tarnik_ast::{WasmType as T, WatModule};

/// Part of the native unit keys.
pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("OFFSCRIPT_SYMBOL_FLAGS").as_deref() != Ok("0"))
}

/// Find `$key` among the own symbols of an Object without an internal value
/// (a Proxy, namespace or other exotic object has one), without side effects.
/// `FOUND` runs with the entry in `$entry` and returns, or leaves for `$miss`.
const LOOKUP: &str = "block $miss
  block $object_case (result (ref $Object))
    local.get $target br_on_cast $object_case anyref (ref $Object)
    drop br $miss
  end
  local.tee $object struct.get $Object $value ref.is_null i32.eqz br_if $miss
  block $cold_case (result (ref $Interner))
    local.get $object struct.get $Object $interner br_on_cast $cold_case anyref (ref $Interner)
    drop br $miss
  end
  local.set $cold
  block $symbol_case (result (ref $Symbol))
    local.get $key br_on_cast $symbol_case anyref (ref $Symbol)
    drop br $miss
  end
  local.set $symbol
  local.get $cold struct.get $Interner $sym_entries local.set $entries
  loop $scan
    local.get $index local.get $cold struct.get $Interner $sym_size i32.ge_s br_if $miss
    local.get $entries local.get $index array.get $SymPropertyEntriesArray
    ref.as_non_null local.tee $entry struct.get $SymPropertyMapEntry $key
    local.get $symbol ref.eq
    if
      FOUND
    end
    local.get $index i32.const 1 i32.add local.set $index
    br $scan
  end
end
MISS";

const READ: &str = "local.get $entry struct.get $SymPropertyMapEntry $value
  struct.get $Property $value local.tee $value ref.test (ref $AccessorMethod) br_if $miss
  local.get $value return";

/// `i32.const 257` is PROPERTY_WRITABLE | PROPERTY_PINNED. An accessor's value is no Number.
const CELL: &str = "local.get $entry struct.get $SymPropertyMapEntry $value
  local.tee $property struct.get $Property $flags i32.const 257 i32.and i32.const 1 i32.ne br_if $miss
  local.get $property struct.get $Property $value ref.test (ref $Number) i32.eqz br_if $miss
  local.get $property return";

/// Overwrite an own writable, unpinned, non-accessor symbol property in place.
/// Missing properties, non-writable/frozen descriptors, accessors, pinned
/// protectors, and exotic targets fall back to `$set_property_or_array_value`.
const STORE: &str = "local.get $entry struct.get $SymPropertyMapEntry $value
  local.tee $property struct.get $Property $flags i32.const 257 i32.and i32.const 1 i32.ne br_if $miss
  local.get $property struct.get $Property $value ref.test (ref $AccessorMethod) br_if $miss
  local.get $property local.get $value struct.set $Property $value
  return";

const MISS_GET: &str = "local.get $target local.get $key return_call $get_property_or_array_value";
const MISS_SET: &str = "local.get $target local.get $key local.get $value return_call $set_property_or_array_value";

/// ToInt32 of the f64 on the stack, which it keeps in `$number`.
const INT32: &str = "local.tee $number i32.trunc_sat_f64_s local.tee $bits
  f64.convert_i32_s local.get $number f64.eq
  if (result i32) local.get $bits else local.get $number call $fs_number_int32 end";

/// Only a Number passes `$fs_bit_and` with a Number mask: BigInt throws.
const TEST: &str = "block $general
  block $number_case (result (ref $Number))
    local.get $value br_on_cast $number_case anyref (ref $Number)
    drop br $general
  end
  struct.get $Number $value INT32
  local.get $mask i32.and return
end
local.get $value local.get $mask f64.convert_i32_s call $new_number call $fs_bit_and
ref.cast (ref $Number) struct.get $Number $value i32.trunc_sat_f64_s";

/// `$cell` is what `fs_symbol_cell` returned. Only the TDZ checks of the
/// mask's constants run in between, so a property is still the live one.
/// An unchanged value keeps its box, as in `fs_bit_or`; bits tell -0 from 0.
const UPDATE: &str = "block $general
  block $property_case (result (ref $Property))
    local.get $cell br_on_cast $property_case anyref (ref $Property)
    drop br $general
  end
  local.tee $property struct.get $Property $value ref.cast (ref $Number) local.tee $old
  struct.get $Number $value INT32
  local.get $mask OPERATION f64.convert_i32_s local.tee $updated i64.reinterpret_f64
  local.get $number i64.reinterpret_f64 i64.eq
  if local.get $old return end
  local.get $property local.get $updated call $new_number local.tee $result
  struct.set $Property $value
  local.get $result return
end
local.get $cell local.get $mask f64.convert_i32_s call $new_number call GENERIC local.set $result
local.get $target local.get $key local.get $result call $set_property_or_array_value
local.get $result";

/// Add the helpers that `used` (`jawsm::SYMBOL_*`) names and the unit lacks.
pub(crate) fn install(module: &mut WatModule, used: u8) {
    if used == 0 { return; }
    let mut add = |bit: u8, name: &str, params: &[(&str, T)], result: Option<T>, locals: &[(&str, T)], body: &dyn Fn() -> String| {
        if used & bit != 0 && module.get_function(name).is_none() {
            crate::ecmascript::raw(module, name, params, result, locals, &body());
        }
    };
    let property = [("$target", T::Anyref), ("$key", T::Anyref)];
    let store_params = [("$target", T::Anyref), ("$key", T::Anyref), ("$value", T::Anyref)];
    let lookup = [
        ("$object", T::r#ref("$Object")), ("$cold", T::r#ref("$Interner")), ("$symbol", T::r#ref("$Symbol")),
        ("$entries", T::r#ref("$SymPropertyEntriesArray")), ("$entry", T::r#ref("$SymPropertyMapEntry")),
        ("$index", T::I32), ("$property", T::r#ref("$Property")), ("$value", T::Anyref),
    ];
    let store_locals = [
        ("$object", T::r#ref("$Object")), ("$cold", T::r#ref("$Interner")), ("$symbol", T::r#ref("$Symbol")),
        ("$entries", T::r#ref("$SymPropertyEntriesArray")), ("$entry", T::r#ref("$SymPropertyMapEntry")),
        ("$index", T::I32), ("$property", T::r#ref("$Property")),
    ];
    add(jawsm::SYMBOL_READ, "fs_symbol_read", &property, Some(T::Anyref), &lookup,
        &|| LOOKUP.replace("FOUND", READ).replace("MISS", MISS_GET));
    add(jawsm::SYMBOL_CELL, "fs_symbol_cell", &property, Some(T::Anyref), &lookup,
        &|| LOOKUP.replace("FOUND", CELL).replace("MISS", MISS_GET));
    add(jawsm::SYMBOL_STORE, "fs_symbol_store", &store_params, None, &store_locals,
        &|| LOOKUP.replace("FOUND", STORE).replace("MISS", MISS_SET));
    add(jawsm::SYMBOL_TEST, "fs_symbol_test", &[("$value", T::Anyref), ("$mask", T::I32)], Some(T::I32),
        &[("$number", T::F64), ("$bits", T::I32)], &|| TEST.replace("INT32", INT32));
    for (bit, name, operation, generic) in [
        (jawsm::SYMBOL_AND, "fs_symbol_and", "i32.and", "$fs_bit_and"),
        (jawsm::SYMBOL_OR, "fs_symbol_or", "i32.or", "$fs_bit_or"),
        (jawsm::SYMBOL_XOR, "fs_symbol_xor", "i32.xor", "$fs_bit_xor"),
    ] {
        add(bit, name,
            &[("$target", T::Anyref), ("$key", T::Anyref), ("$cell", T::Anyref), ("$mask", T::I32)], Some(T::Anyref),
            &[("$property", T::r#ref("$Property")), ("$old", T::r#ref("$Number")), ("$number", T::F64),
              ("$bits", T::I32), ("$updated", T::F64), ("$result", T::Anyref)],
            &|| UPDATE.replace("INT32", INT32).replace("OPERATION", operation).replace("GENERIC", generic));
    }
}
