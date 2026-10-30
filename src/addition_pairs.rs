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
        let mut condition = self.inputs[0].check("$a");
        condition.extend(self.inputs[1].check("$b"));
        condition.push(W::I32And);
        let mut fast = self.inputs[0].number("$a");
        fast.extend(self.inputs[1].number("$b"));
        fast.push(crate::numeric_locals::operation(&self.operation).unwrap());
        if self.split_result {
            fast.push(W::ref_null_any());
        } else if dynamic_arithmetic && !guaranteed_number {
            fast.push(W::call("$new_number"));
        } else if !numeric {
            fast.push(W::RefI31);
        }
        fast.push(W::Return);
        function.add_instructions(condition);
        function.add_instruction(W::r#if(fast, None));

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

pub(crate) fn check_runtime(module: &WatModule) -> Result<()> {
    fn returns(input: &[W]) -> Result<()> {
        for (index, w) in input.iter().enumerate() {
            match w {
                W::Return => ensure!(
                    index > 0
                        && matches!(&input[index - 1], W::Call(name) if name == "$new_number" || name == "$fs_concat_string_values" || name == "$fs_bigint_add"),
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
        ("fs_bigint_add", "$BigInt"),
    ] {
        ensure!(
            module.get_function(name).unwrap().results == vec![T::r#ref(ty)],
            "addition must return a nonnull Number, String, or BigInt"
        );
    }
    Ok(())
}
