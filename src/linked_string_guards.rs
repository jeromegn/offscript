//! Small primitive-string cases for units with an imported runtime.
use super::GUARD_TMP;
use std::collections::BTreeMap;
use tarnik_ast::{Globals, Name, WasmType as T, WatFunction, WatInstruction as W};

// Bound both the compiler's table and the emitted expansions per unit.
pub(super) const MAX_SITES: usize = 20;
pub(super) type EmptyReads = BTreeMap<String, Name>;

/// A module's top-level declaration or assignment may put a pooled empty
/// literal in a binding. Use this only to select sites. The generated guard
/// still compares the actual read against the immutable literal. A shadowed
/// binding or a different value takes the original operation.
pub(super) fn candidates(functions: &[&mut WatFunction], globals: &Globals) -> EmptyReads {
    let mut reads = EmptyReads::new();
    for function in functions {
        let body = function.body.borrow();
        for (at, op) in body.iter().enumerate() {
            let W::GlobalGet(value) = op else {
                continue;
            };
            if !value.starts_with("$fs_constant_string_") {
                continue;
            }
            let [
                W::LocalSet(set),
                W::LocalGet(_),
                key,
                W::LocalGet(load),
                rest @ ..,
            ] = &body[at + 1..]
            else {
                continue;
            };
            if set != load
                || !(matches!(rest, [W::Call(f), ..] if f=="$assign_variable")
                    || matches!(rest, [W::I32Const(_), _, W::Call(f), ..] if f=="$fs_declare_binding")
                    || matches!(rest, [W::I32Const(_), W::I32Const(_), W::RefI31, W::Call(f), ..] if f=="$fs_declare_binding"))
            {
                continue;
            }
            let Some(key) = key.data_identity() else {
                continue;
            };
            let Some(g) = globals.get(value.as_str()) else {
                continue;
            };
            if !g.mutable
                && g.ty == T::r#ref("$StaticString")
                && matches!(g.init.as_slice(), [_, W::I32Const(0), W::StructNew(t)] if t=="$StaticString")
            {
                let read = format!("{}{key}", crate::module_sites::CONSTANT_PREFIX);
                reads.insert(read, value.clone());
                if reads.len() == MAX_SITES {
                    return reads;
                }
            }
        }
    }
    reads
}

const PRIMITIVE: &str = "
    br_on_cast $done anyref (ref $String)
    br_on_cast $done anyref (ref $StaticString)";

// A non-string yields -1. It never compares equal to zero or fits below
// a nonnegative signed length limit when compared as unsigned.
const LENGTH: &str = "
    block $len (param anyref) (result i32)
      block $text (param anyref) (result (ref $String))
        block $literal (param anyref) (result (ref $StaticString))
          br_on_cast $text anyref (ref $String)
          br_on_cast $literal anyref (ref $StaticString)
          drop i32.const -1 br $len
        end
        struct.get $StaticString $length br $len
      end
      struct.get $String $length
    end";

// Keep the left operand on the stack until the chosen operation consumes
// it. The right operand has already been evaluated exactly once, including
// initialization checks and any cache miss.
fn empty_rhs(op: &str, result: &str, fast: &str, empty: &Name) -> String {
    format!(
        "block $done (param anyref anyref) (result {result})
           block $normal (param anyref anyref) (result anyref anyref)
             local.tee {GUARD_TMP}
             br_on_cast_fail $normal anyref (ref eq)
             global.get {empty} ref.eq
             if (param anyref) (result anyref) {fast} end
             local.get {GUARD_TMP}
           end
           call {op}
         end
         ref.null any local.set {GUARD_TMP}"
    )
}

pub(super) fn rewrite(
    out: &mut Vec<W>,
    op: &str,
    empty: Option<&Name>,
    used_tmp: &mut bool,
) -> bool {
    let text = match (op, empty) {
        ("$add", Some(lit)) => empty_rhs(op, "anyref", PRIMITIVE, lit),
        ("$fs_branch_fs_local_strict_equal", Some(lit)) => {
            empty_rhs(op, "i32", &format!("{LENGTH} i32.eqz br $done"), lit)
        }
        ("$fs_add_empty_string", _) => format!(
            "block $done (param anyref) (result anyref)
                {PRIMITIVE}
                call {op}
             end"
        ),
        ("$fs_concat_checked_operand", _) => {
            let Some(&W::I32Const(limit @ 0..)) = out.last() else {
                return false;
            };
            out.pop();
            format!(
                "local.tee {GUARD_TMP} {LENGTH}
                 i32.const {limit} i32.le_u
                 if (result anyref)
                    local.get {GUARD_TMP}
                 else
                    local.get {GUARD_TMP} i32.const {limit} call {op}
                 end
                 ref.null any local.set {GUARD_TMP}"
            )
        }
        _ => return false,
    };
    *used_tmp |= op != "$fs_add_empty_string";
    out.push(W::Identifier(crate::allocator::flat_body(&text)));
    true
}
