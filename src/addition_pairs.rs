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

    pub fn slow_name(&self) -> String {
        format!("{}_slow", self.name())
    }

    fn fast_body(&self, function: &mut WatFunction) {
        let numeric = matches!(self.operation.as_str(), "$sub" | "$mul" | "$div");
        let dynamic_arithmetic =
            matches!(self.operation.as_str(), "$add" | "$sub" | "$mul" | "$div");
        let guaranteed_number = numeric && self.inputs.contains(&Repr::Number);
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
        } else if self.inputs[0] == Repr::Number {
            function.add_instructions(self.inputs[1].check("$b"));
            function.add_instruction(W::r#if(fast, None));
        } else if self.inputs[1] == Repr::Number {
            function.add_instructions(self.inputs[0].check("$a"));
            function.add_instruction(W::r#if(fast, None));
        } else {
            let mut condition = self.inputs[0].check("$a");
            condition.extend(self.inputs[1].check("$b"));
            condition.push(W::I32And);
            function.add_instructions(condition);
            function.add_instruction(W::r#if(fast, None));
        }
    }

    fn init_signature(&self, name: &str) -> WatFunction {
        let mut function = WatFunction::new(name.trim_start_matches('$'));
        for (repr, param) in self.inputs.into_iter().zip(["$a", "$b"]) {
            repr.add_params(&mut function, param);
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
        function
    }

    fn slow_body(&self, function: &mut WatFunction) {
        let numeric = matches!(self.operation.as_str(), "$sub" | "$mul" | "$div");
        let guaranteed_number = numeric && self.inputs.contains(&Repr::Number);
        function.add_local_exact("$boxed", T::Anyref);
        if self.split_result {
            function.add_local_exact("$result", T::Anyref);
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
    }

    /// Compact fast-path wrapper that tail-calls `fallback` on a non-numeric
    /// miss, small enough for Cranelift to inline into callers.
    pub fn fast_wrapper(&self, fallback: &str) -> WatFunction {
        let mut function = self.init_signature(&self.name());
        self.fast_body(&mut function);
        let args: Vec<_> = function
            .params
            .iter()
            .map(|(n, _)| W::local_get(n.as_ref().unwrap()))
            .collect();
        function.add_instructions(args);
        function.add_instruction(W::return_call(fallback));
        function
    }

    /// Cold coercion fallback paired with `fast_wrapper`.
    pub fn slow_function(&self) -> WatFunction {
        let mut function = self.init_signature(&self.slow_name());
        self.slow_body(&mut function);
        function
    }

    /// Split fast-path entry + cold slow path so Cranelift inlines the hot
    /// numeric check in both whole-module and linked builds.
    pub fn function_pair(&self) -> (WatFunction, WatFunction) {
        (self.fast_wrapper(&self.slow_name()), self.slow_function())
    }
}

/// Split representation helper for unary numeric operations (`$ToNumeric`,
/// `$increment_number`, `$decrement_number`), whose result is always a
/// nonnull Number or BigInt (`Repr::Sum`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct UnaryHelper {
    pub operation: String,
    pub input: Repr,
    pub split_result: bool,
}

impl UnaryHelper {
    pub fn name(&self) -> String {
        format!(
            "$fs_pair_{}_{}_{}",
            self.operation.trim_start_matches('$'),
            self.input.code(),
            if self.split_result { "split" } else { "value" }
        )
    }

    pub fn slow_name(&self) -> String {
        format!("{}_slow", self.name())
    }

    fn init_signature(&self, name: &str) -> WatFunction {
        let mut function = WatFunction::new(name.trim_start_matches('$'));
        self.input.add_params(&mut function, "$a");
        function.results = if self.split_result {
            vec![T::F64, T::Anyref]
        } else {
            vec![T::Anyref]
        };
        function
    }

    fn fast_body(&self, function: &mut WatFunction) {
        let mut fast = if self.input == Repr::Boxed {
            vec![W::local_get("$a_number")]
        } else {
            self.input.number("$a")
        };
        match self.operation.as_str() {
            "$ToNumeric" => {}
            "$increment_number" => fast.extend([W::F64Const(1.0), W::F64Add]),
            "$decrement_number" => fast.extend([W::F64Const(1.0), W::F64Sub]),
            other => panic!("unsupported unary numeric pair helper {other}"),
        }
        if self.split_result {
            fast.push(W::ref_null_any());
        } else {
            fast.push(W::call("$new_number"));
        }
        fast.push(W::Return);
        if self.input == Repr::Boxed {
            function.add_local_exact("$a_number", T::F64);
            let mut guarded = vec![W::Identifier(crate::allocator::flat_body(
                "block $a_number_case (result (ref $Number))
                   local.get $a br_on_cast $a_number_case anyref (ref $Number)
                   drop br $fs_pair_miss
                 end struct.get $Number $value local.set $a_number",
            ))];
            guarded.extend(fast);
            function.add_instruction(W::block("$fs_pair_miss", Default::default(), guarded));
        } else {
            function.add_instructions(self.input.check("$a"));
            function.add_instruction(W::r#if(fast, None));
        }
    }

    fn slow_body(&self, function: &mut WatFunction) {
        function.add_local_exact("$boxed", T::Anyref);
        if self.split_result {
            function.add_local_exact("$result", T::Anyref);
        }
        function.add_instructions(self.input.boxed("$a"));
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
        }
        function.add_instruction(W::Return);
    }

    pub fn fast_wrapper(&self, fallback: &str) -> WatFunction {
        let mut function = self.init_signature(&self.name());
        self.fast_body(&mut function);
        let args: Vec<_> = function
            .params
            .iter()
            .map(|(n, _)| W::local_get(n.as_ref().unwrap()))
            .collect();
        function.add_instructions(args);
        function.add_instruction(W::return_call(fallback));
        function
    }

    pub fn slow_function(&self) -> WatFunction {
        let mut function = self.init_signature(&self.slow_name());
        self.slow_body(&mut function);
        function
    }

    pub fn function_pair(&self) -> (WatFunction, WatFunction) {
        (self.fast_wrapper(&self.slow_name()), self.slow_function())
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
        if self.inputs[0] == Repr::Number {
            code.extend(self.inputs[1].check(&names[1]));
        } else if self.inputs[1] == Repr::Number {
            code.extend(self.inputs[0].check(&names[0]));
        } else {
            code.extend(self.inputs[0].check(&names[0]));
            code.extend(self.inputs[1].check(&names[1]));
            code.push(W::I32And);
        }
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
        slow.push(W::call(self.slow_name()));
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

/// `$fs_element_split_index`'s fast hits inside loops of a typed copy,
/// `(target, index)` on the stack, leaving `(f64, anyref)` (`Repr::Element`):
/// numeric Arrays (`$F64Array`), boxed Number Arrays (`$AnyrefArray`), and
/// fixed-length Float32Array / Float64Array views (`$I32Array`, `$I64Array`,
/// `$LinearBytes`). Any other case calls `$fs_element_split_index`.
fn inline_element_split(locals: &mut std::collections::BTreeMap<String, T>) -> InstructionsList {
    use tarnik_ast::Signature;
    for (local, ty) in [
        ("$fs_inline_element_target", T::Anyref),
        ("$fs_inline_element_index", T::F64),
        ("$fs_inline_element_array", T::ref_null("$Array")),
        ("$fs_inline_element_slot", T::I32),
        ("$fs_inline_element_f", T::F64),
        ("$fs_inline_element_other", T::Anyref),
        ("$fs_inline_element_view", T::ref_null("$Uint8ArrayRecord")),
        ("$fs_inline_element_flags", T::I32),
        ("$fs_inline_element_storage", T::Anyref),
    ] {
        locals.insert(local.into(), ty);
    }
    const ARRAY_HOLE: i64 = 0x7FF4_0000_0000_0001;
    let hit = crate::allocator::flat_body(&format!(
        "local.get $fs_inline_element_index i32.trunc_sat_f64_s local.tee $fs_inline_element_slot
         f64.convert_i32_s local.get $fs_inline_element_index f64.ne br_if $fs_es_miss
         block $fs_es_not_array
           block $fs_es_arr (result (ref $Array))
             local.get $fs_inline_element_target br_on_cast $fs_es_arr anyref (ref $Array)
             drop br $fs_es_not_array
           end
           local.tee $fs_inline_element_array
           struct.get $Array $length local.get $fs_inline_element_slot i32.le_u br_if $fs_es_miss
           block $fs_es_boxed
             local.get $fs_inline_element_array ref.as_non_null
             struct.get $Array $numbers br_on_null $fs_es_boxed
             local.get $fs_inline_element_slot array.get $F64Array local.tee $fs_inline_element_f
             i64.reinterpret_f64 i64.const {ARRAY_HOLE} i64.eq br_if $fs_es_miss
             ref.null any local.set $fs_inline_element_other
             br $fs_es_done
           end
           block $fs_es_num (result (ref $Number))
             local.get $fs_inline_element_array ref.as_non_null
             struct.get $Array $array local.get $fs_inline_element_slot array.get $AnyrefArray
             br_on_cast $fs_es_num anyref (ref $Number)
             drop br $fs_es_miss
           end
           struct.get $Number $value local.set $fs_inline_element_f
           ref.null any local.set $fs_inline_element_other
           br $fs_es_done
         end
         block $fs_es_obj (result (ref $Object))
           local.get $fs_inline_element_target br_on_cast $fs_es_obj anyref (ref $Object)
           drop br $fs_es_miss
         end
         struct.get $Object $value
         block $fs_es_rec (param anyref) (result (ref $Uint8ArrayRecord))
           br_on_cast $fs_es_rec anyref (ref $Uint8ArrayRecord)
           drop br $fs_es_miss
         end
         local.tee $fs_inline_element_view
         struct.get $Uint8ArrayRecord $length_tracking local.tee $fs_inline_element_flags
         i32.const 777 i32.and br_if $fs_es_miss
         local.get $fs_inline_element_view ref.as_non_null
         struct.get $Uint8ArrayRecord $owner br_on_null $fs_es_miss
         struct.get $ArrayBufferRecord $storage local.set $fs_inline_element_storage
         local.get $fs_inline_element_flags i32.const 64 i32.and
         if
           local.get $fs_inline_element_slot
           local.get $fs_inline_element_view ref.as_non_null struct.get $Uint8ArrayRecord $byte_length
           i32.const 2 i32.shr_u i32.ge_u br_if $fs_es_miss
           block $fs_es_f32_not_gc
             block $fs_es_i32arr (result (ref $I32Array))
               local.get $fs_inline_element_storage br_on_cast $fs_es_i32arr anyref (ref $I32Array)
               drop br $fs_es_f32_not_gc
             end
             local.get $fs_inline_element_view ref.as_non_null struct.get $Uint8ArrayRecord $byte_offset
             i32.const 2 i32.shr_u local.get $fs_inline_element_slot i32.add
             array.get $I32Array f32.reinterpret_i32 f64.promote_f32 local.set $fs_inline_element_f
             ref.null any local.set $fs_inline_element_other
             br $fs_es_done
           end
           block $fs_es_f32_lin (result (ref $LinearBytes))
             local.get $fs_inline_element_storage br_on_cast $fs_es_f32_lin anyref (ref $LinearBytes)
             drop br $fs_es_miss
           end
           struct.get $LinearBytes $address
           local.get $fs_inline_element_view ref.as_non_null struct.get $Uint8ArrayRecord $byte_offset i32.add
           local.get $fs_inline_element_slot i32.const 2 i32.shl i32.add
           f32.load f64.promote_f32 local.set $fs_inline_element_f
           ref.null any local.set $fs_inline_element_other
           br $fs_es_done
         end
         local.get $fs_inline_element_flags i32.const 128 i32.and
         if
           local.get $fs_inline_element_slot
           local.get $fs_inline_element_view ref.as_non_null struct.get $Uint8ArrayRecord $byte_length
           i32.const 3 i32.shr_u i32.ge_u br_if $fs_es_miss
           block $fs_es_f64_not_gc
             block $fs_es_i64arr (result (ref $I64Array))
               local.get $fs_inline_element_storage br_on_cast $fs_es_i64arr anyref (ref $I64Array)
               drop br $fs_es_f64_not_gc
             end
             local.get $fs_inline_element_view ref.as_non_null struct.get $Uint8ArrayRecord $byte_offset
             i32.const 3 i32.shr_u local.get $fs_inline_element_slot i32.add
             array.get $I64Array f64.reinterpret_i64 local.set $fs_inline_element_f
             ref.null any local.set $fs_inline_element_other
             br $fs_es_done
           end
           block $fs_es_f64_lin (result (ref $LinearBytes))
             local.get $fs_inline_element_storage br_on_cast $fs_es_f64_lin anyref (ref $LinearBytes)
             drop br $fs_es_miss
           end
           struct.get $LinearBytes $address
           local.get $fs_inline_element_view ref.as_non_null struct.get $Uint8ArrayRecord $byte_offset i32.add
           local.get $fs_inline_element_slot i32.const 3 i32.shl i32.add
           f64.load local.set $fs_inline_element_f
           ref.null any local.set $fs_inline_element_other
           br $fs_es_done
         end"
    ));
    vec![
        W::local_set("$fs_inline_element_index"),
        W::local_set("$fs_inline_element_target"),
        W::block(
            "$fs_es_done",
            Signature::default(),
            vec![
                W::block("$fs_es_miss", Signature::default(), vec![W::Identifier(hit)]),
                W::local_get("$fs_inline_element_target"),
                W::local_get("$fs_inline_element_index"),
                W::call("$fs_element_split_index"),
                W::local_set("$fs_inline_element_other"),
                W::local_set("$fs_inline_element_f"),
            ],
        ),
        W::local_get("$fs_inline_element_f"),
        W::local_get("$fs_inline_element_other"),
    ]
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InlinePhase {
    All,
    Small,
    LoopSmall,
    Splits,
    Elements,
}

/// Inline only in-loop arithmetic/box pair calls inside large unhinted
/// functions whose size exceeds Cranelift's caller+callee inlining ceiling.
pub(crate) fn inline_loop_small(
    list: &[W],
    helpers: &std::collections::BTreeMap<String, Helper>,
    locals: &mut std::collections::BTreeMap<String, T>,
    count: &mut usize,
    budget: &mut usize,
) -> Option<InstructionsList> {
    let max_depth = max_loop_depth(list, true, 0, "");
    if max_depth == 0 || *budget == 0 {
        return None;
    }
    let mut current: Option<InstructionsList> = None;
    for target in (1..=max_depth).rev() {
        if *budget == 0 {
            break;
        }
        let source = current.as_deref().unwrap_or(list);
        if let Some(next) = inline_calls_depth(
            source,
            helpers,
            locals,
            count,
            true,
            0,
            Some(target),
            InlinePhase::LoopSmall,
            false,
            "",
            Some(budget),
        ) {
            current = Some(next);
        }
    }
    current
}

/// Replaces calls to `helpers` in `list` and its blocks with their inline
/// fast paths (`Helper::inline`). Rewritten blocks get new lists: unchanged
/// child lists may be shared with other bodies. Returns the new list when
/// anything changed.
/// Only inside a block labelled `typed_copy` unless `within`.
/// When `budget` is `Some`, speculative inlining runs in ROI order (cheap
/// arithmetic/box helpers first, then in-loop split element reads, then dense
/// element reads), deeper loops first within each tier, stopping once the
/// remaining estimated-byte budget is exhausted.
pub(crate) fn inline_calls(
    list: &[W],
    helpers: &std::collections::BTreeMap<String, Helper>,
    locals: &mut std::collections::BTreeMap<String, T>,
    count: &mut usize,
    within: bool,
    inline_splits: bool,
    typed_copy: &str,
    budget: Option<&mut usize>,
) -> Option<InstructionsList> {
    let Some(remaining) = budget else {
        return inline_calls_depth(
            list,
            helpers,
            locals,
            count,
            within,
            0,
            None,
            InlinePhase::All,
            inline_splits,
            typed_copy,
            None,
        );
    };
    let max_depth = max_loop_depth(list, within, 0, typed_copy);
    let mut current: Option<InstructionsList> = None;
    let phases: &[InlinePhase] = if inline_splits {
        &[InlinePhase::Small, InlinePhase::Splits, InlinePhase::Elements]
    } else {
        &[InlinePhase::Small, InlinePhase::Elements]
    };
    for &phase in phases {
        let min_depth = if phase == InlinePhase::Splits { 1 } else { 0 };
        for target in (min_depth..=max_depth).rev() {
            if *remaining == 0 {
                break;
            }
            let source = current.as_deref().unwrap_or(list);
            if let Some(next) = inline_calls_depth(
                source,
                helpers,
                locals,
                count,
                within,
                0,
                Some(target),
                phase,
                inline_splits,
                typed_copy,
                Some(remaining),
            ) {
                current = Some(next);
            }
        }
    }
    current
}

fn max_loop_depth(list: &[W], within: bool, depth: usize, typed_copy: &str) -> usize {
    let mut best = if within { depth } else { 0 };
    for instruction in list {
        match instruction {
            W::Block { label, instructions, .. } => {
                best = best.max(max_loop_depth(
                    &instructions.borrow(),
                    within || label == typed_copy,
                    depth,
                    typed_copy,
                ));
            }
            W::Loop { instructions, .. } => {
                best = best.max(max_loop_depth(&instructions.borrow(), within, depth + 1, typed_copy));
            }
            W::If { then, r#else } => {
                best = best.max(max_loop_depth(&then.borrow(), within, depth, typed_copy));
                if let Some(other) = r#else {
                    best = best.max(max_loop_depth(&other.borrow(), within, depth, typed_copy));
                }
            }
            W::Try { try_block, catches, catch_all } => {
                best = best.max(max_loop_depth(&try_block.borrow(), within, depth, typed_copy));
                for (_, body) in catches {
                    best = best.max(max_loop_depth(&body.borrow(), within, depth, typed_copy));
                }
                if let Some(body) = catch_all {
                    best = best.max(max_loop_depth(&body.borrow(), within, depth, typed_copy));
                }
            }
            _ => {}
        }
    }
    best
}

fn inline_calls_depth(
    list: &[W],
    helpers: &std::collections::BTreeMap<String, Helper>,
    locals: &mut std::collections::BTreeMap<String, T>,
    count: &mut usize,
    within: bool,
    depth: usize,
    target_depth: Option<usize>,
    phase: InlinePhase,
    inline_splits: bool,
    typed_copy: &str,
    mut budget: Option<&mut usize>,
) -> Option<InstructionsList> {
    use std::{cell::RefCell, rc::Rc};
    let mut output: Option<InstructionsList> = None;
    let in_loop = depth > 0;
    let active_depth = target_depth.is_none_or(|d| d == depth);
    for (index, instruction) in list.iter().enumerate() {
        // `call $box; return` and `call $pair_value; return` stay calls:
        // numeric returns (src/numeric_returns.rs) return their pair unboxed.
        let call = within && active_depth && list.get(index + 1) != Some(&W::Return);
        let replacement: Option<InstructionsList> = match instruction {
            W::Call(name) if call => {
                let mut site_locals = std::collections::BTreeMap::new();
                let candidate = match phase {
                    InlinePhase::Small | InlinePhase::LoopSmall => {
                        if phase == InlinePhase::LoopSmall && !in_loop {
                            None
                        } else if name == "$fs_pair_local_box" || name == "$fs_lazy_box" {
                            Some(inline_box(name.as_str(), &mut site_locals))
                        } else {
                            helpers.get(name.as_str()).and_then(|helper| helper.inline(&mut site_locals))
                        }
                    }
                    InlinePhase::Splits => {
                        (in_loop && inline_splits && name == "$fs_element_split_index")
                            .then(|| inline_element_split(&mut site_locals))
                    }
                    InlinePhase::Elements => {
                        (name == "$fs_get_numeric_index").then(|| inline_element(&mut site_locals))
                    }
                    InlinePhase::All => {
                        if name == "$fs_pair_local_box" || name == "$fs_lazy_box" {
                            Some(inline_box(name.as_str(), &mut site_locals))
                        } else if name == "$fs_get_numeric_index" {
                            Some(inline_element(&mut site_locals))
                        } else if in_loop && inline_splits && name == "$fs_element_split_index" {
                            Some(inline_element_split(&mut site_locals))
                        } else {
                            helpers.get(name.as_str()).and_then(|helper| helper.inline(&mut site_locals))
                        }
                    }
                };
                if let Some(code) = candidate {
                    let allowed = match budget.as_deref_mut() {
                        Some(rem) => {
                            let added = crate::numeric_locals::estimated_wasm_bytes(&code)
                                .saturating_sub(3);
                            if added <= *rem {
                                *rem -= added;
                                true
                            } else {
                                false
                            }
                        }
                        None => true,
                    };
                    if allowed {
                        locals.extend(site_locals);
                        Some(code)
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            W::Block { label, signature, instructions } => inline_calls_depth(
                &instructions.borrow(),
                helpers,
                locals,
                count,
                within || label == typed_copy,
                depth,
                target_depth,
                phase,
                inline_splits,
                typed_copy,
                budget.as_deref_mut(),
            )
            .map(|new| {
                vec![W::Block {
                    label: label.clone(),
                    signature: signature.clone(),
                    instructions: Rc::new(RefCell::new(new)),
                }]
            }),
            W::Loop { label, instructions } => inline_calls_depth(
                &instructions.borrow(),
                helpers,
                locals,
                count,
                within,
                depth + 1,
                target_depth,
                phase,
                inline_splits,
                typed_copy,
                budget.as_deref_mut(),
            )
            .map(|new| {
                vec![W::Loop { label: label.clone(), instructions: Rc::new(RefCell::new(new)) }]
            }),
            W::If { then, r#else } => {
                let new_then = inline_calls_depth(
                    &then.borrow(),
                    helpers,
                    locals,
                    count,
                    within,
                    depth,
                    target_depth,
                    phase,
                    inline_splits,
                    typed_copy,
                    budget.as_deref_mut(),
                )
                .map(|new| Rc::new(RefCell::new(new)));
                let new_else = r#else.as_ref().and_then(|other| {
                    inline_calls_depth(
                        &other.borrow(),
                        helpers,
                        locals,
                        count,
                        within,
                        depth,
                        target_depth,
                        phase,
                        inline_splits,
                        typed_copy,
                        budget.as_deref_mut(),
                    )
                    .map(|new| Rc::new(RefCell::new(new)))
                });
                (new_then.is_some() || new_else.is_some()).then(|| {
                    vec![W::If {
                        then: new_then.unwrap_or_else(|| then.clone()),
                        r#else: new_else.or_else(|| r#else.clone()),
                    }]
                })
            }
            W::Try { try_block, catches, catch_all } => {
                let new_try = inline_calls_depth(
                    &try_block.borrow(),
                    helpers,
                    locals,
                    count,
                    within,
                    depth,
                    target_depth,
                    phase,
                    inline_splits,
                    typed_copy,
                    budget.as_deref_mut(),
                )
                .map(|new| Rc::new(RefCell::new(new)));
                let mut new_catches = Vec::with_capacity(catches.len());
                for (_, body) in catches {
                    new_catches.push(
                        inline_calls_depth(
                            &body.borrow(),
                            helpers,
                            locals,
                            count,
                            within,
                            depth,
                            target_depth,
                            phase,
                            inline_splits,
                            typed_copy,
                            budget.as_deref_mut(),
                        )
                        .map(|new| Rc::new(RefCell::new(new))),
                    );
                }
                let new_all = catch_all.as_ref().and_then(|body| {
                    inline_calls_depth(
                        &body.borrow(),
                        helpers,
                        locals,
                        count,
                        within,
                        depth,
                        target_depth,
                        phase,
                        inline_splits,
                        typed_copy,
                        budget.as_deref_mut(),
                    )
                    .map(|new| Rc::new(RefCell::new(new)))
                });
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
