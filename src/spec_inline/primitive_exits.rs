//! Recover a cheap Boolean exit when a whole inline expansion would exhaust
//! the caller's budget. For example, a null/typeof chain may only inspect a
//! user property when the argument is an object. Evaluate a single path of
//! the already lowered body, requiring every executed operation to be pure.
//! Keep both the call guard and the ordinary direct fallback.

use super::{
    BAIL_LABEL, DIRECT_RESULT, DONE_LABEL, Inlined, Name, Nullable, T, W, is_immutable_caller_local,
};
use std::collections::HashMap;

#[derive(Clone, Copy)]
enum Value {
    // Only references passing the exact tests emitted by fast_exit.
    StringOrNumber,
    I32(i32),
    Boolean(bool),
}

struct Path {
    locals: HashMap<Name, Value>,
    stack: Vec<Value>,
    result: Option<bool>,
    tested: bool,
}

impl Path {
    /// True means the selected arm branches to the end of the call.
    fn evaluate(&mut self, list: &[W]) -> Option<bool> {
        use Value::*;
        for op in list {
            match op {
                W::LocalGet(name) => self.stack.push(*self.locals.get(name)?),
                W::LocalSet(name) if name == DIRECT_RESULT => {
                    let Boolean(val) = self.stack.pop()? else {
                        return None;
                    };
                    self.result = Some(val);
                }
                W::LocalSet(name) if name.starts_with("$fs_inl_") => {
                    self.locals.insert(name.clone(), self.stack.pop()?);
                }
                W::I32Const(n) => self.stack.push(I32(*n)),
                W::I32Eqz => {
                    let I32(n) = self.stack.pop()? else {
                        return None;
                    };
                    self.stack.push(I32(i32::from(n == 0)));
                }
                W::RefI31 => {
                    let I32(n @ (0 | 1)) = self.stack.pop()? else {
                        return None;
                    };
                    self.stack.push(Boolean(n != 0));
                }
                W::RefCast(T::Ref(ty, Nullable::False)) if ty == "i31" => {
                    if !matches!(self.stack.last(), Some(Boolean(_))) {
                        return None;
                    }
                }
                W::I31GetU | W::I31GetS => {
                    let Boolean(b) = self.stack.pop()? else {
                        return None;
                    };
                    self.stack.push(I32(i32::from(b)));
                }
                W::Call(name) => {
                    let b = match super::predicate_name(name.as_str()) {
                        "$fs_typeof_is" | "$fs_local_typeof_is" => {
                            let I32(n) = self.stack.pop()? else {
                                return None;
                            };
                            let StringOrNumber = self.stack.pop()? else {
                                return None;
                            };
                            if !matches!(n, 0 | 1 | 2 | 5 | 6 | 7) {
                                return None;
                            }
                            self.tested = true;
                            false
                        }
                        "$fs_is_immediate" | "$fs_local_is_immediate" => {
                            let I32(_) = self.stack.pop()? else {
                                return None;
                            };
                            let StringOrNumber = self.stack.pop()? else {
                                return None;
                            };
                            false
                        }
                        "$fs_typeof_is_object"
                        | "$fs_local_typeof_is_object"
                        | "$fs_typeof_is_function"
                        | "$fs_local_typeof_is_function"
                        | "$fs_typeof_is_undefined"
                        | "$fs_local_typeof_is_undefined"
                        | "$fs_loose_nullish"
                        | "$fs_local_loose_nullish"
                        | "$is_null"
                        | "$is_null_or_undefined"
                        | "$is_boolean" => {
                            let StringOrNumber = self.stack.pop()? else {
                                return None;
                            };
                            self.tested = true;
                            false
                        }
                        "$cast_ref_to_i32_bool" | "$fs_local_cast_ref_to_i32_bool" => {
                            let Boolean(b) = self.stack.pop()? else {
                                return None;
                            };
                            b
                        }
                        _ => return None,
                    };
                    self.stack.push(I32(i32::from(b)));
                }
                W::Drop => {
                    self.stack.pop()?;
                }
                W::If { then, r#else } => {
                    let I32(test) = self.stack.pop()? else {
                        return None;
                    };
                    if !self.stack.is_empty() {
                        return None;
                    }
                    let selected = if test != 0 {
                        Some(then)
                    } else {
                        r#else.as_ref()
                    };
                    if let Some(arm) = selected
                        && self.evaluate(&arm.borrow())?
                    {
                        return Some(true);
                    }
                }
                W::Br(label) if label == DONE_LABEL && self.stack.is_empty() => return Some(true),
                // Unsupported code, a trap or a bail-out on this path always
                // leaves the complete call intact.
                _ => return None,
            }
        }
        self.stack.is_empty().then_some(false)
    }
}

pub(super) fn fast_exit(body: &[W], arg: &[W]) -> Option<Inlined> {
    let [W::LocalGet(name)] = arg else {
        return None;
    };
    if !is_immutable_caller_local(name) {
        return None;
    }
    let mut path = Path {
        locals: HashMap::from([(name.clone(), Value::StringOrNumber)]),
        stack: Vec::new(),
        result: None,
        tested: false,
    };
    path.evaluate(body)?;
    if !path.tested {
        return None;
    }
    let result = path.result?;
    const HIT: &str = "$fs_inl_primitive_hit";
    let tests = vec![
        W::local_get(name),
        W::ref_test(T::r#ref("$StaticString")),
        W::BrIf(HIT.into()),
        W::local_get(name),
        W::ref_test(T::r#ref("$String")),
        W::BrIf(HIT.into()),
        W::local_get(name),
        W::ref_test(T::r#ref("$Number")),
        W::I32Eqz,
        W::BrIf(BAIL_LABEL.into()),
    ];
    let body = vec![
        W::block(HIT, super::Signature::default(), tests),
        W::i32_const(i32::from(result)),
        W::RefI31,
        W::local_set(DIRECT_RESULT),
    ];
    Some(Inlined {
        added_insns: crate::global_records::instruction_count(&body),
        body,
        locals: Default::default(),
        check_budget: true,
    })
}
