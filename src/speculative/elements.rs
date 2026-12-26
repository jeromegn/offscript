//! Guarded reads of an Array's dense elements.
//!
//! These are the checks of the interpreter's own fast path for `GetKey`
//! (src/tier0/runtime.rs). Holes, indices past the end, other receivers and
//! keys that are not array indices miss, and the interpreter then does the
//! complete read: it alone consults prototypes, getters and Proxies.
use super::{State, Value};
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W};

/// Leaves `object[key]` in the local of step `n`, or branches to
/// `$spec_deopt`. Nothing is kept between reads but the key's f64.
pub(super) fn get(
    f: &mut WatFunction,
    state: &mut State,
    out: &mut Vec<W>,
    object: Value,
    key: Value,
    n: u16,
) {
    let target = format!("$spec_v{n}");
    for (name, ty) in [
        (target.as_str(), T::Anyref),
        ("$spec_element_object", T::Anyref),
        ("$spec_element_array", T::ref_null("$Array")),
        ("$spec_element_number", T::F64),
        ("$spec_element_index", T::I32),
    ] {
        f.add_local_exact(name.to_owned(), ty);
    }
    object.boxed(out);
    out.push(W::local_set("$spec_element_object"));
    key.numeric(f, state, out);
    // -0 is index 0. NaN, fractions and negative numbers do not convert back.
    // An element is any value but the empty marker, which is the i31 3 in
    // boxed elements and one NaN in unboxed ones.
    out.push(W::Identifier(crate::allocator::flat_body(&format!(
        "local.tee $spec_element_number i32.trunc_sat_f64_u local.tee $spec_element_index
         f64.convert_i32_u local.get $spec_element_number f64.ne br_if $spec_deopt
         block $spec_element_case (result (ref $Array))
           local.get $spec_element_object br_on_cast $spec_element_case anyref (ref $Array)
           drop br $spec_deopt
         end
         local.tee $spec_element_array struct.get $Array $length
         local.get $spec_element_index i32.le_u br_if $spec_deopt
         block $spec_element_done
           block $spec_element_numbers (result (ref $F64Array))
             local.get $spec_element_array struct.get $Array $numbers
             br_on_non_null $spec_element_numbers
             local.get $spec_element_array struct.get $Array $array
             local.get $spec_element_index array.get $AnyrefArray local.tee {target}
             ref.test (ref i31)
             if
               local.get {target} ref.cast (ref i31) i31.get_u i32.const 3 i32.eq br_if $spec_deopt
             end
             br $spec_element_done
           end
           local.get $spec_element_index array.get $F64Array local.tee $spec_element_number
           i64.reinterpret_f64 i64.const 0x7ff4000000000001 i64.eq br_if $spec_deopt
           local.get $spec_element_number struct.new $Number local.set {target}
         end"
    ))));
}
