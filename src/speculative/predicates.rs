//! Tests that never run JavaScript, whatever their operands: strict equality,
//! `== null`, `typeof` and `!`. They have no guard and no exit. Each leaves
//! its result in an i32 local, so a branch on it needs no boxed Boolean.
use super::Value;
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W};

/// `typeof`'s kind for "function" (FS_TYPEOF_* in the runtime).
pub(super) const FUNCTION: u8 = 5;

/// A word of the record at `$record`, `offset` bytes in.
pub(super) fn operand(record: &str, offset: u32) -> W {
    raw(&format!("local.get {record} i32.load offset={offset}"))
}

/// Moves the i32 on the stack to the local of step `n`.
pub(super) fn flag(f: &mut WatFunction, out: &mut Vec<W>, negate: bool, n: u16) {
    if negate {
        out.push(W::I32Eqz);
    }
    let target = format!("$spec_v{n}");
    f.add_local_exact(target.clone(), T::I32);
    out.push(W::local_set(target));
}

/// Tests the value on the stack.
pub(super) fn type_is(f: &mut WatFunction, out: &mut Vec<W>, kind: u8, negate: bool, n: u16) {
    out.extend([W::i32_const(kind.into()), W::call("$fs_typeof_is")]);
    flag(f, out, negate, n);
}

pub(super) fn equal(
    f: &mut WatFunction,
    out: &mut Vec<W>,
    left: Value,
    right: Value,
    negate: bool,
    n: u16,
) {
    match (left, right) {
        (Value::Undefined, other) | (other, Value::Undefined) => {
            other.boxed(out);
            out.push(is_null());
        }
        (Value::Tag(tag), other) | (other, Value::Tag(tag)) => {
            other.boxed(out);
            out.extend([W::i32_const(tag), W::call("$fs_is_immediate")]);
        }
        _ => match (unboxed(left), unboxed(right)) {
            (Some(left), Some(right)) => out.extend([left, right, W::F64Eq]),
            (Some(number), None) => return equal_number(f, out, right, number, negate, n),
            (None, Some(number)) => return equal_number(f, out, left, number, negate, n),
            (None, None) => {
                left.boxed(out);
                right.boxed(out);
                out.extend([W::call("$strict_equal"), W::I31GetU]);
            }
        },
    }
    flag(f, out, negate, n);
}

/// `value === number`, without boxing the number. False for other types.
fn equal_number(
    f: &mut WatFunction,
    out: &mut Vec<W>,
    value: Value,
    number: W,
    negate: bool,
    n: u16,
) {
    let target = format!("$spec_v{n}");
    f.add_local_exact(target.clone(), T::I32);
    out.extend([W::i32_const(negate.into()), W::local_set(target.clone())]);
    value.boxed(out);
    out.push(W::ref_test(T::r#ref("$Number")));
    let mut then = Vec::new();
    value.boxed(&mut then);
    then.extend([
        W::ref_cast(T::r#ref("$Number")),
        W::struct_get("$Number", "$value"),
        number,
        if negate { W::F64Ne } else { W::F64Eq },
        W::local_set(target),
    ]);
    out.push(W::r#if(then, None));
}

/// The value as an f64, if it is known to be a Number.
fn unboxed(value: Value) -> Option<W> {
    match value {
        Value::Literal(x) => Some(W::f64_const(x)),
        Value::Double(n) => Some(W::local_get(format!("$spec_v{n}"))),
        _ => None,
    }
}

fn is_null() -> W {
    W::Identifier("ref.is_null\n".into())
}

fn raw(body: &str) -> W {
    W::Identifier(crate::allocator::flat_body(body))
}
