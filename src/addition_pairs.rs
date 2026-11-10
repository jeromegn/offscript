//! Internal, non-escaping representation for a dynamic arithmetic result.
//!
//! `(number, null)` is a Number; `(0, other)` is a nonnull String or BigInt.
//! The checked arithmetic runtime contracts permit this encoding. An element
//! read (`Repr::Element`, src/element_reads.rs) uses the same pair for any
//! value, with undefined as a private marker that `$fs_element_value` maps back.
//! Unknown input values (including JS undefined/null) retain their boxed ABI.
//! Each addition still executes before later operands are evaluated; only its
//! result allocation is removed. Helpers materialize values on slow paths.
use anyhow::{Result, bail, ensure};
use tarnik_ast::{InstructionsList, WasmType as T, WatFunction, WatInstruction as W, WatModule};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Repr {
    Boxed,
    Number,
    Sum,
    /// A typed call's `(number, value)` result (docs/typescript-hints.md):
    /// a Number when `value` is the tag object, otherwise `value` itself,
    /// which may be any JS value, including `undefined`.
    Tagged,
    /// An element read's split result (src/element_reads.rs): a Number when
    /// `other` is null, otherwise `other`, with undefined as a private marker.
    Element,
    /// A pair local's value (src/numeric_locals.rs): a Number when `other`
    /// is null or a Number box (holding the same value, kept so that generic
    /// reads need no new box), otherwise `other`, with undefined as the
    /// element marker.
    Lazy,
}

/// The struct type of the one object that marks a `Tagged` number.
pub(crate) const NUMBER_TAG_TYPE: &str = "$fs_number_tag";
/// That object.
pub(crate) const NUMBER_TAG: &str = "$fs_number_tag_value";

impl Repr {
    fn code(self) -> char {
        match self {
            Self::Boxed => 'r',
            Self::Number => 'n',
            Self::Sum => 's',
            Self::Tagged => 't',
            Self::Element => 'e',
            Self::Lazy => 'l',
        }
    }

    fn add_params(self, function: &mut WatFunction, name: &str) {
        function.add_param(
            name,
            &if self == Self::Boxed {
                T::Anyref
            } else {
                T::F64
            },
        );
        if matches!(self, Self::Sum | Self::Tagged | Self::Element | Self::Lazy) {
            function.add_param(format!("{name}_other"), &T::Anyref);
        }
    }

    fn check(self, name: &str) -> InstructionsList {
        match self {
            Self::Boxed => vec![W::local_get(name), W::ref_test(T::r#ref("$Number"))],
            Self::Number => vec![W::I32Const(1)],
            Self::Sum | Self::Element => vec![
                W::local_get(format!("{name}_other")),
                W::ref_test(T::NullRef),
            ],
            Self::Tagged => vec![
                W::local_get(format!("{name}_other")),
                W::ref_test(T::r#ref(NUMBER_TAG_TYPE)),
            ],
            Self::Lazy => vec![
                W::local_get(format!("{name}_other")),
                W::ref_test(T::ref_null("$Number")),
            ],
        }
    }

    fn number(self, name: &str) -> InstructionsList {
        let mut code = vec![W::local_get(name)];
        if self == Self::Boxed {
            code.extend([
                W::ref_cast(T::r#ref("$Number")),
                W::struct_get("$Number", "$value"),
            ]);
        }
        code
    }

    fn boxed(self, name: &str) -> InstructionsList {
        match self {
            Self::Boxed => vec![W::local_get(name)],
            Self::Number => vec![W::local_get(name), W::call("$new_number")],
            Self::Lazy => {
                // A Number's box, when the pair keeps one, is the value.
                let other = format!("{name}_other");
                vec![
                    W::local_get(&other),
                    W::ref_test(T::NullRef),
                    W::r#if(
                        vec![W::local_get(name), W::call("$new_number"), W::local_set("$boxed")],
                        Some(vec![
                            W::local_get(&other),
                            W::call("$fs_element_value"),
                            W::local_set("$boxed"),
                        ]),
                    ),
                    W::local_get("$boxed"),
                ]
            }
            Self::Sum | Self::Tagged | Self::Element => {
                let mut code = self.check(name);
                let mut other = vec![W::local_get(format!("{name}_other"))];
                if self == Self::Element {
                    other.push(W::call("$fs_element_value"));
                }
                other.push(W::local_set("$boxed"));
                code.push(W::r#if(
                    vec![
                        W::local_get(name),
                        W::call("$new_number"),
                        W::local_set("$boxed"),
                    ],
                    Some(other),
                ));
                code.push(W::local_get("$boxed"));
                code
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Helper {
    pub operation: String,
    pub inputs: [Repr; 2],
    pub split_result: bool,
}

impl Helper {
    pub fn name(&self) -> String {
        format!(
            "$fs_pair_{}_{}{}_{}",
            self.operation.trim_start_matches('$'),
            self.inputs[0].code(),
            self.inputs[1].code(),
            if self.split_result { "split" } else { "value" }
        )
    }

    pub fn function(&self) -> WatFunction {
        let mut function = WatFunction::new(self.name().trim_start_matches('$'));
        for (repr, name) in self.inputs.into_iter().zip(["$a", "$b"]) {
            repr.add_params(&mut function, name);
        }
        let numeric = matches!(self.operation.as_str(), "$sub" | "$mul" | "$div");
        let dynamic_arithmetic =
            matches!(self.operation.as_str(), "$add" | "$sub" | "$mul" | "$div");
        let guaranteed_number = numeric && self.inputs.contains(&Repr::Number);
        assert!(!self.split_result || dynamic_arithmetic);
        function.results = if self.split_result {
            vec![T::F64, T::Anyref]
        } else if guaranteed_number {
            vec![T::F64]
        } else if dynamic_arithmetic {
            vec![T::Anyref]
        } else {
            vec![T::I31Ref]
        };
        function.add_local_exact("$boxed", T::Anyref);
        function.add_local_exact("$result", T::Anyref);
        let mut fast = Vec::new();
        for (repr, name) in self.inputs.into_iter().zip(["$a", "$b"]) {
            if repr == Repr::Boxed {
                fast.push(W::local_get(format!("{name}_number")));
            } else {
                fast.extend(repr.number(name));
            }
        }
        fast.push(crate::numeric_locals::operation(&self.operation).unwrap());
        if self.split_result {
            fast.push(W::ref_null_any());
        } else if dynamic_arithmetic && !guaranteed_number {
            fast.push(W::call("$new_number"));
        } else if !numeric {
            fast.push(W::RefI31);
        }
        fast.push(W::Return);
        if self.inputs.contains(&Repr::Boxed) {
            // Retain each successful cast instead of testing both operands,
            // combining the booleans and casting the same references again.
            // Guards and field reads have no JS effects; every miss still
            // materializes both inputs for the original coercion fallback.
            let mut guarded = Vec::new();
            for (repr, name) in self.inputs.into_iter().zip(["$a", "$b"]) {
                if repr == Repr::Boxed {
                    function.add_local_exact(format!("{name}_number"), T::F64);
                    guarded.push(W::Identifier(crate::allocator::flat_body(&format!(
                        "block {name}_number_case (result (ref $Number))
                           local.get {name} br_on_cast {name}_number_case anyref (ref $Number)
                           drop br $fs_pair_miss
                         end struct.get $Number $value local.set {name}_number"
                    ))));
                } else if repr != Repr::Number {
                    guarded.extend(repr.check(name));
                    guarded.extend([W::I32Eqz, W::BrIf("$fs_pair_miss".into())]);
                }
            }
            guarded.extend(fast);
            function.add_instruction(W::block("$fs_pair_miss", Default::default(), guarded));
        } else {
            let mut condition = self.inputs[0].check("$a");
            condition.extend(self.inputs[1].check("$b"));
            condition.push(W::I32And);
            function.add_instructions(condition);
            function.add_instruction(W::r#if(fast, None));
        }

        // Materializing a Number has no JS effects. The original helper still
        // performs all observable conversions in its original order.
        function.add_instructions(self.inputs[0].boxed("$a"));
        function.add_instructions(self.inputs[1].boxed("$b"));
        function.add_instruction(W::call(&self.operation));
        if self.split_result {
            function.add_instructions(vec![
                W::local_tee("$result"),
                W::ref_test(T::r#ref("$Number")),
                W::r#if(
                    vec![
                        W::local_get("$result"),
                        W::ref_cast(T::r#ref("$Number")),
                        W::struct_get("$Number", "$value"),
                        W::ref_null_any(),
                        W::Return,
                    ],
                    None,
                ),
                W::F64Const(0.0),
                W::local_get("$result"),
            ]);
        } else if guaranteed_number {
            function.add_instructions(vec![
                W::ref_cast(T::r#ref("$Number")),
                W::struct_get("$Number", "$value"),
            ]);
        }
        function.add_instruction(W::Return);
        function
    }
}

impl Helper {
    /// This helper's fast path at a call site whose arguments are on the
    /// stack: they move to scratch locals (added to `locals` by name and
    /// type), the fast path runs when its checks pass, and the helper runs
    /// otherwise, with the same arguments. `None` for comparisons, whose
    /// result type has no defaultable local. A call costs more than the
    /// fast path itself (about 20 instructions of frame setup and checks):
    /// Wasmtime does not inline into large callers.
    pub fn inline(&self, locals: &mut std::collections::BTreeMap<String, T>) -> Option<InstructionsList> {
        let numeric = matches!(self.operation.as_str(), "$sub" | "$mul" | "$div");
        let dynamic_arithmetic =
            matches!(self.operation.as_str(), "$add" | "$sub" | "$mul" | "$div");
        if !dynamic_arithmetic {
            return None;
        }
        let guaranteed_number = numeric && self.inputs.contains(&Repr::Number);
        let mut params = WatFunction::new("inline");
        let mut names = Vec::new();
        for (repr, role) in self.inputs.into_iter().zip(["a", "b"]) {
            // Scratch names keep `{name}_other` for the companion, as the
            // checks spell it, and the type in the main name.
            let name = format!(
                "$fs_inline_{role}_{}",
                if repr == Repr::Boxed { 'r' } else { 'f' }
            );
            repr.add_params(&mut params, &name);
            names.push(name);
        }
        let results: Vec<(String, T)> = if self.split_result {
            vec![("$fs_inline_result_f".into(), T::F64), ("$fs_inline_result_r".into(), T::Anyref)]
        } else if guaranteed_number {
            vec![("$fs_inline_result_f".into(), T::F64)]
        } else {
            vec![("$fs_inline_result_r".into(), T::Anyref)]
        };
        let params: Vec<(String, T)> = params
            .params
            .iter()
            .map(|(name, ty)| (name.as_ref().unwrap().to_string(), ty.clone()))
            .collect();
        for (name, ty) in params.iter().chain(&results) {
            locals.insert(name.clone(), ty.clone());
        }
        let mut code: InstructionsList =
            params.iter().rev().map(|(name, _)| W::local_set(name.as_str())).collect();
        code.extend(self.inputs[0].check(&names[0]));
        code.extend(self.inputs[1].check(&names[1]));
        code.push(W::I32And);
        let mut fast = self.inputs[0].number(&names[0]);
        fast.extend(self.inputs[1].number(&names[1]));
        fast.push(crate::numeric_locals::operation(&self.operation).unwrap());
        if self.split_result {
            fast.push(W::ref_null_any());
        } else if !guaranteed_number {
            fast.push(W::call("$new_number"));
        }
        let mut slow: InstructionsList =
            params.iter().map(|(name, _)| W::local_get(name.as_str())).collect();
        slow.push(W::call(self.name()));
        for (name, _) in results.iter().rev() {
            fast.push(W::local_set(name.as_str()));
            slow.push(W::local_set(name.as_str()));
        }
        code.push(W::r#if(fast, Some(slow)));
        code.extend(results.iter().map(|(name, _)| W::local_get(name.as_str())));
        Some(code)
    }
}

/// A pair's box (src/numeric_locals.rs `pair_helpers`) at a call site,
/// `(number, other)` on the stack: a Number when `other` is null, boxed
/// here; otherwise `$fs_pair_local_box` gives `other` and `$fs_lazy_box`
/// runs (it maps the element marker). `$fs_lazy_box` leaves the box twice:
/// the value and the pair's new companion.
fn inline_box(name: &str, locals: &mut std::collections::BTreeMap<String, T>) -> InstructionsList {
    let lazy = name == "$fs_lazy_box";
    for (local, ty) in [
        ("$fs_inline_box_f", T::F64),
        ("$fs_inline_box_other", T::Anyref),
        ("$fs_inline_result_r", T::Anyref),
        ("$fs_inline_result_r2", T::Anyref),
    ] {
        if lazy || local != "$fs_inline_result_r2" {
            locals.insert(local.into(), ty);
        }
    }
    let mut fast = vec![W::local_get("$fs_inline_box_f"), W::StructNew("$Number".into()), W::local_set("$fs_inline_result_r")];
    let slow = if lazy {
        fast.extend([W::local_get("$fs_inline_result_r"), W::local_set("$fs_inline_result_r2")]);
        vec![
            W::local_get("$fs_inline_box_f"),
            W::local_get("$fs_inline_box_other"),
            W::call(name),
            W::local_set("$fs_inline_result_r2"),
            W::local_set("$fs_inline_result_r"),
        ]
    } else {
        vec![W::local_get("$fs_inline_box_other"), W::local_set("$fs_inline_result_r")]
    };
    let mut code = vec![
        W::local_set("$fs_inline_box_other"),
        W::local_set("$fs_inline_box_f"),
        W::local_get("$fs_inline_box_other"),
        W::ref_test(T::NullRef),
        W::r#if(fast, Some(slow)),
        W::local_get("$fs_inline_result_r"),
    ];
    if lazy {
        code.push(W::local_get("$fs_inline_result_r2"));
    }
    code
}

/// `$fs_get_numeric_index`'s dense Array hit (vendor/jawsm/src/wasm.rs) at
/// a call site, the target and an f64 index on the stack: an Array whose
/// elements are cells, an integral index below its length, and an element
/// that is not an i31 (holes are i31 3) give the element without a call.
/// Anything else calls the function, which repeats the checks.
fn inline_element(locals: &mut std::collections::BTreeMap<String, T>) -> InstructionsList {
    use tarnik_ast::{Nullable, Signature};
    let array = T::Ref("$Array".into(), Nullable::False);
    for (local, ty) in [
        ("$fs_inline_element_target", T::Anyref),
        ("$fs_inline_element_index", T::F64),
        ("$fs_inline_element_array", T::Ref("$Array".into(), Nullable::True)),
        ("$fs_inline_element_slot", T::I32),
        ("$fs_inline_result_r", T::Anyref),
    ] {
        locals.insert(local.into(), ty);
    }
    let miss = "$fs_element_miss";
    let hit = vec![
        W::local_get("$fs_inline_element_target"),
        W::ref_test(array.clone()),
        W::I32Eqz,
        W::br_if(miss),
        W::local_get("$fs_inline_element_target"),
        W::ref_cast(array),
        W::local_tee("$fs_inline_element_array"),
        W::struct_get("$Array", "$numbers"),
        W::ref_test(T::NullRef),
        W::I32Eqz,
        W::br_if(miss),
        // 0 <= index < length (false for NaN), then integral; the
        // truncation cannot trap in that range.
        W::local_get("$fs_inline_element_index"),
        W::F64Const(0.0),
        W::F64Ge,
        W::I32Eqz,
        W::br_if(miss),
        W::local_get("$fs_inline_element_index"),
        W::local_get("$fs_inline_element_array"),
        W::struct_get("$Array", "$length"),
        W::F64ConvertI32S,
        W::F64Lt,
        W::I32Eqz,
        W::br_if(miss),
        W::local_get("$fs_inline_element_index"),
        W::I32TruncF64S,
        W::local_tee("$fs_inline_element_slot"),
        W::F64ConvertI32S,
        W::local_get("$fs_inline_element_index"),
        W::F64Ne,
        W::br_if(miss),
        W::local_get("$fs_inline_element_array"),
        W::struct_get("$Array", "$array"),
        W::local_get("$fs_inline_element_slot"),
        W::array_get("$AnyrefArray"),
        W::local_tee("$fs_inline_result_r"),
        // Holes (i31 3) and undefined (null) both take the call.
        W::ref_test(T::I31Ref),
        W::br_if(miss),
        W::br("$fs_element_done"),
    ];
    vec![
        W::local_set("$fs_inline_element_index"),
        W::local_set("$fs_inline_element_target"),
        W::block(
            "$fs_element_done",
            Signature::default(),
            vec![
                W::block(miss, Signature::default(), hit),
                W::local_get("$fs_inline_element_target"),
                W::local_get("$fs_inline_element_index"),
                W::call("$fs_get_numeric_index"),
                W::local_set("$fs_inline_result_r"),
            ],
        ),
        W::local_get("$fs_inline_result_r"),
    ]
}

/// Replaces calls to `helpers` in `list` and its blocks with their inline
/// fast paths (`Helper::inline`). Rewritten blocks get new lists: unchanged
/// child lists may be shared with other bodies. Returns the new list when
/// anything changed.
/// Only inside a block labelled `typed_copy` unless `within`.
pub(crate) fn inline_calls(
    list: &[W],
    helpers: &std::collections::BTreeMap<String, Helper>,
    locals: &mut std::collections::BTreeMap<String, T>,
    count: &mut usize,
    within: bool,
    typed_copy: &str,
) -> Option<InstructionsList> {
    use std::{cell::RefCell, rc::Rc};
    let mut output: Option<InstructionsList> = None;
    for (index, instruction) in list.iter().enumerate() {
        // `call $box; return` and `call $pair_value; return` stay calls:
        // numeric returns (src/numeric_returns.rs) return their pair unboxed.
        let call = within && list.get(index + 1) != Some(&W::Return);
        let nested = |inner: &tarnik_ast::InstructionsListWrapped, count: &mut usize, locals: &mut std::collections::BTreeMap<String, T>, within: bool| {
            inline_calls(&inner.borrow(), helpers, locals, count, within, typed_copy).map(|new| Rc::new(RefCell::new(new)))
        };
        let replacement: Option<InstructionsList> = match instruction {
            W::Call(name) if call && (name == "$fs_pair_local_box" || name == "$fs_lazy_box") => {
                Some(inline_box(name.as_str(), locals))
            }
            W::Call(name) if call && name == "$fs_get_numeric_index" => Some(inline_element(locals)),
            W::Call(name) if call => helpers.get(name.as_str()).and_then(|helper| helper.inline(locals)),
            W::Block { label, signature, instructions } => {
                nested(instructions, count, locals, within || label == typed_copy).map(|instructions| {
                    vec![W::Block { label: label.clone(), signature: signature.clone(), instructions }]
                })
            }
            W::Loop { label, instructions } => nested(instructions, count, locals, within)
                .map(|instructions| vec![W::Loop { label: label.clone(), instructions }]),
            W::If { then, r#else } => {
                let new_then = nested(then, count, locals, within);
                let new_else = r#else.as_ref().and_then(|other| nested(other, count, locals, within));
                (new_then.is_some() || new_else.is_some()).then(|| {
                    vec![W::If {
                        then: new_then.unwrap_or_else(|| then.clone()),
                        r#else: new_else.or_else(|| r#else.clone()),
                    }]
                })
            }
            W::Try { try_block, catches, catch_all } => {
                let new_try = nested(try_block, count, locals, within);
                let new_catches: Vec<_> = catches.iter().map(|(_, body)| nested(body, count, locals, within)).collect();
                let new_all = catch_all.as_ref().and_then(|body| nested(body, count, locals, within));
                (new_try.is_some() || new_all.is_some() || new_catches.iter().any(Option::is_some)).then(|| {
                    vec![W::Try {
                        try_block: new_try.unwrap_or_else(|| try_block.clone()),
                        catches: catches
                            .iter()
                            .zip(new_catches)
                            .map(|((tag, body), new)| (tag.clone(), new.unwrap_or_else(|| body.clone())))
                            .collect(),
                        catch_all: new_all.or_else(|| catch_all.clone()),
                    }]
                })
            }
            _ => None,
        };
        match replacement {
            Some(code) => {
                if matches!(instruction, W::Call(_)) {
                    *count += 1;
                }
                output.get_or_insert_with(|| list[..index].to_vec()).extend(code);
            }
            None => {
                if let Some(output) = &mut output {
                    output.push(instruction.clone());
                }
            }
        }
    }
    output
}

pub(crate) fn check_runtime(module: &WatModule) -> Result<()> {
    fn returns(input: &[W]) -> Result<()> {
        for (index, w) in input.iter().enumerate() {
            match w {
                W::Return => ensure!(
                    index > 0
                        && matches!(&input[index - 1], W::Call(name) if name == "$new_number" || name == "$fs_concat_string_values" || name == "$fs_concat_number" || name == "$fs_bigint_add"),
                    "addition result contract changed"
                ),
                W::If { then, r#else } => {
                    returns(&then.borrow())?;
                    if let Some(other) = r#else {
                        returns(&other.borrow())?;
                    }
                }
                W::Block { .. } | W::Loop { .. } | W::Try { .. } | W::ReturnCall(_) => {
                    bail!("addition control flow changed")
                }
                _ => {}
            }
        }
        Ok(())
    }
    let add = module.get_function("add").unwrap();
    returns(&add.body.borrow())?;
    ensure!(
        matches!(add.body.borrow().last(), Some(W::Throw(_))),
        "addition fallthrough changed"
    );
    for (name, ty) in [
        ("new_number", "$Number"),
        ("fs_concat_string_values", "$String"),
        ("fs_concat_number", "$String"),
        ("fs_bigint_add", "$BigInt"),
    ] {
        ensure!(
            module.get_function(name).unwrap().results == vec![T::r#ref(ty)],
            "addition must return a nonnull Number, String, or BigInt"
        );
    }
    Ok(())
}
