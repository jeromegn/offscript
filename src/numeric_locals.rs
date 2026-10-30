//! Keep proven JS Numbers in f64 locals and on the operand stack.
//!
//! This is a representation pass, not a change to JS coercion. Captured cells,
//! parameters, arrays and unknown calls retain the generic ABI. A greatest
//! fixed point proves that every write to a promoted local is numeric; a
//! separate, conservative definite-assignment check preserves `undefined` on
//! paths that read a var before initializing it. No facts flow out of blocks.
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
};

use crate::addition_pairs::{Helper as PairHelper, Repr};
use anyhow::{Result, bail, ensure};
use tarnik_ast::{
    InstructionsList, TypeDefinition, WasmType as T, WatFunction, WatInstruction as W, WatModule,
};

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub functions: usize,
    pub skipped: usize,
    pub skipped_reasons: BTreeMap<String, usize>,
    pub locals: usize,
    pub shared_box_locals: usize,
    pub arithmetic: usize,
    pub comparisons: usize,
    pub indices: usize,
    pub integer_conversions: usize,
    pub removed_boxes: usize,
    pub unboxed_sums: usize,
    /// Operations whose operands are all proven Numbers (no guard).
    pub direct: usize,
    /// Functions given a typed entry from TypeScript parameter hints.
    pub hinted_functions: usize,
    /// Instructions those typed entries copied.
    pub hinted_instructions: usize,
}

#[derive(Clone, Copy)]
struct Value {
    number: bool,
    producer: usize,
    addition: Option<(&'static str, [Repr; 2])>,
}

struct Pass<'a> {
    calls: &'a BTreeMap<String, (usize, usize)>,
    structs: &'a BTreeMap<String, usize>,
    numbers: &'a BTreeSet<String>,
    unboxed: &'a BTreeSet<String>,
    bad: BTreeSet<String>,
    rewrite: bool,
    needed: BTreeSet<(String, u8)>,
    needed_bitwise: BTreeSet<(String, u8)>,
    needed_pairs: BTreeSet<PairHelper>,
    additions: bool,
    stats: Stats,
    returns: usize,
    sharing: Sharing,
    /// Hinted parameters of a typed entry, held as `(ref $Number)`. Their
    /// presence also lets a successful `ref.cast (ref $Number)` prove a
    /// Number; only typed entries introduce such casts into a body.
    boxed: Option<&'a BTreeSet<String>>,
}

#[derive(Default)]
struct Sharing {
    property_values: BTreeSet<String>,
    copies: BTreeSet<(String, String)>,
}

impl Sharing {
    fn connected(mut self) -> BTreeSet<String> {
        loop {
            let previous = self.property_values.len();
            for (a, b) in &self.copies {
                if self.property_values.contains(a) || self.property_values.contains(b) {
                    self.property_values.extend([a.clone(), b.clone()]);
                }
            }
            if previous == self.property_values.len() {
                return self.property_values;
            }
        }
    }
}

pub(crate) fn operation(name: &str) -> Option<W> {
    Some(match name {
        "$add" => W::F64Add,
        "$sub" => W::F64Sub,
        "$mul" => W::F64Mul,
        "$div" => W::F64Div,
        "$less_than" => W::F64Lt,
        "$less_than_or_equal" => W::F64Le,
        "$greater_than" => W::F64Gt,
        "$greater_than_or_equal" => W::F64Ge,
        "$strict_equal" | "$loose_equal" => W::F64Eq,
        "$strict_not_equal" | "$loose_not_equal" => W::F64Ne,
        _ => return None,
    })
}

/// Compiled binary bitwise operators: the i32 operation and the conversion of
/// its 32-bit result. `$fs_bit_ushr` produces an unsigned result.
fn bitwise(name: &str) -> Option<(W, W)> {
    Some(match name {
        "$fs_bit_and" => (W::I32And, W::F64ConvertI32S),
        "$fs_bit_or" => (W::I32Or, W::F64ConvertI32S),
        "$fs_bit_xor" => (W::I32Xor, W::F64ConvertI32S),
        "$fs_bit_shl" => (W::I32Shl, W::F64ConvertI32S),
        "$fs_bit_shr" => (W::I32ShrS, W::F64ConvertI32S),
        "$fs_bit_ushr" => (W::I32ShrU, W::F64ConvertI32U),
        _ => return None,
    })
}

/// A bitwise result is a Number unless both converted operands are BigInts;
/// a proven Number operand rules that out, and `>>>` never returns a BigInt.
fn bitwise_number(name: &str, args: &[Value]) -> bool {
    (bitwise(name).is_some() && (name == "$fs_bit_ushr" || args.iter().any(|v| v.number)))
        || (name == "$fs_bit_not" && args[0].number)
}

fn bitwise_helper_name(name: &str, mask: u8) -> String {
    format!("$fs_unboxed_{}_{mask}", name.trim_start_matches('$'))
}

fn numeric_result(name: &str) -> bool {
    matches!(name, "$sub" | "$mul" | "$div")
}

fn arithmetic(name: &str) -> bool {
    numeric_result(name) || name == "$add"
}

fn helper_name(name: &str, mask: u8) -> String {
    format!("$fs_unboxed_{}_{mask}", name.trim_start_matches('$'))
}

impl Pass<'_> {
    // Deliberately whitelist the instructions understood by the analysis.
    // Unsupported control flow (including exception/suspension machinery)
    // leaves the entire function on its existing path.
    fn arity(&self, w: &W) -> Result<(usize, usize)> {
        Ok(match w {
            W::Call(n) => *self
                .calls
                .get(n)
                .ok_or_else(|| anyhow::anyhow!("unknown call {n}"))?,
            W::StructNew(n) => (
                *self
                    .structs
                    .get(n)
                    .ok_or_else(|| anyhow::anyhow!("unknown struct {n}"))?,
                1,
            ),
            W::LocalGet(_)
            | W::GlobalGet(_)
            | W::RefNull(_)
            | W::RefFunc(_)
            | W::I32Const(_)
            | W::I64Const(_)
            | W::F32Const(_)
            | W::F64Const(_)
            | W::F64Inf
            | W::F64NegInf
            | W::F64Nan => (0, 1),
            W::LocalSet(_) | W::GlobalSet(_) | W::Drop | W::BrIf(_) | W::Throw(_) => (1, 0),
            W::Return => (self.returns, 0),
            W::LocalTee(_)
            | W::RefCast(_)
            | W::RefTest(_)
            | W::StructGet(_, _)
            | W::ArrayLen
            | W::RefI31
            | W::I31GetS
            | W::I31GetU
            | W::I32Eqz
            | W::F64Neg
            | W::F64Floor
            | W::F64Trunc
            | W::I64ExtendI32S
            | W::I32WrapI64
            | W::F64ConvertI32S
            | W::F64ConvertI32U
            | W::F64ConvertI64S
            | W::F64ConvertI64U
            | W::I32TruncF64S
            | W::I32TruncF64U
            | W::I64TruncF64S
            | W::I64TruncF64U => (1, 1),
            W::StructSet(_, _) => (2, 0),
            W::ArrayNew(_)
            | W::ArrayGet(_)
            | W::ArrayGetU(_)
            | W::RefEq
            | W::I32Eq
            | W::I32Ne
            | W::I32And
            | W::I32Or
            | W::I32Xor
            | W::I32Shl
            | W::I32ShrS
            | W::I32ShrU
            | W::I32Add
            | W::I32Sub
            | W::I32Mul
            | W::F64Add
            | W::F64Sub
            | W::F64Mul
            | W::F64Div
            | W::F64Eq
            | W::F64Ne
            | W::F64Lt
            | W::F64Le
            | W::F64Gt
            | W::F64Ge => (2, 1),
            W::ArrayNewFixed(_, n) => (*n as usize, 1),
            W::ArraySet(_) => (3, 0),
            W::Nop | W::Empty | W::Br(_) => (0, 0),
            W::Try { .. } => bail!("exception handling"),
            _ => bail!(
                "unsupported {}",
                format!("{w:?}").split(['(', ' ', '{']).next().unwrap()
            ),
        })
    }

    fn unbox(&mut self, value: Value, groups: &mut [InstructionsList]) {
        assert!(value.number);
        let producer = &mut groups[value.producer];
        if producer.last() == Some(&W::call("$new_number")) {
            producer.pop();
            self.stats.removed_boxes += 1;
        } else if self.boxed.is_some()
            && (producer.last() == Some(&W::ref_cast(T::r#ref("$Number")))
                || matches!(producer.as_slice(), [W::LocalGet(name)]
                    if self.boxed.is_some_and(|boxed| boxed.contains(name))))
        {
            producer.push(W::struct_get("$Number", "$value"));
        } else {
            producer.extend([
                W::ref_cast(T::r#ref("$Number")),
                W::struct_get("$Number", "$value"),
            ]);
        }
    }

    fn representation(&mut self, value: Value, groups: &mut [InstructionsList]) -> Repr {
        if value.number {
            self.unbox(value, groups);
            Repr::Number
        } else if let Some((operation, inputs)) = value.addition {
            // This value has one stack consumer, which accepts the pair. No
            // actual operation or operand evaluation moves from its old site.
            let helper = PairHelper {
                operation: operation.into(),
                inputs,
                split_result: true,
            };
            assert!(matches!(groups[value.producer].as_slice(), [W::Call(_)]));
            groups[value.producer] = vec![W::call(helper.name())];
            self.needed_pairs.insert(helper);
            self.stats.unboxed_sums += 1;
            Repr::Sum
        } else {
            Repr::Boxed
        }
    }

    fn list(&mut self, input: &[W], mut assigned: BTreeSet<String>) -> Result<InstructionsList> {
        let mut stack = Vec::<Value>::new();
        // Keep each producer's output together. A later numeric consumer can
        // remove its box without moving operands, calls, tees or side effects.
        let mut groups = Vec::<InstructionsList>::new();
        for w in input {
            let block = match w {
                W::Block {
                    label,
                    signature,
                    instructions,
                } => {
                    ensure!(
                        signature.params.is_empty() && signature.result.is_none(),
                        "block values"
                    );
                    ensure!(stack.is_empty(), "live stack across block");
                    Some(W::Block {
                        label: label.clone(),
                        signature: signature.clone(),
                        instructions: Rc::new(RefCell::new(
                            self.list(&instructions.borrow(), assigned.clone())?,
                        )),
                    })
                }
                W::Loop {
                    label,
                    instructions,
                } => {
                    ensure!(stack.is_empty(), "live stack across loop");
                    Some(W::Loop {
                        label: label.clone(),
                        instructions: Rc::new(RefCell::new(
                            self.list(&instructions.borrow(), assigned.clone())?,
                        )),
                    })
                }
                W::If { then, r#else } => {
                    ensure!(stack.len() == 1, "live stack across if");
                    stack.pop();
                    Some(W::r#if(
                        self.list(&then.borrow(), assigned.clone())?,
                        r#else
                            .as_ref()
                            .map(|list| self.list(&list.borrow(), assigned.clone()))
                            .transpose()?,
                    ))
                }
                _ => None,
            };
            if let Some(block) = block {
                groups.push(vec![block]);
                continue;
            }
            let (takes, produces) = self.arity(w)?;
            ensure!(
                stack.len() >= takes && produces <= 1,
                "unsupported operand stack"
            );
            let args = stack.split_off(stack.len() - takes);
            if !self.rewrite {
                let assignment = |value: &Value| match groups[value.producer].first() {
                    Some(W::LocalGet(name)) if name.starts_with("$assigned-") => Some(name.clone()),
                    _ => None,
                };
                match w {
                    W::Call(name)
                        if matches!(
                            name.as_str(),
                            "$set_property_or_array_value"
                                | "$set_property"
                                | "$set_property_value"
                        ) =>
                    {
                        if let Some(name) = args.last().and_then(assignment) {
                            self.sharing.property_values.insert(name);
                        }
                    }
                    W::LocalSet(name) | W::LocalTee(name) if name.starts_with("$assigned-") => {
                        if let Some(source) = assignment(&args[0]) {
                            self.sharing.copies.insert((source, name.clone()));
                        }
                    }
                    _ => {}
                }
            }
            let mut code = vec![w.clone()];
            let mut number = false;
            let mut addition = None;
            let mut alias_producer = None;
            match w {
                W::LocalGet(name) => {
                    number = self.numbers.contains(name);
                    if number && !assigned.contains(name) {
                        self.bad.insert(name.clone());
                    }
                    if self.rewrite && self.unboxed.contains(name) {
                        code.push(W::call("$new_number"));
                    }
                }
                // A proven JS Number is a $Number: the type test is known, so the
                // value is never boxed for it (the box is removed, not read).
                W::RefTest(T::Ref(name, _)) if self.rewrite && name == "$Number" && args[0].number => {
                    self.unbox(args[0], &mut groups);
                    code = vec![W::Drop, W::I32Const(1)];
                }
                W::LocalSet(name) | W::LocalTee(name) => {
                    if !args[0].number {
                        self.bad.insert(name.clone());
                    }
                    assigned.insert(name.clone());
                    number = args[0].number;
                    if self.rewrite && self.unboxed.contains(name) {
                        self.unbox(args[0], &mut groups);
                        if matches!(w, W::LocalTee(_)) {
                            code.push(W::call("$new_number"));
                        }
                    }
                }
                W::Call(name) => {
                    number = matches!(name.as_str(), "$new_number" | "$ToNumber")
                        || (name == "$div" && args.iter().any(|value| value.number))
                        || (matches!(name.as_str(), "$sub" | "$mul")
                            && args.iter().any(|v| v.number))
                        || (name == "$add" && args.iter().all(|v| v.number))
                        || (name == "$ToNumeric" && args[0].number)
                        || (matches!(name.as_str(), "$increment_number" | "$decrement_number")
                            && args[0].number)
                        || bitwise_number(name, &args);
                    if self.rewrite && name == "$ToNumeric" && args[0].number {
                        // ToNumeric is identity on a proven Number. Keep its
                        // original producer so downstream unboxing can still
                        // eliminate the input box as it did before updates.
                        code.clear();
                        alias_producer = Some(args[0].producer);
                    } else if self.rewrite
                        && let Some((operation, conversion)) = bitwise(name)
                        && args.iter().any(|v| v.number)
                    {
                        let mask = u8::from(args[0].number) | (u8::from(args[1].number) << 1);
                        if mask == 3 {
                            // Proven Numbers need neither the type checks nor
                            // ToNumeric: convert each operand where it is
                            // produced, keeping evaluation order.
                            for value in &args {
                                self.unbox(*value, &mut groups);
                                groups[value.producer].push(W::call("$fs_number_to_int32"));
                            }
                            code = vec![operation, conversion, W::call("$new_number")];
                            self.stats.integer_conversions += 2;
                            self.stats.direct += 1;
                        } else {
                            for value in args.iter().filter(|v| v.number) {
                                self.unbox(*value, &mut groups);
                            }
                            self.needed_bitwise.insert((name.clone(), mask));
                            code = vec![
                                W::call(bitwise_helper_name(name, mask)),
                                W::call("$new_number"),
                            ];
                            self.stats.integer_conversions += 1;
                        }
                        self.stats.arithmetic += 1;
                    } else if self.rewrite && name == "$fs_bit_not" && args[0].number {
                        self.unbox(args[0], &mut groups);
                        groups[args[0].producer].push(W::call("$fs_number_to_int32"));
                        code = vec![
                            W::I32Const(-1),
                            W::I32Xor,
                            W::F64ConvertI32S,
                            W::call("$new_number"),
                        ];
                        self.stats.integer_conversions += 1;
                        self.stats.direct += 1;
                        self.stats.arithmetic += 1;
                    } else if self.rewrite && name == "$ToInt32" && args[0].number {
                        // The proof already establishes a JS Number, so ToNumber
                        // cannot invoke user code. Retain the exact integer
                        // conversion while eliminating its input box.
                        self.unbox(args[0], &mut groups);
                        code = vec![W::call("$fs_number_to_int32")];
                        self.stats.integer_conversions += 1;
                        self.stats.direct += 1;
                    } else if self.rewrite
                        && operation(name).is_some()
                        && (self.additions
                            || !matches!(name.as_str(), "$sub" | "$mul")
                            || args.iter().any(|v| v.number))
                    {
                        let representations = [
                            self.representation(args[0], &mut groups),
                            self.representation(args[1], &mut groups),
                        ];
                        let mask = u8::from(args[0].number) | (u8::from(args[1].number) << 1);
                        if representations.contains(&Repr::Sum) {
                            let helper = PairHelper {
                                operation: name.clone(),
                                inputs: representations,
                                split_result: false,
                            };
                            code = vec![W::call(helper.name())];
                            self.needed_pairs.insert(helper);
                            if number {
                                code.push(W::call("$new_number"));
                            }
                            if arithmetic(name) {
                                self.stats.arithmetic += 1;
                            } else {
                                self.stats.comparisons += 1;
                            }
                        } else if mask != 0 {
                            if mask == 3 {
                                code = vec![operation(name).unwrap()];
                                if !arithmetic(name) {
                                    code.push(W::RefI31);
                                }
                                self.stats.direct += 1;
                            } else {
                                self.needed.insert((name.clone(), mask));
                                code = vec![W::call(helper_name(name, mask))];
                            }
                            if number {
                                code.push(W::call("$new_number"));
                            }
                            if arithmetic(name) {
                                self.stats.arithmetic += 1;
                            } else {
                                self.stats.comparisons += 1;
                            }
                        }
                        if self.additions && !number {
                            let pending = match name.as_str() {
                                "$add" => Some("$add"),
                                "$sub" => Some("$sub"),
                                "$mul" => Some("$mul"),
                                _ => None,
                            };
                            if let Some(pending) = pending {
                                addition = Some((pending, representations));
                            }
                        }
                    } else if self.rewrite
                        && number
                        && matches!(name.as_str(), "$increment_number" | "$decrement_number")
                    {
                        self.unbox(args[0], &mut groups);
                        code = vec![
                            W::F64Const(1.0),
                            if name == "$increment_number" {
                                W::F64Add
                            } else {
                                W::F64Sub
                            },
                            W::call("$new_number"),
                        ];
                        self.stats.arithmetic += 1;
                        self.stats.direct += 1;
                    } else if self.rewrite
                        && matches!(
                            name.as_str(),
                            "$get_property_or_array_value" | "$set_property_or_array_value"
                        )
                        && args[1].number
                    {
                        self.unbox(args[1], &mut groups);
                        code = vec![W::call(if name == "$get_property_or_array_value" {
                            "$fs_get_numeric_index"
                        } else {
                            "$fs_set_numeric_index"
                        })];
                        self.stats.indices += 1;
                        self.stats.direct += 1;
                    }
                }
                W::Drop if self.rewrite && args[0].number => self.unbox(args[0], &mut groups),
                W::RefCast(ty) if self.boxed.is_some() && *ty == T::r#ref("$Number") => {
                    number = true;
                }
                _ => {}
            }
            let producer = alias_producer.unwrap_or(groups.len());
            groups.push(code);
            if produces == 1 {
                stack.push(Value {
                    number,
                    producer,
                    addition,
                });
            }
            // Do not derive initialization facts from unreachable instructions.
            // Blocks never export facts, so conditional branches need no merge.
            if matches!(w, W::Br(_) | W::Return | W::Throw(_)) {
                ensure!(stack.is_empty(), "branch with live values");
                assigned.clear();
            }
        }
        ensure!(stack.is_empty(), "implicit result");
        Ok(groups.into_iter().flatten().collect())
    }
}

fn helper(name: &str, mask: u8) -> WatFunction {
    let mut function = WatFunction::new(helper_name(name, mask).trim_start_matches('$'));
    for (i, arg) in ["$a", "$b"].iter().enumerate() {
        function.add_param(
            *arg,
            &if mask & (1 << i) != 0 {
                T::F64
            } else {
                T::Anyref
            },
        );
    }
    let numeric = numeric_result(name);
    function.add_result(if numeric {
        T::F64
    } else if name == "$add" {
        T::Anyref
    } else {
        T::I31Ref
    });
    let mut checks = Vec::new();
    let mut fast = Vec::new();
    let mut slow = Vec::new();
    for (i, arg) in ["$a", "$b"].iter().enumerate() {
        fast.push(W::local_get(*arg));
        slow.push(W::local_get(*arg));
        if mask & (1 << i) == 0 {
            if !checks.is_empty() {
                checks.extend([
                    W::local_get(*arg),
                    W::ref_test(T::r#ref("$Number")),
                    W::I32And,
                ]);
            } else {
                checks.extend([W::local_get(*arg), W::ref_test(T::r#ref("$Number"))]);
            }
            fast.extend([
                W::ref_cast(T::r#ref("$Number")),
                W::struct_get("$Number", "$value"),
            ]);
        } else {
            slow.push(W::call("$new_number"));
        }
    }
    fast.push(operation(name).unwrap());
    if name == "$add" {
        fast.push(W::call("$new_number"));
    } else if !numeric {
        fast.push(W::RefI31);
    }
    fast.push(W::Return);
    slow.push(W::call(name));
    if numeric {
        slow.extend([
            W::ref_cast(T::r#ref("$Number")),
            W::struct_get("$Number", "$value"),
        ]);
    }
    slow.push(W::Return);
    function.add_instructions(checks);
    function.add_instruction(W::r#if(fast, None));
    function.add_instructions(slow);
    function
}

/// A bitwise operator with one proven Number operand (an f64 parameter). The
/// other operand is tested; the general helper handles a non-Number, and its
/// result is a Number because the proven operand is not a BigInt.
fn bitwise_helper(name: &str, mask: u8) -> WatFunction {
    let (operation, conversion) = bitwise(name).unwrap();
    let mut function = WatFunction::new(bitwise_helper_name(name, mask).trim_start_matches('$'));
    let params = ["$a", "$b"];
    for (i, arg) in params.iter().enumerate() {
        function.add_param(
            *arg,
            &if mask & (1 << i) != 0 {
                T::F64
            } else {
                T::Anyref
            },
        );
    }
    function.add_result(T::F64);
    let boxed = params[usize::from(mask & 1 != 0)];
    let mut fast = Vec::new();
    let mut slow = Vec::new();
    for (i, arg) in params.iter().enumerate() {
        fast.push(W::local_get(*arg));
        slow.push(W::local_get(*arg));
        if mask & (1 << i) == 0 {
            fast.extend([
                W::ref_cast(T::r#ref("$Number")),
                W::struct_get("$Number", "$value"),
            ]);
        } else {
            slow.push(W::call("$new_number"));
        }
        fast.push(W::call("$fs_number_to_int32"));
    }
    fast.extend([operation, conversion, W::Return]);
    slow.extend([
        W::call(name),
        W::ref_cast(T::r#ref("$Number")),
        W::struct_get("$Number", "$value"),
    ]);
    function.add_instructions(vec![W::local_get(boxed), W::ref_test(T::r#ref("$Number"))]);
    function.add_instruction(W::r#if(fast, None));
    function.add_instructions(slow);
    function
}

fn integer_conversion_helper(module: &WatModule) -> Result<WatFunction> {
    let original = module.get_function("ToInt32").unwrap();
    let body = original.body.borrow();
    let prefix = [
        W::local_get("$target"),
        W::call("$ToNumber"),
        W::struct_get("$Number", "$value"),
        W::local_set("$value"),
    ];
    ensure!(
        original.params == [(Some("$target".into()), T::Anyref)]
            && original.results == [T::I32]
            && original.locals.get("$value") == Some(&T::F64)
            && body.starts_with(&prefix),
        "ToInt32 conversion contract changed"
    );
    // Derive the helper from the actual runtime conversion instead of maintaining
    // another copy of its modulo, truncation, and nonfinite-value logic. The
    // generic helper remains unchanged, with no extra call on its slow path.
    let mut helper = WatFunction::new("fs_number_to_int32");
    helper.add_param("$value", &T::F64);
    helper.add_result(T::I32);
    for (name, ty) in &original.locals {
        if name != "$value" {
            helper.add_local_exact(name, ty.clone());
        }
    }
    helper.add_instructions(body[prefix.len()..].to_vec());
    Ok(helper)
}

// Numeric specializations may cast a slow result only when an operand is
// proven Number; a BigInt/Number pair must throw, not reach that cast.
// `bigints` has bit 0 (1) set where `$arg1` is known to be a BigInt and bit 1
// (2) where `$arg2` is.
fn check_numeric_returns(
    input: &[W],
    number_calls: &[&str],
    bigint_returns: &[&str],
    bigints: u8,
) -> Result<()> {
    let test = |arg: &str| [W::local_get(arg), W::ref_test(T::r#ref("$BigInt"))];
    // `ref_test!(arg1, BigInt) && ref_test!(arg2, BigInt)` as a value: the
    // wasm! macro's short-circuit lowering.
    let both = [
        W::local_get("$arg1"),
        W::ref_test(T::r#ref("$BigInt")),
        W::local_tee("$logical-result"),
        W::r#if(
            vec![
                W::local_get("$arg2"),
                W::ref_test(T::r#ref("$BigInt")),
                W::local_set("$logical-result"),
            ],
            None,
        ),
        W::local_get("$logical-result"),
    ];
    for (i, w) in input.iter().enumerate() {
        match w {
            W::Return => ensure!(
                i > 0
                    && (number_calls.iter().any(|name| input[i - 1] == W::call(*name))
                        || (bigints == 3
                            && bigint_returns.iter().any(|name| input[i - 1] == W::call(*name)))),
                "numeric runtime result changed"
            ),
            W::If { then, r#else } => {
                // A specialized slow path may cast its result to Number only
                // because a BigInt result requires *both* converted operands
                // to be BigInts. Fail closed if that guard changes. As an
                // `if` condition, the macro tests one operand per nested `if`.
                let before = &input[..i];
                let mut known = bigints;
                if before.ends_with(&test("$arg1")) {
                    known |= 1;
                }
                if before.ends_with(&test("$arg2")) {
                    known |= 2;
                }
                if before.ends_with(&both) {
                    known = 3;
                }
                check_numeric_returns(&then.borrow(), number_calls, bigint_returns, known)?;
                if let Some(other) = r#else {
                    check_numeric_returns(&other.borrow(), number_calls, bigint_returns, bigints)?;
                }
            }
            W::Block { .. } | W::Loop { .. } | W::Try { .. } | W::ReturnCall(_) => {
                bail!("numeric runtime control flow changed")
            }
            _ => {}
        }
    }
    Ok(())
}

// A bitwise result may be cast to Number when an operand is a proven Number
// (or the operator is `>>>`): BigInt results need two BigInt operands.
fn check_bitwise_runtime(module: &WatModule) -> Result<()> {
    let body = |name: &str| {
        module
            .get_function(name)
            .map(|f| f.body.borrow().clone())
            .ok_or_else(|| anyhow::anyhow!("missing {name}"))
    };
    check_numeric_returns(
        &body("fs_bitwise")?,
        &["$new_number"],
        &["$fs_bigint_bitwise", "$fs_bigint_shift"],
        0,
    )?;
    ensure!(
        matches!(body("fs_bitwise")?.last(), Some(W::Throw(_))),
        "bitwise runtime fallthrough changed"
    );
    for name in ["and", "or", "xor", "shl", "shr"] {
        let helper = body(&format!("fs_bit_{name}"))?;
        check_numeric_returns(&helper, &["$new_number", "$fs_bitwise"], &[], 0)?;
    }
    // `>>>` throws for two BigInts, so the general helper returns a Number.
    let ushr = body("fs_bit_ushr")?;
    check_numeric_returns(&ushr, &["$new_number", "$fs_bitwise"], &[], 0)?;
    let bitwise = body("fs_bitwise")?;
    let unsigned_bigint = bitwise.iter().any(|w| matches!(w, W::If { then, .. }
        if then.borrow().iter().any(|w| matches!(w, W::If { .. }))));
    ensure!(unsigned_bigint, "bitwise runtime control flow changed");
    // With a Number operand, `~` returns before its BigInt path.
    let not = body("fs_bit_not")?;
    let guard = [W::local_get("$arg1"), W::ref_test(T::r#ref("$Number"))];
    ensure!(
        not.starts_with(&guard)
            && matches!(&not[guard.len()], W::If { then, r#else: None }
                if then.borrow().ends_with(&[W::call("$new_number"), W::Return])),
        "bitwise not runtime changed"
    );
    Ok(())
}

/// One function's analysis and rewrite.
struct Outcome {
    output: InstructionsList,
    numbers: BTreeSet<String>,
    unboxed: BTreeSet<String>,
    stats: Stats,
    needed: BTreeSet<(String, u8)>,
    needed_bitwise: BTreeSet<(String, u8)>,
    needed_pairs: BTreeSet<PairHelper>,
}

impl Outcome {
    /// Work the rewrite removed: unguarded operations, eliminated boxes and
    /// unboxed locals.
    fn score(&self) -> usize {
        self.stats.direct + self.stats.removed_boxes + self.unboxed.len()
    }
}

struct Context<'a> {
    calls: &'a BTreeMap<String, (usize, usize)>,
    structs: &'a BTreeMap<String, usize>,
    additions: bool,
}

impl Context<'_> {
    fn pass<'b>(
        &'b self,
        numbers: &'b BTreeSet<String>,
        unboxed: &'b BTreeSet<String>,
        rewrite: bool,
        returns: usize,
        boxed: Option<&'b BTreeSet<String>>,
    ) -> Pass<'b> {
        Pass {
            calls: self.calls,
            structs: self.structs,
            numbers,
            unboxed,
            bad: BTreeSet::new(),
            rewrite,
            needed: BTreeSet::new(),
            needed_bitwise: BTreeSet::new(),
            needed_pairs: BTreeSet::new(),
            additions: self.additions,
            stats: Stats::default(),
            returns,
            sharing: Sharing::default(),
            boxed,
        }
    }

    /// Find the numeric locals of a body and rewrite it. `boxed` names
    /// hinted parameters of a typed entry: proven Numbers that keep their
    /// incoming box, so generic uses need no new allocation.
    fn analyze(
        &self,
        locals: &tarnik_ast::IndexMap<String, T>,
        returns: usize,
        input: &[W],
        boxed: Option<&BTreeSet<String>>,
    ) -> std::result::Result<Outcome, String> {
        let mut numbers: BTreeSet<_> = locals
            .iter()
            .filter(|(name, ty)| **ty == T::Anyref || boxed.is_some_and(|b| b.contains(*name)))
            .map(|(n, _)| n.clone())
            .collect();
        let sharing = loop {
            let (bad, sharing) = {
                let mut analysis = self.pass(&numbers, &numbers, false, returns, boxed);
                analysis
                    .list(input, BTreeSet::new())
                    .map_err(|error| error.to_string())?;
                (analysis.bad, analysis.sharing)
            };
            let previous = numbers.len();
            numbers.retain(|n| !bad.contains(n));
            if numbers.len() == previous {
                break sharing;
            }
        };
        // JAWSM's assignment-result temporaries feeding property stores need
        // a box anyway. Preserve it along their copy chain so the expression
        // result can share it. Purely numeric compound assignments still use
        // f64 storage. Numeric facts are independent of this storage choice.
        let shared = sharing.connected();
        let unboxed: BTreeSet<_> = numbers
            .iter()
            .filter(|name| !shared.contains(*name) && !boxed.is_some_and(|b| b.contains(*name)))
            .cloned()
            .collect();
        let (output, stats, needed, needed_bitwise, needed_pairs) = {
            let mut rewrite = self.pass(&numbers, &unboxed, true, returns, boxed);
            let output = rewrite
                .list(input, BTreeSet::new())
                .map_err(|error| error.to_string())?;
            (
                output,
                rewrite.stats,
                rewrite.needed,
                rewrite.needed_bitwise,
                rewrite.needed_pairs,
            )
        };
        Ok(Outcome {
            output,
            numbers,
            unboxed,
            stats,
            needed,
            needed_bitwise,
            needed_pairs,
        })
    }
}

/// Numeric locals for each translated function. With type hints (docs/
/// typescript-hints.md), also typed entries for hinted Number parameters.
pub(crate) fn optimize(
    module: &mut WatModule,
    names: &[String],
    additions: bool,
    hints: &HashMap<String, crate::type_hints::FunctionHint>,
) -> Result<Stats> {
    if additions {
        crate::addition_pairs::check_runtime(module)?;
    }
    for name in ["sub", "mul", "div"] {
        let f = module.get_function(name).unwrap();
        let bigint_return = match name {
            "sub" => Some("$fs_bigint_sub"),
            "mul" => Some("$fs_bigint_mul"),
            "div" => Some("$fs_bigint_div"),
            _ => None,
        };
        check_numeric_returns(
            &f.body.borrow(),
            &["$new_number"],
            bigint_return.as_slice(),
            0,
        )?;
        if let Some(helper) = bigint_return {
            ensure!(
                module
                    .get_function(helper.trim_start_matches('$'))
                    .unwrap()
                    .results
                    == [T::r#ref("$BigInt")],
                "BigInt arithmetic must return a nonnull BigInt"
            );
        }
        ensure!(
            matches!(f.body.borrow().last(), Some(W::Throw(_))),
            "numeric runtime fallthrough changed"
        );
    }
    check_bitwise_runtime(module)?;
    let calls = module
        .all_functions()
        .iter()
        .map(|f| (format!("${}", f.name), (f.params.len(), f.results.len())))
        .collect();
    let mut structs = BTreeMap::new();
    for definition in &module.types {
        let types = match definition {
            TypeDefinition::Type(n, t) => vec![(n, t)],
            TypeDefinition::Rec(ts) => ts.iter().map(|(n, t)| (n, t)).collect(),
        };
        for (name, ty) in types {
            if let T::Struct(fields) = ty {
                structs.insert(name.clone(), fields.len());
            }
        }
    }
    let mut stats = Stats::default();
    let mut needed = BTreeSet::new();
    let mut needed_bitwise = BTreeSet::new();
    let mut needed_pairs = BTreeSet::new();

    let context = Context {
        calls: &calls,
        structs: &structs,
        additions,
    };
    for name in names {
        let Some(function) = module.get_function_mut(name) else {
            continue;
        };
        let input = function.body.borrow().clone();
        let mut outcome = match context.analyze(
            &function.locals,
            function.results.len(),
            &input,
            None,
        ) {
            Ok(outcome) => outcome,
            Err(reason) => {
                *stats.skipped_reasons.entry(reason).or_default() += 1;
                stats.skipped += 1;
                continue;
            }
        };
        if let Some(hint) = hints.get(name)
            && let Some(typed) = crate::type_hints::specialize(function, hint)
        {
            let mut locals = function.locals.clone();
            locals.extend(typed.locals.iter().cloned());
            // The typed copy must do strictly better than a plain copy of
            // the body would: compare its share of the work with the plain
            // analysis of the same code.
            if let Ok(specialized) = context.analyze(
                &locals,
                function.results.len(),
                &typed.body,
                Some(&typed.boxed),
            ) && specialized.score() > 2 * outcome.score()
            {
                stats.hinted_functions += 1;
                stats.hinted_instructions += typed.copied;
                function.locals = locals;
                outcome = specialized;
            }
        }
        stats.functions += 1;
        add_stats(&mut stats, &outcome);
        function.set_body(outcome.output);
        for name in &outcome.unboxed {
            function.locals.insert(name.clone(), T::F64);
        }
        needed.extend(outcome.needed);
        needed_bitwise.extend(outcome.needed_bitwise);
        needed_pairs.extend(outcome.needed_pairs);
    }
    for (name, mask) in needed {
        module.add_function(helper(&name, mask));
    }
    for helper in needed_pairs {
        module.add_function(helper.function());
    }
    for (name, mask) in needed_bitwise {
        module.add_function(bitwise_helper(&name, mask));
    }
    if stats.integer_conversions != 0 {
        module.add_function(integer_conversion_helper(module)?);
    }
    Ok(stats)
}

fn add_stats(stats: &mut Stats, outcome: &Outcome) {
    stats.locals += outcome.unboxed.len();
    stats.shared_box_locals += outcome.numbers.len() - outcome.unboxed.len();
    stats.arithmetic += outcome.stats.arithmetic;
    stats.comparisons += outcome.stats.comparisons;
    stats.indices += outcome.stats.indices;
    stats.integer_conversions += outcome.stats.integer_conversions;
    stats.removed_boxes += outcome.stats.removed_boxes;
    stats.unboxed_sums += outcome.stats.unboxed_sums;
    stats.direct += outcome.stats.direct;
}
