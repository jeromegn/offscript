//! Guarded integer and unary operations on Numbers, and the `length` of an
//! Array or a string.
use super::{State, Value};
use crate::tier0::speculation::{Bit, Unary};
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

/// The runtime's address of the property key `length`.
pub(super) fn length_key(module: &WatModule) -> Option<i32> {
    let name: Vec<u8> = "length".encode_utf16().flat_map(u16::to_le_bytes).collect();
    i32::try_from(module.data_offset_of(&name)?).ok()
}

/// Leaves the value's int32 on the stack, or branches to `$spec_deopt` unless
/// it is a Number: any other operand may convert, throw or be a BigInt.
fn int32(f: &mut WatFunction, state: &mut State, out: &mut Vec<W>, value: Value) {
    if let Value::Literal(x) = value
        && f64::from(x as i32) == x
    {
        out.push(W::i32_const(x as i32));
        return;
    }
    value.numeric(f, state, out);
    out.push(W::call("$fs_number_int32"));
}

fn set(f: &mut WatFunction, out: &mut Vec<W>, n: u16) {
    let target = format!("$spec_v{n}");
    f.add_local_exact(target.clone(), T::F64);
    out.push(W::local_set(target));
}

pub(super) fn bits(
    f: &mut WatFunction,
    state: &mut State,
    out: &mut Vec<W>,
    op: Bit,
    left: Value,
    right: Value,
    n: u16,
) {
    int32(f, state, out, left);
    int32(f, state, out, right);
    // Wasm takes a shift count modulo 32, as JavaScript does.
    out.push(match op {
        Bit::And => W::I32And,
        Bit::Or => W::I32Or,
        Bit::Xor => W::I32Xor,
        Bit::Shl => W::I32Shl,
        Bit::Shr => W::I32ShrS,
        Bit::Ushr => W::I32ShrU,
    });
    out.push(if op == Bit::Ushr {
        W::F64ConvertI32U
    } else {
        W::F64ConvertI32S
    });
    set(f, out, n);
}

pub(super) fn unary(
    f: &mut WatFunction,
    state: &mut State,
    out: &mut Vec<W>,
    op: Unary,
    value: Value,
    n: u16,
) {
    match op {
        Unary::Int32 | Unary::Uint32 => {
            int32(f, state, out, value);
            out.push(if op == Unary::Uint32 {
                W::F64ConvertI32U
            } else {
                W::F64ConvertI32S
            });
        }
        _ => {
            value.numeric(f, state, out);
            match op {
                Unary::Negate => out.push(W::F64Neg),
                Unary::Increment => out.extend([W::f64_const(1.0), W::F64Add]),
                Unary::Decrement => out.extend([W::f64_const(1.0), W::F64Sub]),
                _ => {}
            }
        }
    }
    set(f, out, n);
}

/// The `length` of the Array or string `object`, for the `Get` at `pc`. An
/// Array's own `length` is never an accessor, and a string's is immutable.
pub(super) fn length(
    f: &mut WatFunction,
    state: &mut State,
    out: &mut Vec<W>,
    object: Value,
    pc: u32,
    record: &str,
    n: u16,
) {
    let target = format!("$spec_v{n}");
    f.add_local_exact(target.clone(), T::F64);
    let Some(key) = state.length else {
        out.push(W::br("$spec_deopt"));
        return;
    };
    f.add_local_exact("$spec_element_array", T::ref_null("$Array"));
    object.boxed(out);
    out.push(W::local_set("$spec_acc"));
    // The plan saw only that the name begins like `length`.
    out.push(W::Identifier(crate::allocator::flat_body(&format!(
        "local.get {record} i32.load offset={} i32.const {key} i32.ne br_if $spec_deopt
         local.get $spec_acc ref.test (ref $Array)
         if
           local.get $spec_acc ref.cast (ref $Array) local.tee $spec_element_array
           struct.get $Array $length
           local.get $spec_element_array struct.get $Array $sparse_tail i32.add
           f64.convert_i32_u local.set {target}
         else
           local.get $spec_acc ref.test (ref $StaticString)
           if
             local.get $spec_acc ref.cast (ref $StaticString)
             struct.get $StaticString $length f64.convert_i32_u local.set {target}
           else
             local.get $spec_acc ref.test (ref $String) i32.eqz br_if $spec_deopt
             local.get $spec_acc ref.cast (ref $String)
             struct.get $String $length f64.convert_i32_u local.set {target}
           end
         end",
        pc + 1
    ))));
}
