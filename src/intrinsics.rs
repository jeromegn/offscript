//! Call-site intrinsics for the hottest built-ins.
//!
//! JAWSM lowers `receiver.NAME(a0, ...)` to `fs_intrinsic_NAME_N(callee,
//! receiver, a0, ...)` for the methods in `jawsm::intrinsics::INTRINSICS`,
//! after reading the callee and evaluating the arguments as every call does.
//! `install_stubs` declares those helpers (and their `_f64` and `_split`
//! variants, which the numeric-locals pass may call instead) with the
//! frontend's call as their whole body, so every module, and a unit's view of
//! its runtime, can call them. Once code indices are final, `lower` gives the
//! runtime's (or a whole module's) helpers a guarded fast path: the callee is
//! a Function whose code is the built-in's, which another realm's copy of the
//! built-in shares and a replaced, wrapped or bound method never has, and the
//! receiver and arguments have the kinds the fast path handles. It computes
//! what the built-in returns for them, without running any user code.
//! Everything else makes exactly the call the site used to make, through
//! `fs_call_scalar`.
#[path = "regexp_tests.rs"]
pub(crate) mod regexp_tests;

use anyhow::{Result, ensure};
use jawsm::intrinsics::{INTRINSICS, Intrinsic};
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub lowered: usize,
}

/// Only a whole program has a fixed code-table index here.
pub(crate) fn array_is_array_code(module: &WatModule) -> Option<i32> {
    if module.is_frozen("new_number") || module.unit_table_base.is_some() {
        return None;
    }
    let table = module
        .function_tables
        .get(tarnik_ast::NameText::new("$fs_js_code_table"))?;
    let idx = table.functions.iter().position(|f| f == "$Array_isArray")?;
    i32::try_from(idx).ok()
}

/// Consume a guarded Array.isArray result as an integer. The caller supplies
/// already evaluated operands and a side exit for replacements, proxies,
/// callable wrappers and Array.prototype, as in the intrinsic itself.
pub(crate) fn array_predicate(callee: &str, arg: &str, expected: i32, miss: &str, result: &str) -> Vec<W> {
    vec![
        W::local_get(callee),
        W::ref_test(T::r#ref("$Function")),
        W::I32Eqz,
        W::br_if(miss),
        W::local_get(callee),
        W::ref_cast(T::r#ref("$Function")),
        W::struct_get("$Function", "$func"),
        W::I32Const(expected),
        W::I32Ne,
        W::br_if(miss),
        W::local_get(arg),
        W::ref_test(T::r#ref("$Array")),
        W::r#if(
            vec![W::I32Const(1), W::local_set(result)],
            Some(vec![
                W::local_get(arg),
                W::ref_test(T::r#ref("$Object")),
                W::r#if(
                    vec![
                        W::local_get(arg),
                        W::ref_cast(T::r#ref("$Object")),
                        W::struct_get("$Object", "$value"),
                        W::ref_test(T::r#ref("$ProxyRecord")),
                        W::br_if(miss),
                        W::local_get(arg),
                        W::ref_cast(T::r#ref("$Object")),
                        W::global_get("$global_array_prototype"),
                        W::RefEq,
                        W::br_if(miss),
                    ],
                    Some(vec![
                        W::local_get(arg),
                        W::ref_test(T::r#ref("$Function")),
                        W::br_if(miss),
                    ]),
                ),
                W::I32Const(0),
                W::local_set(result),
            ]),
        ),
    ]
}

/// One variant of a helper: whether its arguments are f64 (`$xN`) rather
/// than values (`$aN`), and whether it returns the split pair.
#[derive(Clone, Copy)]
struct Variant {
    arity: usize,
    unboxed: bool,
    split: bool,
}

fn signature(name: &str, variant: Variant) -> WatFunction {
    let mut function = WatFunction::new(name.trim_start_matches('$'));
    function.add_param("$func", &T::Anyref);
    function.add_param("$this", &T::Anyref);
    for index in 0..variant.arity {
        if variant.unboxed {
            function.add_param(format!("$x{index}"), &T::F64);
        } else {
            function.add_param(format!("$a{index}"), &T::Anyref);
        }
    }
    if variant.split {
        function.results = vec![T::F64, T::Anyref];
        function.add_local_exact("$fs_result", T::Anyref);
    } else {
        function.add_result(T::Anyref);
    }
    function
}

/// Argument `index` as a value: itself, or a box of the f64.
fn value(variant: Variant, index: usize, box_number: &str) -> String {
    if variant.unboxed {
        format!("local.get $x{index} {box_number} ")
    } else {
        format!("local.get $a{index} ")
    }
}

/// The call the site made before: the scalar frontend with the arguments in
/// its four slots. A split variant splits its result.
fn fallback(variant: Variant, box_number: &str) -> String {
    let mut text = String::from("local.get $func local.get $this ");
    for index in 0..4 {
        if index < variant.arity {
            text.push_str(&value(variant, index, box_number));
        } else {
            text.push_str("ref.null any ");
        }
    }
    text.push_str(&format!("i32.const {} ref.null any ", variant.arity));
    if variant.split {
        text.push_str(
            "call $fs_call_scalar local.set $fs_result
             (block $fs_other
               (block $fs_number (result (ref $Number))
                 local.get $fs_result br_on_cast $fs_number anyref (ref $Number)
                 drop br $fs_other)
               struct.get $Number $value ref.null any return)
             f64.const 0 local.get $fs_result call $fs_element_other",
        );
    } else {
        text.push_str("return_call $fs_call_scalar");
    }
    text
}

fn variants() -> impl Iterator<Item = (&'static Intrinsic, &'static str, Variant)> {
    INTRINSICS.iter().flat_map(|intrinsic| {
        intrinsic.variants().map(move |(name, unboxed, split)| {
            (intrinsic, name, Variant { arity: intrinsic.arity, unboxed, split })
        })
    })
}

/// Declare every helper with the frontend's call as its body.
pub(crate) fn install_stubs(module: &mut WatModule) {
    for (_, name, variant) in variants() {
        if module.get_function(name.trim_start_matches('$')).is_some() {
            continue;
        }
        let mut function = signature(name, variant);
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&fallback(variant, "struct.new $Number"))));
        module.add_function(function);
    }
}

/// How a fast path writes its arguments and results, by variant and by
/// what the module has.
struct Emit {
    variant: Variant,
    /// `call $fs_box_number` (constant_numbers.rs), else a fresh box.
    box_number: &'static str,
    /// The shared boxes of 0..255.
    small_numbers: bool,
    /// Keep the primary leaf to 3 WasmGC casts ($Function, $String, $StringBytes)
    /// so Cranelift always inlines it into JS loops; wide/literal tail-calls slow.
    narrow_only: bool,
    /// The code indices of the intrinsic's built-ins, in its order.
    codes: Vec<usize>,
    /// Whether the module has compact RegExp shape globals and ASCII scan.
    regexp_test: bool,
}

impl Emit {
    /// `$aN` as an f64 in `$xN`, or the slow path; nothing for f64 arguments.
    fn number(&self, index: usize) -> String {
        if self.variant.unboxed {
            return String::new();
        }
        format!(
            "(block $fs_number{index} (result (ref $Number))
               local.get $a{index} br_on_cast $fs_number{index} anyref (ref $Number)
               drop br $fs_slow)
             struct.get $Number $value local.set $x{index} "
        )
    }

    /// Returns the f64 on the stack as a Number.
    fn number_result(&self) -> String {
        if self.variant.split {
            "ref.null any return".into()
        } else {
            format!("{} return", self.box_number)
        }
    }

    /// Returns argument `index`, a Number whose f64 is `$xN`, as itself.
    fn argument_result(&self, index: usize) -> String {
        if self.variant.split {
            format!("local.get $x{index} ref.null any return")
        } else if self.variant.unboxed {
            format!("local.get $x{index} {} return", self.box_number)
        } else {
            format!("local.get $a{index} return")
        }
    }

    /// Returns the i32 in `local`, known to be at least zero, as a Number.
    fn unsigned_result(&self, local: &str) -> String {
        if self.variant.split {
            format!("local.get {local} f64.convert_i32_u ref.null any return")
        } else if self.small_numbers {
            format!(
                "local.get {local} i32.const 256 i32.lt_u
                 if global.get $fs_small_numbers local.get {local} array.get $fs_small_numbers return end
                 local.get {local} f64.convert_i32_u struct.new $Number return"
            )
        } else {
            format!("local.get {local} f64.convert_i32_u {} return", self.box_number)
        }
    }

    /// Returns the value on the stack, which is not a Number.
    fn other_result(&self) -> &'static str {
        if self.variant.split { "local.set $fs_result f64.const 0 local.get $fs_result return" } else { "return" }
    }
}

/// `$xN` as an exact integer in `i32` range into `$iN` (including `-0.0 -> 0`);
/// fractional values, NaN, infinities, and values outside `i32` branch to `$fs_slow`.
fn integer(index: usize) -> String {
    format!(
        "local.get $x{index} i32.trunc_sat_f64_s local.tee $i{index}
         f64.convert_i32_s local.get $x{index} f64.ne br_if $fs_slow "
    )
}

/// `$this` as a String in `$text` (then `string`) or as a StaticString in
/// `$literal` (then `literal`); both end in a return or the slow path.
fn receiver(string: &str, literal: &str) -> String {
    format!(
        "(block $fs_literal (result (ref $StaticString))
           (block $fs_text (result (ref $String))
             local.get $this
             br_on_cast $fs_text anyref (ref $String)
             br_on_cast $fs_literal anyref (ref $StaticString)
             drop br $fs_slow)
           local.set $text
           {string})
         local.set $literal
         {literal} "
    )
}

/// `$aN`, a String or StaticString, as `$sN`, of `$sN_length` units.
fn string_argument(index: usize) -> String {
    format!(
        "(block $fs_argument{index} (result anyref)
           (block $fs_literal{index} (result (ref $StaticString))
             (block $fs_text{index} (result (ref $String))
               local.get $a{index}
               br_on_cast $fs_text{index} anyref (ref $String)
               br_on_cast $fs_literal{index} anyref (ref $StaticString)
               drop br $fs_slow)
             local.tee $s{index}_text struct.get $String $length local.set $s{index}_length
             local.get $s{index}_text br $fs_argument{index})
           local.tee $s{index}_literal struct.get $StaticString $length local.set $s{index}_length
           local.get $s{index}_literal)
         local.set $s{index} "
    )
}

/// The receiver (String or StaticString) as `$subject`, of `$length` units.
const SUBJECT: &str = "(block $fs_subject (result anyref)
       (block $fs_literal (result (ref $StaticString))
         (block $fs_text (result (ref $String))
           local.get $this
           br_on_cast $fs_text anyref (ref $String)
           br_on_cast $fs_literal anyref (ref $StaticString)
           drop br $fs_slow)
         local.tee $text struct.get $String $length local.set $length
         local.get $text br $fs_subject)
       local.tee $literal struct.get $StaticString $length local.set $length
       local.get $literal)
     local.set $subject ";

struct Body {
    locals: Vec<(&'static str, T)>,
    text: String,
}

fn string_locals() -> Vec<(&'static str, T)> {
    vec![
        ("$text", T::ref_null("$String")),
        ("$literal", T::ref_null("$StaticString")),
    ]
}

/// The fast path of one intrinsic, after its callee check.
fn fast(intrinsic: &Intrinsic, emit: &Emit) -> Option<Body> {
    // Locals for the f64 arguments when they arrive boxed.
    let mut numbers: Vec<(&'static str, T)> = Vec::new();
    if !emit.variant.unboxed {
        for local in ["$x0", "$x1"].into_iter().take(intrinsic.arity) {
            numbers.push((local, T::F64));
        }
    }
    let number_result = emit.number_result();
    let mut body = match (intrinsic.method, intrinsic.arity) {
        ("defineProperty", 3) => Body {
            locals: vec![],
            text: "local.get $a0 local.get $a1 local.get $a2 call $fs_try_define_descriptor
                   i32.eqz br_if $fs_slow local.get $a0 return".into(),
        },
        ("defineProperties", 2) => Body {
            locals: vec![],
            text: "local.get $a0 local.get $a1 call $fs_define_bulk_data i32.eqz br_if $fs_slow
                   local.get $a0 return".into(),
        },
        ("create", 2) => Body {
            locals: vec![("$object", T::r#ref("$Object"))],
            text: "local.get $a0 ref.test (ref $Object) i32.eqz
                   if local.get $a0 call $is_null i32.eqz br_if $fs_slow end
                   local.get $a1 ref.test (ref $Object) i32.eqz br_if $fs_slow
                   local.get $a0 ref.null any call $fs_new_object local.tee $object local.get $a1
                   call $fs_define_bulk_data i32.eqz br_if $fs_slow local.get $object return".into(),
        },
        ("create", 1) => Body {
            locals: vec![],
            text: "local.get $a0 ref.test (ref $Object) i32.eqz
                   if local.get $a0 call $is_null i32.eqz br_if $fs_slow end
                   local.get $a0 ref.null any call $fs_new_object return".into(),
        },
        ("charCodeAt", 1) if emit.narrow_only => {
            let locals = vec![
                ("$text", T::r#ref("$String")),
                ("$i0", T::I32),
                ("$code", T::I32),
            ];
            let finish = emit.unsigned_result("$code");
            Body {
                locals,
                text: format!(
                    "{}{}(block $fs_text (result (ref $String))
                       local.get $this
                       br_on_cast $fs_text anyref (ref $String)
                       drop br $fs_slow)
                     local.tee $text struct.get $String $length local.get $i0 i32.gt_u i32.eqz br_if $fs_slow
                     (block $fs_bytes (result (ref $StringBytes))
                       local.get $text struct.get $String $data
                       br_on_cast $fs_bytes anyref (ref $StringBytes)
                       drop br $fs_slow)
                     local.get $text struct.get $String $info i32.const 536870911 i32.and
                     local.get $i0 i32.add array.get_u $StringBytes local.set $code {finish}",
                    emit.number(0),
                    integer(0),
                ),
            }
        }
        ("charCodeAt", 1) => {
            let locals = vec![
                ("$text", T::r#ref("$String")),
                ("$literal", T::r#ref("$StaticString")),
                ("$i0", T::I32),
                ("$code", T::I32),
            ];
            let finish = emit.unsigned_result("$code");
            Body {
                locals,
                text: format!(
                    "{}{}(block $fs_hit (result i32)
                       (block $fs_literal (result (ref $StaticString))
                         (block $fs_text (result (ref $String))
                           local.get $this
                           br_on_cast $fs_text anyref (ref $String)
                           br_on_cast $fs_literal anyref (ref $StaticString)
                           drop br $fs_slow)
                         local.tee $text struct.get $String $length local.get $i0 i32.gt_u i32.eqz br_if $fs_slow
                         (block $fs_chars (result (ref $StringChars))
                           (block $fs_bytes (result (ref $StringBytes))
                             local.get $text struct.get $String $data
                             br_on_cast $fs_bytes anyref (ref $StringBytes)
                             br_on_cast $fs_chars anyref (ref $StringChars)
                             drop br $fs_slow)
                           local.get $text struct.get $String $info i32.const 536870911 i32.and
                           local.get $i0 i32.add array.get_u $StringBytes br $fs_hit)
                         local.get $text struct.get $String $info i32.const 536870911 i32.and
                         local.get $i0 i32.add array.get_u $StringChars br $fs_hit)
                       local.tee $literal struct.get $StaticString $length local.get $i0 i32.gt_u i32.eqz br_if $fs_slow
                       local.get $literal struct.get $StaticString $offset
                       local.get $i0 i32.const 1 i32.shl i32.add i32.load16_u)
                     local.set $code {finish}",
                    emit.number(0),
                    integer(0),
                ),
            }
        }
        ("codePointAt", 1) if crate::native_ops::enabled("STRING") => {
            let mut locals = string_locals();
            locals.extend([("$subject", T::Anyref), ("$length", T::I32),
                ("$i0", T::I32), ("$code", T::I32), ("$second", T::I32)]);
            Body { locals, text: format!(
                "{}{}{} local.get $i0 local.get $length i32.ge_u br_if $fs_slow
                 local.get $subject local.get $i0 call $fs_regex_string_code local.set $code
                 local.get $code i32.const 55296 i32.ge_u
                 local.get $code i32.const 56319 i32.le_u i32.and
                 local.get $i0 i32.const 1 i32.add local.get $length i32.lt_u i32.and
                 if
                   local.get $subject local.get $i0 i32.const 1 i32.add call $fs_regex_string_code local.set $second
                   local.get $second i32.const 56320 i32.ge_u
                   local.get $second i32.const 57343 i32.le_u i32.and
                   if
                     local.get $code i32.const 55296 i32.sub i32.const 10 i32.shl
                     local.get $second i32.add i32.const 9216 i32.add local.set $code
                   end
                 end {}", emit.number(0), integer(0), SUBJECT, emit.unsigned_result("$code")) }
        }
        ("charAt", 1) => {
            let mut locals = string_locals();
            locals.push(("$i0", T::I32));
            let string = "local.get $i0 local.get $text struct.get $String $length i32.ge_u br_if $fs_slow
                 local.get $text ref.as_non_null local.get $i0 call $fs_string_code call $fs_char_string return";
            let literal = "local.get $i0 local.get $literal struct.get $StaticString $length i32.ge_u br_if $fs_slow
                 local.get $literal struct.get $StaticString $offset
                 local.get $i0 i32.const 1 i32.shl i32.add i32.load16_u call $fs_char_string return";
            Body {
                locals,
                text: format!("{}{}{}", emit.number(0), integer(0), receiver(string, literal)),
            }
        }
        ("slice" | "substring", arity) => {
            let mut locals = string_locals();
            locals.extend([
                ("$subject", T::Anyref),
                ("$length", T::I32),
                ("$i0", T::I32),
                ("$i1", T::I32),
            ]);
            let slice = intrinsic.method == "slice";
            // A position: ToIntegerOrInfinity (NaN takes the slow path),
            // relative to the end for slice, clamped to [0, length].
            let position = |index: usize| {
                let relative = if slice {
                    format!(
                        "local.get $x{index} f64.const 0 f64.lt
                         if local.get $x{index} local.get $length f64.convert_i32_s f64.add local.set $x{index} end "
                    )
                } else {
                    String::new()
                };
                format!(
                    "{}local.get $x{index} local.get $x{index} f64.ne br_if $fs_slow
                     local.get $x{index} f64.trunc local.set $x{index}
                     {relative}
                     local.get $x{index} f64.const 0 f64.max local.get $length f64.convert_i32_s f64.min
                     i32.trunc_f64_s local.set $i{index} ",
                    emit.number(index)
                )
            };
            let mut text = String::from(SUBJECT);
            text.push_str(&position(0));
            if arity == 2 {
                text.push_str(&position(1));
            } else {
                text.push_str("local.get $length local.set $i1 ");
            }
            if slice {
                text.push_str(
                    "local.get $i1 local.get $i0 i32.lt_s
                     if local.get $i0 local.set $i1 end ",
                );
            } else {
                text.push_str(
                    "local.get $i0 local.get $i1 i32.gt_s
                     if local.get $i0 local.get $i1 local.set $i0 local.set $i1 end ",
                );
            }
            text.push_str(
                "local.get $subject local.get $i0 local.get $i1 local.get $length
                 call $fs_indexed_slice ",
            );
            text.push_str(emit.other_result());
            Body { locals, text }
        }
        ("indexOf" | "startsWith" | "endsWith" | "includes", 1) => {
            let mut locals = string_locals();
            locals.extend([
                ("$subject", T::Anyref),
                ("$length", T::I32),
                ("$s0", T::Anyref),
                ("$s0_text", T::ref_null("$String")),
                ("$s0_literal", T::ref_null("$StaticString")),
                ("$s0_length", T::I32),
            ]);
            let result = if intrinsic.method == "indexOf" {
                format!(
                    "local.get $subject local.get $s0 i32.const 0 call $fs_string_index_of
                     f64.convert_i32_s {number_result}"
                )
            } else if intrinsic.method == "includes" {
                format!(
                    "local.get $subject local.get $s0 i32.const 0 call $fs_string_index_of
                     i32.const 0 i32.ge_s ref.i31 {other}",
                    other = emit.other_result()
                )
            } else if intrinsic.method == "endsWith" {
                format!(
                    "local.get $s0_length local.get $length i32.gt_s
                     if i32.const 0 ref.i31 {other} end
                     local.get $subject local.get $s0 local.get $length local.get $s0_length i32.sub
                     local.get $s0_length i32.const 0
                     call $fs_string_contains_at ref.i31 {other}",
                    other = emit.other_result()
                )
            } else {
                format!(
                    "local.get $s0_length local.get $length i32.gt_s
                     if i32.const 0 ref.i31 {other} end
                     local.get $subject local.get $s0 i32.const 0 local.get $s0_length i32.const 0
                     call $fs_string_contains_at ref.i31 {other}",
                    other = emit.other_result()
                )
            };
            Body {
                locals,
                text: format!("{SUBJECT}{}{result}", string_argument(0)),
            }
        }
        ("call", argc) => Body {
            locals: vec![("$selector", T::I32)],
            text: format!(
                "local.get $function local.get $this i32.const {} call $fs_apply_method local.tee $selector i32.eqz br_if $fs_slow
                 local.get $selector local.get $this local.get $a0 local.get $a1 {} i32.const {} return_call $fs_apply_selected",
                argc - 1, if argc == 3 { "local.get $a2" } else { "ref.null any" }, argc - 1,
            ),
        },
        ("get" | "set" | "has" | "add" | "delete", _) => collection_method(intrinsic, emit),
        // ToUint16 of an integral Number in i32 range (truncation is
        // ToIntegerOrInfinity's, the same as ToInt32's for those); NaN and
        // larger values take the built-in.
        ("fromCharCode", 1) => Body {
            locals: vec![("$i0", T::I32)],
            text: format!(
                "{}{}local.get $i0 i32.const 65535 i32.and call $fs_char_string {}",
                emit.number(0),
                integer(0),
                emit.other_result()
            ),
        },
        // IsArray: an Array is one; a Proxy (whose target decides) and the
        // intrinsic Array.prototype take the built-in; any other value is
        // not.
        ("isArray", 1) => Body {
            locals: vec![("$object", T::ref_null("$Object"))],
            text: format!(
                "local.get $a0 ref.test (ref $Array)
                 if i32.const 1 ref.i31 {other} end
                 (block $fs_not_object
                   (block $fs_object (result (ref $Object))
                     local.get $a0 br_on_cast $fs_object anyref (ref $Object)
                     drop br $fs_not_object)
                   local.tee $object struct.get $Object $value ref.test (ref $ProxyRecord) br_if $fs_slow
                   local.get $object global.get $global_array_prototype ref.eq br_if $fs_slow
                   i32.const 0 ref.i31 {other})
                 local.get $a0 ref.test (ref $Function) br_if $fs_slow
                 i32.const 0 ref.i31 {other}",
                other = emit.other_result()
            ),
        },
        // RegExp.prototype.test of a single-class pattern on a String
        // (fs_regexp_test_fast, which declines with -1 when the built-in
        // could observe anything or the pattern needs the engine).
        ("test", 1) if emit.regexp_test => Body {
            locals: regexp_locals(),
            text: regexp_test(emit.other_result(), false, ""),
        },
        ("push", 1) => Body {
            locals: vec![("$i0", T::I32)],
            text: format!(
                "(block $fs_array (result (ref $Array))
                   local.get $this br_on_cast $fs_array anyref (ref $Array)
                   drop br $fs_slow)
                 local.get $a0 call $fs_array_push_one local.tee $i0
                 i32.const 0 i32.lt_s br_if $fs_slow
                 local.get $i0 f64.convert_i32_s {number_result}"
            ),
        },
        ("pop", 0) => Body {
            locals: vec![("$value", T::Anyref)],
            text: format!(
                "(block $fs_array (result (ref $Array))
                   local.get $this br_on_cast $fs_array anyref (ref $Array)
                   drop br $fs_slow)
                 call $fs_array_pop_plain local.tee $value
                 (block $fs_value (result anyref)
                   local.get $value
                   br_on_cast_fail $fs_value anyref (ref null eq)
                   global.get $fs_inherited_miss ref.eq br_if $fs_slow
                   local.get $value)
                 {}",
                emit.other_result()
            ),
        },
        // A rounding function returns its argument when it is already
        // integral (or NaN, an infinity or a zero, kept with its sign).
        ("floor" | "ceil" | "trunc", 1) => Body {
            locals: vec![("$rounded", T::F64)],
            text: format!(
                "{}local.get $x0 f64.{} local.tee $rounded
                 local.get $x0 f64.eq local.get $x0 local.get $x0 f64.ne i32.or
                 if {} end
                 local.get $rounded {number_result}",
                emit.number(0),
                intrinsic.method,
                emit.argument_result(0),
            ),
        },
        // The argument itself unless it is a negative number or -0 (as
        // Math_abs, a NaN is returned as it is, whatever its sign bit).
        ("abs", 1) => Body {
            locals: Vec::new(),
            text: format!(
                "{}local.get $x0 i64.reinterpret_f64 i64.const 0 i64.ge_s
                 local.get $x0 local.get $x0 f64.ne i32.or
                 if {} end
                 local.get $x0 f64.abs {number_result}",
                emit.number(0),
                emit.argument_result(0),
            ),
        },
        ("sqrt", 1) => Body {
            locals: Vec::new(),
            text: format!("{}local.get $x0 f64.sqrt {number_result}", emit.number(0)),
        },
        ("imul" | "min" | "max", 2) => {
            let operation = match intrinsic.method {
                "imul" => "call $fs_number_to_int32 local.get $x1 call $fs_number_to_int32 i32.mul f64.convert_i32_s",
                "min" => "local.get $x1 f64.min",
                _ => "local.get $x1 f64.max",
            };
            Body {
                locals: Vec::new(),
                text: format!(
                    "{}{}local.get $x0 {operation} {number_result}",
                    emit.number(0),
                    emit.number(1)
                ),
            }
        }
        // DataView getters with a Number index (and, given, a littleEndian
        // argument, whose ToBoolean runs no user code): the runtime's direct
        // load, which declines (null) unless the index is an index and the
        // view's bytes are directly accessible; then the same for linear and
        // external storage (fs_dataview_get_other); the built-in then runs.
        (method, 1 | 2) if method.starts_with("get") && dataview_code(method).is_some() => {
            let little = if intrinsic.arity == 2 { "local.get $a1" } else { "ref.null any" };
            let code = dataview_code(method).unwrap();
            Body {
                locals: vec![("$fs_value", T::Anyref)],
                text: format!(
                    "{}(block $fs_dataview_other
                       local.get $this local.get $x0 {little} i32.const {code} call $fs_dataview_get_direct
                       local.tee $fs_value ref.is_null br_if $fs_dataview_other
                       local.get $fs_value return)
                     local.get $this local.get $x0 {little} i32.const {code} call $fs_dataview_get_other
                     local.tee $fs_value ref.is_null br_if $fs_slow
                     local.get $fs_value return",
                    emit.number(0),
                ),
            }
        }
        // DataView setters of a Number at a Number index: the direct store,
        // then the store to linear or external storage.
        (method, 2 | 3) if method.starts_with("set") && dataview_code(method).is_some() => {
            let little = if intrinsic.arity == 3 { "local.get $a2" } else { "ref.null any" };
            let code = dataview_code(method).unwrap();
            Body {
                locals: Vec::new(),
                text: format!(
                    "{}{}(block $fs_dataview_other
                       local.get $this local.get $x0 local.get $x1 {little} i32.const {code} call $fs_dataview_set_direct
                       i32.eqz br_if $fs_dataview_other
                       ref.null any return)
                     local.get $this local.get $x0 local.get $x1 {little} i32.const {code} call $fs_dataview_set_other
                     i32.eqz br_if $fs_slow
                     ref.null any return",
                    emit.number(0),
                    emit.number(1),
                ),
            }
        }
        _ => return None,
    };
    body.locals.extend(numbers);
    Some(body)
}

fn regexp_locals() -> Vec<(&'static str, T)> {
    vec![
        ("$object", T::r#ref("$Object")),
        ("$proto", T::r#ref("$Object")),
        ("$record", T::r#ref("$RegExpRecord")),
        ("$words", T::r#ref("$I32Array")),
        ("$str", T::r#ref("$String")),
        ("$bytes", T::r#ref("$StringBytes")),
        ("$lit", T::r#ref("$StaticString")),
        ("$lo", T::I64),
        ("$hi", T::I64),
        ("$p", T::I32),
        ("$end", T::I32),
        ("$c", T::I32),
        ("$wlen", T::I32),
    ]
}

// The frontend assigns private $callee and $arg temporaries per method call.
// Only move a plain Wasm local read ahead of the lookup. A JavaScript getter
// can change a captured binding or global, but cannot write the caller's local.
// Keep effectful arguments, scope loads and conversions in source order.
fn regexp_site(list: &mut Vec<W>, p: usize) -> bool {
    let [
        W::LocalTee(recv),
        name,
        site,
        W::Call(read),
        W::LocalSet(callee),
        W::LocalGet(value),
        W::LocalSet(arg),
        W::LocalGet(f),
        W::LocalGet(r),
        W::LocalGet(a),
        W::Call(call),
        ..,
    ] = &list[p..]
    else {
        return false;
    };
    // Relocated names and feedback cells are immutable i32 globals.
    let address = |v: &W| matches!(v, W::I32Const(_))
        || matches!(v, W::GlobalGet(n) if n.starts_with("$fs_unit_data_"));
    if call != "$fs_intrinsic_test_1"
        || read != "$fs_read_method_at"
        || !address(name)
        || !address(site)
        || f != callee
        || r != recv
        || a != arg
        || !callee.starts_with("$callee")
        || !arg.starts_with("$arg")
        || value == callee
        || arg == recv
        || callee == recv
        || callee == arg
    {
        return false;
    }
    let replacement = [
        W::local_get(value),
        W::local_tee(arg),
        W::call("$fs_test_method"),
    ];
    list.splice(p + 3..p + 11, replacement);
    true
}

fn regexp_test_ready(module: &WatModule) -> bool {
    module.get_function("fs_regex_ascii_scan").is_some()
        && module.globals.contains_key("$fs_regexp_shape")
        && module.globals.contains_key("$fs_regexp_prototype")
        && module.globals.contains_key("$fs_regexp_prototype_shape")
        && module.globals.contains_key("$fs_regexp_exec")
}

/// RegExp.prototype.test(S) for `$this` and `$a0`: validates a canonical
/// compact RegExp (`$fs_regexp_shape`) with a Number `lastIndex` and intact
/// `%RegExp.prototype.exec%` (`$fs_regexp_prototype_shape` + slot 1), running
/// an inline branchless 128-bit ASCII bitmap scan for 4- and 5-word classes on
/// `$StringBytes` and `$StaticString` and delegating wider classes/UTF-16/ropes
/// to `$fs_regex_ascii_scan`.
fn regexp_test(other: &str, test_method: bool, bind: &str) -> String {
    // fs_regexp_protect pins a shape with exec and all nine flag getters.
    // Validate the key as well as the current function in the expected slot
    // before eliding the separate prototype lookup. An accessor is never a Function.
    let method = if test_method {
        "local.get $proto struct.get $PropertyMap $shape ref.as_non_null
         struct.get $PropertyShape $keys i32.const 2 array.get $I32Array local.get $name i32.ne br_if $fs_slow
         (block $fs_test (result (ref $Function))
           local.get $proto struct.get $PropertyMap $values i32.const 2 array.get $PropertyValuesArray
           br_on_cast $fs_test anyref (ref $Function) drop br $fs_slow)
         struct.get $Function $func global.get $fs_test_builtin_code i32.ne br_if $fs_slow"
    } else { "" };
    format!(
        "(block $fs_receiver (result (ref $Object))
           local.get $this br_on_cast $fs_receiver anyref (ref $Object) drop br $fs_slow)
         local.tee $object struct.get $Object $shape br_on_null $fs_slow
         global.get $fs_regexp_shape ref.eq i32.eqz br_if $fs_slow
         (block $fs_regexp (result (ref $RegExpRecord))
           local.get $object struct.get $Object $value
           br_on_cast $fs_regexp anyref (ref $RegExpRecord) drop br $fs_slow)
         local.tee $record struct.get $RegExpRecord $bits i32.const 130 i32.and br_if $fs_slow
         (block $fs_class (result (ref $I32Array))
           local.get $record struct.get $RegExpRecord $names
           br_on_cast $fs_class anyref (ref $I32Array) drop br $fs_slow)
         local.set $words
         local.get $object struct.get $PropertyMap $values i32.const 0 array.get $PropertyValuesArray
         ref.test (ref $Number) i32.eqz br_if $fs_slow
         (block $fs_prototype (result (ref $Object))
           local.get $object struct.get $Object $own_prototype
           br_on_cast $fs_prototype anyref (ref $Object) drop br $fs_slow)
         local.tee $proto
         (block $fs_intrinsic (result (ref $Object))
           global.get $fs_regexp_prototype
           br_on_cast $fs_intrinsic anyref (ref $Object) drop br $fs_slow)
         ref.eq i32.eqz br_if $fs_slow
         local.get $proto struct.get $PropertyMap $shape br_on_null $fs_slow
         global.get $fs_regexp_prototype_shape ref.eq i32.eqz br_if $fs_slow
         (block $fs_exec_val (result (ref $Function))
           local.get $proto struct.get $PropertyMap $values i32.const 1 array.get $PropertyValuesArray
           br_on_cast $fs_exec_val anyref (ref $Function) drop br $fs_slow)
         (block $fs_exec_orig (result (ref $Function))
           global.get $fs_regexp_exec
           br_on_cast $fs_exec_orig anyref (ref $Function) drop br $fs_slow)
         ref.eq i32.eqz br_if $fs_slow
         {method}
         (block $fs_call_scan
           local.get $words array.len local.tee $wlen i32.const 5 i32.gt_u br_if $fs_call_scan
           {bind}
           (block $fs_lit_case (result (ref $StaticString))
             (block $fs_str_case (result (ref $String))
               local.get $a0
               br_on_cast $fs_str_case anyref (ref $String)
               br_on_cast $fs_lit_case anyref (ref $StaticString)
               drop br $fs_slow)
             local.tee $str
             (block $fs_bytes_ok (param (ref $String)) (result (ref $StringBytes))
               struct.get $String $data
               br_on_cast $fs_bytes_ok anyref (ref $StringBytes)
               drop br $fs_call_scan)
             local.set $bytes
             local.get $words i32.const 0 array.get $I32Array i64.extend_i32_u
             local.get $words i32.const 1 array.get $I32Array i64.extend_i32_u i64.const 32 i64.shl i64.or local.set $lo
             local.get $words i32.const 2 array.get $I32Array i64.extend_i32_u
             local.get $words i32.const 3 array.get $I32Array i64.extend_i32_u i64.const 32 i64.shl i64.or local.set $hi
             local.get $str struct.get $String $info i32.const 536870911 i32.and local.tee $p
             local.get $str struct.get $String $length i32.add local.set $end
             (block $fs_none
               (loop $fs_loop
                 local.get $p local.get $end i32.ge_u br_if $fs_none
                 local.get $bytes local.get $p array.get_u $StringBytes local.tee $c
                 i32.const 128 i32.lt_u
                 if
                   local.get $hi local.get $lo local.get $c i32.const 64 i32.ge_u select
                   local.get $c i64.extend_i32_u i64.shr_u i64.const 1 i64.and i64.eqz i32.eqz
                   if i32.const 1 ref.i31 {other} end
                 else
                   local.get $wlen i32.const 5 i32.eq br_if $fs_call_scan
                 end
                 local.get $p i32.const 1 i32.add local.set $p
                 br $fs_loop))
             i32.const 0 ref.i31 {other})
           local.set $lit
           local.get $words i32.const 0 array.get $I32Array i64.extend_i32_u
           local.get $words i32.const 1 array.get $I32Array i64.extend_i32_u i64.const 32 i64.shl i64.or local.set $lo
           local.get $words i32.const 2 array.get $I32Array i64.extend_i32_u
           local.get $words i32.const 3 array.get $I32Array i64.extend_i32_u i64.const 32 i64.shl i64.or local.set $hi
           local.get $lit struct.get $StaticString $offset local.tee $p
           local.get $lit struct.get $StaticString $length i32.const 1 i32.shl i32.add local.set $end
           (block $fs_lit_none
             (loop $fs_lit_loop
               local.get $p local.get $end i32.ge_u br_if $fs_lit_none
               local.get $p i32.load16_u local.tee $c
               i32.const 128 i32.lt_u
               if
                 local.get $hi local.get $lo local.get $c i32.const 64 i32.ge_u select
                 local.get $c i64.extend_i32_u i64.shr_u i64.const 1 i64.and i64.eqz i32.eqz
                 if i32.const 1 ref.i31 {other} end
               else
                 local.get $wlen i32.const 5 i32.eq br_if $fs_call_scan
               end
               local.get $p i32.const 2 i32.add local.set $p
               br $fs_lit_loop))
           i32.const 0 ref.i31 {other})
         local.get $a0 ref.test (ref $String)
         local.get $a0 ref.test (ref $StaticString) i32.or i32.eqz br_if $fs_slow
         local.get $a0 local.get $words i32.const 1 call $fs_regex_ascii_scan
         local.tee $c i32.const 0 i32.lt_s br_if $fs_slow
         local.get $c ref.i31 {other}"
    )
}

// Keep the original method ABI at value sites. A branch that has a plan
// passes it to the miss entry, which can bind it after the same checks.
fn define_regexp_method(module: &mut WatModule, planned: bool) {
    let mut params = vec![("$this", T::Anyref), ("$name", T::I32), ("$site", T::I32), ("$a0", T::Anyref)];
    let (name, bind) = if planned {
        params.push(("$plan", T::r#ref(regexp_tests::PLAN)));
        ("fs_test_plan_miss", "local.get $plan local.get $object local.get $proto local.get $record
                              local.get $words local.get $a0 call $fs_test_plan_bind")
    } else {
        ("fs_test_method", "")
    };
    let scan = regexp_test("return", true, bind);
    crate::ecmascript::raw(
        module, name, &params, Some(T::Anyref), &regexp_locals(),
        &format!("block $fs_slow {scan} end
            local.get $this local.get $name local.get $site call $fs_read_method_at
            local.get $this local.get $a0 return_call $fs_intrinsic_test_1"),
    );
}

/// Resolve the actual callee once. Methods with the same name share one
/// receiver check and one probe for their table representation.
fn collection_method(intrinsic: &Intrinsic, emit: &Emit) -> Body {
    let mut choose = String::from("local.get $function struct.get $Function $func local.set $code
                                   block $use_weak block $use_strong ");
    for (name, code) in intrinsic.builtins.iter().zip(&emit.codes) {
        choose.push_str(&format!("local.get $code i32.const {code} i32.eq if "));
        if let Some((label, kind)) = [
            ("$WeakMap_", ("$use_weak", 3)), ("$WeakSet_", ("$use_weak", 4)),
            ("$Map_", ("$use_strong", 0)), ("$Set_", ("$use_strong", 1)),
        ].into_iter().find_map(|(prefix, kind)| name.starts_with(prefix).then_some(kind)) {
            choose.push_str(&format!("i32.const {kind} local.set $kind br {label} end "));
        } else {
            assert_eq!(name, &"$TypedArray_set");
            choose.push_str("local.get $this local.get $a0 local.get $a1 call $fs_typedarray_set_direct
                             i32.eqz br_if $fs_slow ref.null any return end ");
        }
    }
    choose.push_str("br $fs_slow end ");
    let object = "block $object_ok (result (ref $Object))
                  local.get $this br_on_cast $object_ok anyref (ref $Object) drop br $fs_slow end";
    let strong = match intrinsic.method {
        "get" => "local.get $table local.get $a0 call $fs_collection_lookup local.tee $found
                  i32.const 0 i32.lt_s if ref.null any return end
                  local.get $table struct.get $CollectionTable $entries local.get $found i32.const 1 i32.shl
                  i32.const 1 i32.add array.get $AnyrefArray return",
        "set" => "local.get $object local.get $table local.get $a0 local.get $a1 call $fs_collection_put drop local.get $this return",
        "add" => "local.get $object local.get $table local.get $a0 ref.null any call $fs_collection_put drop local.get $this return",
        "has" => "local.get $table local.get $a0 call $fs_collection_lookup i32.const 0 i32.ge_s ref.i31 return",
        _ => "local.get $object local.get $table local.get $a0 call $fs_collection_remove ref.i31 return",
    };
    let (hit, slow) = match intrinsic.method {
        "get" => ("local.get $slots local.get $bucket i32.const 1 i32.add array.get $WeakSlots return",
                  "local.get $weak local.get $a0 ref.null any call $fs_weak_lookup return"),
        "has" => ("i32.const 1 ref.i31 return", "local.get $weak local.get $a0 call $fs_weak_has ref.i31 return"),
        "set" => ("local.get $slots local.get $bucket i32.const 1 i32.add local.get $a1 array.set $WeakSlots local.get $this return",
                  "local.get $a1"),
        "add" => ("local.get $this return", "i32.const 1 ref.i31"),
        _ => ("", "local.get $this i32.const 1 local.get $a0 ref.null any ref.null any local.get $kind call $fs_weak_delete return"),
    };
    // An occupied first bucket proves the key is holdable and the collection
    // is bound. Overwriting its value uses the ordinary typed write barrier.
    let mut probe = String::new();
    if !hit.is_empty() {
        let absent = match intrinsic.method {
            "get" => "ref.null any return",
            "has" => "i32.const 0 ref.i31 return",
            _ => "br $miss",
        };
        probe = format!("block $miss
            block $key (result (ref $Object)) local.get $a0 br_on_cast $key anyref (ref $Object) drop br $miss end
            struct.get $Object $interner local.set $inner
            block $backing (result (ref $WeakTable))
              block $cold (result (ref $Interner))
                local.get $inner br_on_cast $backing anyref (ref $WeakTable)
                br_on_cast $cold anyref (ref $Interner) drop {absent} end
              struct.get $Interner $weak br_on_non_null $backing {absent} end
            struct.get $WeakTable $slots local.tee $slots array.len local.tee $width i32.eqz if {absent} end
            local.get $weak struct.get $WeakCollection $slot call $fs_weak_hash
            local.get $width i32.const 1 i32.shr_u i32.const 1 i32.sub i32.and i32.const 1 i32.shl local.set $bucket
            local.get $slots local.get $bucket array.get $WeakSlots ref.cast (ref null eq)
            local.get $weak ref.eq i32.eqz br_if $miss {hit} end");
    }
    let slow = if matches!(intrinsic.method, "set" | "add") {
        format!("local.get $a0 call $fs_weak_holdable i32.eqz br_if $fs_slow
            local.get $weak call $fs_weak_bind local.get $a0 call $fs_weak_table_for
            local.get $weak {slow} call $fs_weak_put local.get $this return")
    } else { slow.into() };
    Body {
        locals: vec![
            ("$code", T::I32), ("$kind", T::I32), ("$object", T::r#ref("$Object")),
            ("$table", T::r#ref("$CollectionTable")), ("$found", T::I32),
            ("$weak", T::r#ref("$WeakCollection")), ("$inner", T::Anyref),
            ("$slots", T::r#ref("$WeakSlots")), ("$width", T::I32), ("$bucket", T::I32),
        ],
        text: format!("{choose}
            {object} local.set $object
            block $strong (result (ref $CollectionTable)) local.get $object struct.get $Object $value
              br_on_cast $strong anyref (ref $CollectionTable) drop br $fs_slow end
            local.tee $table struct.get $CollectionTable $flags i32.const 1 i32.and local.get $kind i32.ne br_if $fs_slow
            {strong} end
            block $weak_ok (result (ref $WeakCollection)) {object} struct.get $Object $value
              br_on_cast $weak_ok anyref (ref $WeakCollection) drop br $fs_slow end
            local.tee $weak struct.get $WeakCollection $kind local.get $kind i32.ne br_if $fs_slow
            {probe} {slow}"),
    }
}

/// The collection entry checks each possible callee before using its table.
fn dispatches_itself(intrinsic: &Intrinsic) -> bool {
    matches!(intrinsic.method, "get" | "has" | "set" | "add" | "delete")
}

fn dataview_code(method: &str) -> Option<i32> {
    Some(match &method[3..] {
        "Int8" => 1,
        "Uint8" => 2,
        "Int16" => 3,
        "Uint16" => 4,
        "Int32" => 5,
        "Uint32" => 6,
        "Float32" => 7,
        "Float64" => 8,
        _ => return None,
    })
}

/// Classify a captured intrinsic by its immutable code index and arity. A
/// selector lasts for this call only. The named helper checks the receiver's
/// internal slot and retains the original callee for its slow path.
fn lower_small_calls(module: &mut WatModule, entries: &[tarnik_ast::Name]) {
    if module.get_function("fs_call_scalar").is_none() {
        return;
    }
    let code = |name: &str| entries.iter().position(|entry| entry == name);
    let methods = INTRINSICS.iter().filter(|intrinsic| {
        matches!(
            intrinsic.method,
            "get" | "has" | "set" | "add" | "delete" | "charCodeAt" | "codePointAt" | "charAt" | "test"
        )
    });
    let mut classify = String::from(
        "block $miss block $function (result (ref $Function))
         local.get $target br_on_cast $function anyref (ref $Function) drop br $miss end
         struct.get $Function $func local.set $id ",
    );
    // Source-function entries lie beyond the runtime's intrinsic indices.
    // Reject them before testing each possible collection method.
    let last_method = methods.clone().flat_map(|m| m.builtins.iter()).filter_map(|name| code(name)).max().unwrap_or(0);
    classify.push_str(&format!("local.get $id i32.const {last_method} i32.gt_u br_if $miss "));
    let mut dispatch = String::new();
    for (index, method) in methods.enumerate() {
        let selector = index + 1;
        let guards = method.builtins.iter()
            .filter(|name| !name.contains("TypedArray"))
            .filter_map(|name| code(name))
            .map(|id| format!("local.get $id i32.const {id} i32.eq"))
            .collect::<Vec<_>>();
        if guards.is_empty() { continue; }
        classify.push_str(&format!("{} {} if local.get $count i32.const {} i32.eq
            if i32.const {selector} return end br $miss end ",
            guards.join(" "), " i32.or ".repeat(guards.len() - 1), method.arity));
        let second = if method.arity == 2 { "local.get $b" } else { "" };
        dispatch.push_str(&format!("local.get $selector i32.const {selector} i32.eq if
            local.get $target local.get $receiver local.get $a {second} return_call {} end ", method.helper));
    }
    if let Some(function) = module.get_function_mut("fs_brand_method") {
        function.add_local_exact("$id", T::I32);
        classify.push_str("end i32.const 0");
        function.set_body(vec![W::Identifier(crate::allocator::flat_body(&classify))]);
    }
    if let Some(function) = module.get_function_mut("fs_collection_call_known") {
        dispatch.push_str("unreachable");
        function.set_body(vec![W::Identifier(crate::allocator::flat_body(&dispatch))]);
    }
    if let Some(function) = module.get_function_mut("fs_brand_call") {
        function.add_local_exact("$selector", T::I32);
        let body = "local.get $target local.get $count call $fs_brand_method local.tee $selector if
            local.get $selector local.get $target local.get $receiver local.get $a local.get $b
            return_call $fs_collection_call_known end
            local.get $target local.get $receiver local.get $a local.get $b ref.null any ref.null any
            local.get $count ref.null any return_call $fs_call_scalar";
        function.set_body(vec![W::Identifier(crate::allocator::flat_body(body))]);
    }
    if let (Some(reflect), Some(apply), Some(function)) = (
        code("$Reflect_apply"), code("$Function_apply"), module.get_function_mut("fs_is_apply_adapter"),
    ) {
        function.set_body(vec![W::Identifier(crate::allocator::flat_body(&format!(
            "block $found (result (ref $Function)) local.get $callee br_on_cast $found anyref (ref $Function) drop i32.const 0 return end
             struct.get $Function $func i32.const {reflect} i32.const {apply} local.get $prefix i32.const 2 i32.eq select i32.eq"
        )))]);
    }
    // For a genuine adapter in the current realm, its fresh literal has
    // ordinary data elements and its source target receives an explicit this.
    // Keep one call-depth level while the target runs. The target's frontend
    // handles its own realm, lexical this and strictness, and a landing pad
    // restores the caller's level on an exceptional return.
    if let Some(function) = module.get_function_mut("fs_apply_method") {
        function.add_local_exact("$selector", T::I32);
        function.set_body(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $target local.get $count call $fs_brand_method local.tee $selector if local.get $selector return end
             block $miss block $function (result (ref $Function))
               local.get $target br_on_cast $function anyref (ref $Function) drop br $miss end
               struct.get $Function $strict i32.const 16 i32.and i32.eqz br_if $miss
               local.get $adapter ref.cast (ref $Function) struct.get $Function $strict
               global.get $fs_realm_tag i32.xor i32.const -256 i32.and br_if $miss
               i32.const -1 return end i32.const 0"
        ))]);
    }
    if let Some(function) = module.get_function_mut("fs_apply_selected") {
        function.add_local_exact("$level", T::I32);
        function.set_body(vec![W::Identifier(crate::allocator::flat_body(
            "local.get $selector i32.const 0 i32.lt_s if
               call $fs_call_enter local.set $level
               local.get $target local.get $receiver local.get $a local.get $b ref.null any ref.null any
               local.get $count ref.null any call $fs_call_scalar_this
               local.get $level call $fs_call_leave return end
             local.get $selector local.get $target local.get $receiver local.get $a local.get $b
             return_call $fs_collection_call_known"
        ))]);
    }
    if let Some(function) = module.get_function_mut("fs_apply_literal") {
        function.add_local_exact("$selector", T::I32);
        function.add_local_exact("$target", T::Anyref);
        function.add_local_exact("$this", T::Anyref);
        let guard = "block $original
            local.get $callee local.get $prefix call $fs_is_apply_adapter i32.eqz br_if $original
            local.get $prefix i32.const 2 i32.eq
            if local.get $first local.set $target local.get $second local.set $this
            else local.get $receiver local.set $target local.get $first local.set $this end
            local.get $callee local.get $target local.get $count call $fs_apply_method local.tee $selector i32.eqz br_if $original
            local.get $selector local.get $target local.get $this local.get $a local.get $b local.get $count
            return_call $fs_apply_selected end";
        function.body.borrow_mut().insert(0, W::Identifier(crate::allocator::flat_body(guard)));
    }
}
mod descriptor_bags;
mod own_queries;

const OBJECT_METHOD_ENTRY: &str = "(block $function (result (ref $Function)) local.get $target br_on_cast $function anyref (ref $Function) drop br $miss)
               local.tee $f global.get $fs_object_constructor ref.eq i32.eqz br_if $miss
               (block $map (result (ref $PropertyMap)) local.get $f struct.get $Function $properties
                 br_on_cast $map anyref (ref $PropertyMap) drop br $miss)
               local.tee $m struct.get $PropertyMap $shape ref.is_null i32.eqz br_if $miss
               local.get $slot local.get $m struct.get $PropertyMap $size i32.ge_u br_if $miss
               local.get $m struct.get $PropertyMap $entries local.get $slot array.get $PropertyEntriesArray br_on_null $miss
               local.tee $p struct.get $Property $key local.get $name i32.ne br_if $miss
               local.get $p struct.get $Property $flags i32.const 24 i32.and br_if $miss";

/// Give each helper whose built-ins are in the module's code table its fast
/// path. Code indices must be final (after `function_tables::lower`); a unit
/// calls its runtime's helpers.
pub(crate) fn lower(module: &mut WatModule) -> Result<Stats> {
    let mut stats = Stats::default();
    let Some(table) = module.function_tables.get(tarnik_ast::NameText::new("$fs_js_code_table")) else {
        return Ok(stats);
    };
    let entries = table.functions.clone();
    if module.get_function("fs_own_query_kind").is_some() {
        let mut body = String::from("local.get $func ref.test (ref $Function) i32.eqz if i32.const 0 return end
            local.get $func ref.cast (ref $Function) struct.get $Function $func local.set $code ");
        for (i, builtin) in ["$Object_hasOwn", "$Object_hasOwnProperty", "$Object_propertyIsEnumerable",
            "$Object_getOwnPropertyDescriptor", "$Function_call"].iter().enumerate() {
            if let Some(code) = entries.iter().position(|entry| entry == *builtin) {
                body.push_str(&format!("local.get $code i32.const {code} i32.eq if i32.const {} return end ", i + 1));
            }
        }
        body.push_str("i32.const 0");
        crate::ecmascript::raw(module, "fs_own_query_kind", &[("$func", T::Anyref)], Some(T::I32), &[("$code", T::I32)], &body);
    }
    if module.get_function("fs_forwarded_query_kind").is_some() {
        let code = |name: &str| entries.iter().position(|entry| entry == name);
        if let (Some(call), Some(own), Some(enumerable)) =
            (code("$Function_call"), code("$Object_hasOwnProperty"), code("$Object_propertyIsEnumerable")) {
            crate::ecmascript::raw(module, "fs_forwarded_query_kind",
                &[("$func", T::Anyref), ("$receiver", T::Anyref)], Some(T::I32), &[("$code", T::I32)],
                &format!("block $miss
                    (block $callable (result (ref $Function)) local.get $func br_on_cast $callable anyref (ref $Function) drop br $miss)
                    struct.get $Function $func i32.const {call} i32.ne br_if $miss
                    (block $method (result (ref $Function)) local.get $receiver br_on_cast $method anyref (ref $Function) drop br $miss)
                    struct.get $Function $func local.tee $code i32.const {own} i32.eq if i32.const 2 return end
                    local.get $code i32.const {enumerable} i32.eq if i32.const 3 return end end i32.const 0"));
        }
    }
    if module.get_function("fs_call_scalar").is_some() && module.get_function("fs_call_own_query_at").is_some() {
        let forward_call = if module.get_function("fs_intrinsic_call_2").is_some() {
            "local.get $mode i32.const 5 i32.eq if local.get $func local.get $receiver local.get $a local.get $b return_call $fs_intrinsic_call_2 end"
        } else { "" };
        crate::ecmascript::raw(module, "fs_call_own_query_at",
            &[("$func",T::Anyref),("$receiver",T::Anyref),("$a",T::Anyref),("$b",T::Anyref),
              ("$name",T::I32),("$mode",T::I32),("$site",T::I32)], Some(T::Anyref),
            &[("$result",T::Anyref),("$unary",T::I32)],
            &format!("local.get $func local.get $receiver local.get $a local.get $b local.get $name local.get $mode local.get $site
             call $fs_try_own_query local.tee $result call $is_empty i32.eqz if local.get $result return end
             local.get $mode i32.const 2 i32.sub i32.const 1 i32.le_u local.set $unary
             local.get $name if local.get $name call $offset_to_string local.set $result
                local.get $unary if local.get $result local.set $a else local.get $result local.set $b end end
             {forward_call}
             local.get $func local.get $receiver local.get $a local.get $b ref.null any ref.null any
             i32.const 2 local.get $unary i32.sub ref.null any return_call $fs_call_scalar"));
    }
    lower_small_calls(module, &entries);
    for (predicate, builtin) in [("fs_is_slice_callee", "$Array_slice"), ("fs_is_function_call", "$Function_call"), ("fs_is_create_callee", "$Object_create"), ("fs_is_define_callee", "$Object_defineProperty"), ("fs_is_define_properties_callee", "$Object_defineProperties")] {
        if module.get_function(predicate).is_some()
            && let Some(code) = entries.iter().position(|entry| entry == builtin) {
            crate::ecmascript::raw(module, predicate, &[("$func", T::Anyref)], Some(T::I32), &[],
                &format!("local.get $func ref.test (ref $Function) i32.eqz if i32.const 0 return end
                    local.get $func ref.cast (ref $Function) struct.get $Function $func i32.const {code} i32.eq"));
        }
    }
    if module.get_function("fs_object_method_entry").is_some() {
        crate::ecmascript::raw(module, "fs_object_method_entry",
            &[("$target", T::Anyref), ("$name", T::I32), ("$slot", T::I32)], Some(T::ref_null("$Property")),
            &[("$f", T::r#ref("$Function")), ("$m", T::r#ref("$PropertyMap")), ("$p", T::r#ref("$Property"))],
            &format!("block $miss {OBJECT_METHOD_ENTRY} local.get $p return end ref.null $Property"));
    }
    // The latest child proves both absence in the parent and the attributes of
    // the new slot. On this path keep the type tests and epoch check in one
    // Wasm frame. Delegate capacity growth to the shared append.
    if let Some(code) = entries.iter().position(|entry| entry == "$Object_defineProperty")
        && module.get_function("fs_try_define_named_literal").is_some() {
        let params = &[("$func", T::Anyref), ("$target", T::Anyref), ("$name", T::I32),
            ("$value", T::Anyref), ("$flags", T::I32)];
        let callee_guard = format!("
                (block $function (result (ref $Function))
                    local.get $func br_on_cast $function anyref (ref $Function) drop br $miss)
                struct.get $Function $func i32.const {code} i32.ne br_if $miss");
        let append_guard = "(block $ordinary (result (ref $Object))
                    local.get $target br_on_cast $ordinary anyref (ref $Object) drop br $miss)
                local.tee $o struct.get $Object $value ref.is_null i32.eqz br_if $miss
                local.get $o struct.get $Object $identity i32.const 0 i32.lt_s br_if $miss
                local.get $o global.get $global_array_prototype ref.eq br_if $miss
                local.get $o global.get $global_object_prototype ref.eq br_if $miss
                local.get $o struct.get $Object $identity i32.const 536870912 i32.and br_if $miss
                local.get $flags i32.const 8 i32.and i32.eqz if
                global.get $fs_descriptor_epoch global.get $fs_watch_epoch i32.ne br_if $miss
                global.get $fs_descriptor_epoch i32.const 0 i32.le_s br_if $miss
                global.get $global_object_prototype br_on_null $miss struct.get $Object $identity
                i32.const 536870911 i32.and global.get $fs_descriptor_parent_id i32.ne br_if $miss end
                local.get $o struct.get $Object $shape br_on_null $miss
                struct.get $PropertyShape $transition br_on_null $miss local.tee $child
                struct.get $PropertyShape $key local.get $name i32.ne br_if $miss
                local.get $child struct.get $PropertyShape $count i32.const 7 i32.shr_u local.get $flags i32.const 7 i32.and i32.ne br_if $miss
                block $installed local.get $o struct.get $PropertyMap $values local.tee $values array.len
                local.get $o struct.get $PropertyMap $size local.tee $size i32.le_u
                if
                  local.get $size i32.eqz
                  if local.get $o local.get $value ref.null any ref.null any ref.null any array.new_fixed $PropertyValuesArray 4 struct.set $PropertyMap $values
                  else local.get $o local.get $child local.get $name local.get $value call $fs_compact_append br $installed end
                else local.get $values local.get $size local.get $value array.set $PropertyValuesArray end
                local.get $o local.get $child struct.set $PropertyMap $shape
                local.get $o local.get $size i32.const 1 i32.add struct.set $PropertyMap $size
                local.get $o struct.get $PropertyMap $identity i32.const 1073741824 i32.and if call $fs_watch_bump end end";
        let locals = &[("$o", T::r#ref("$Object")), ("$child", T::r#ref("$PropertyShape")),
            ("$size", T::I32), ("$values", T::r#ref("$PropertyValuesArray"))];
        let guard = format!("block $miss {callee_guard} {append_guard}");
        let mut descriptor_locals = locals.to_vec();
        descriptor_locals.extend([("$d", T::r#ref("$Object")), ("$schema", T::r#ref("$PropertyShape")),
            ("$flags", T::I32), ("$name", T::I32), ("$value", T::Anyref)]);
        crate::ecmascript::raw(module, "fs_try_define_descriptor_cached",
            &[("$target", T::Anyref), ("$key", T::Anyref), ("$descriptor", T::Anyref)], Some(T::I32), &descriptor_locals,
            &format!("block $miss
              block $matched
                local.get $key ref.test (ref $StaticString) if
                  local.get $key ref.cast (ref $StaticString) global.get $fs_define_key_static ref.eq br_if $matched
                  br $miss end
                (block $text (result (ref $String))
                  local.get $key br_on_cast $text anyref (ref $String) drop br $miss)
                global.get $fs_define_key_text ref.eq i32.eqz br_if $miss
              end
              global.get $fs_define_key_offset local.set $name
              (block $plain (result (ref $Object))
                local.get $descriptor br_on_cast $plain anyref (ref $Object) drop br $miss)
              local.tee $d struct.get $Object $value ref.is_null i32.eqz br_if $miss
              block $parent_ok
                (block $parent (result (ref $Object))
                  local.get $d struct.get $Object $own_prototype br_on_cast $parent anyref (ref $Object)
                  call $is_null_or_undefined i32.eqz br_if $miss i32.const 8 local.set $flags br $parent_ok)
                global.get $global_object_prototype ref.eq i32.eqz br_if $miss end
              local.get $d struct.get $Object $shape br_on_null $miss local.tee $schema
              global.get $fs_value_descriptor_shape ref.eq i32.eqz if
                local.get $schema global.get $fs_config_descriptor_shape ref.eq i32.eqz br_if $miss
                (block $boolean (result (ref i31))
                  local.get $d struct.get $Object $values i32.const 1 array.get $PropertyValuesArray
                  br_on_cast $boolean anyref (ref i31) drop br $miss)
                i31.get_u local.tee $size i32.const 1 i32.gt_u br_if $miss
                local.get $size i32.const 2 i32.shl local.get $flags i32.or local.set $flags end
              local.get $d struct.get $Object $values i32.const 0 array.get $PropertyValuesArray local.set $value
              {append_guard} i32.const 1 return end i32.const 0"));
        // The producer owns this array until it returns the ordinary bag.
        // Allocate each inner object in its final layout, including distinct
        // writable values, with no JS calls between the allocations.
        let mut bag_params = vec![("$values", T::r#ref("$PropertyValuesArray")), ("$layout", T::I32)];
        for key in ["$k0", "$k1", "$k2", "$k3", "$k4", "$k5"] { bag_params.push((key, T::I32)); }
        let keys = "local.get $k0 local.get $k1 local.get $k2 local.get $k3 local.get $k4 local.get $k5";
        crate::ecmascript::raw(module, "fs_new_descriptor_bag", &bag_params, Some(T::r#ref("$Object")),
            &[("$i", T::I32), ("$n", T::I32), ("$bits", T::I32), ("$shape", T::ref_null("$PropertyShape")),
              ("$cells", T::r#ref("$PropertyValuesArray")), ("$v", T::Anyref)],
            &format!("block $slow
               global.get $fs_compact_properties_enabled i32.eqz br_if $slow
               global.get $fs_value_descriptor_shape ref.is_null br_if $slow
               global.get $fs_config_descriptor_shape ref.is_null br_if $slow
               local.get $layout i32.const 7 i32.and local.set $n
               local.get $layout i32.const 11 i32.shr_u local.set $bits
               loop $next
                 local.get $values local.get $i array.get $PropertyValuesArray local.set $v
                 local.get $bits i32.const 1 i32.and if (result (ref $PropertyValuesArray))
                   global.get $fs_config_descriptor_shape local.set $shape
                   local.get $v i32.const 1 ref.i31 array.new_fixed $PropertyValuesArray 2
                 else
                   global.get $fs_value_descriptor_shape local.set $shape
                   local.get $v array.new_fixed $PropertyValuesArray 1 end local.set $cells
                 local.get $values local.get $i i32.const 0 global.get $fs_empty_property_entries
                 local.get $cells array.len ref.null any i32.const 0 local.get $shape local.get $cells
                 global.get $global_object_prototype ref.null any struct.new $Object array.set $PropertyValuesArray
                 local.get $bits i32.const 1 i32.shr_u local.set $bits
                 local.get $i i32.const 1 i32.add local.tee $i local.get $n i32.lt_u br_if $next end
               local.get $values local.get $layout i32.const 2047 i32.and {keys} return_call $fs_new_literal
             end local.get $values local.get $layout {keys} return_call $fs_new_descriptor_bag_slow"));
        // A verified bag layout fixes the own enumerable keys. Its descriptors
        // and their values remain mutable. Stage only once, even if verification
        // stops partway and ordered conversion must continue at that slot.
        crate::ecmascript::raw(module, "fs_define_bulk_data",
            &[("$target", T::Anyref), ("$source", T::Anyref)], Some(T::I32),
            &[("$o", T::r#ref("$Object")), ("$bag", T::r#ref("$Object")), ("$shape", T::r#ref("$PropertyShape")),
              ("$values", T::r#ref("$PropertyValuesArray")), ("$size", T::I32), ("$i", T::I32)],
            "block $miss
               (block $receiver (result (ref $Object)) local.get $target br_on_cast $receiver anyref (ref $Object) drop br $miss)
               local.tee $o struct.get $Object $value ref.is_null i32.eqz br_if $miss
               local.get $o struct.get $Object $identity i32.const -536870912 i32.and br_if $miss
               local.get $o global.get $global_object_prototype ref.eq br_if $miss
               local.get $o global.get $global_array_prototype ref.eq br_if $miss
               local.get $o struct.get $Object $size br_if $miss
               local.get $o struct.get $Object $shape br_on_null $miss global.get $fs_empty_property_shape ref.eq i32.eqz br_if $miss
               (block $source_bag (result (ref $Object)) local.get $source br_on_cast $source_bag anyref (ref $Object) drop br $miss)
               local.tee $bag struct.get $Object $value ref.is_null i32.eqz br_if $miss
               local.get $bag struct.get $Object $interner ref.is_null i32.eqz br_if $miss
               local.get $bag struct.get $Object $shape br_on_null $miss global.get $fs_bulk_source_shape ref.eq i32.eqz br_if $miss
               global.get $fs_bulk_target_shape br_on_null $miss local.set $shape
               local.get $bag struct.get $Object $size local.tee $size array.new_default $PropertyValuesArray local.set $values
               local.get $bag struct.get $Object $values local.get $values local.get $shape local.get $size call $fs_copy_descriptor_prefix
               local.tee $i local.get $size i32.ne if
                 local.get $o local.get $bag local.get $values local.get $shape i32.const 1 local.get $i return_call $fs_bulk_suffix end
               local.get $o local.get $values struct.set $Object $values local.get $o local.get $size struct.set $Object $size
               local.get $o local.get $shape struct.set $Object $shape i32.const 1 return
             end local.get $target local.get $source return_call $fs_define_bulk_data_slow");
        // The caller already validated the bag and the watched prototype.
        // Consume only matching descriptors. The ordinary conversion resumes
        // at the first mismatch with the receiver still untouched.
        crate::ecmascript::raw(module, "fs_copy_descriptor_prefix",
            &[("$input", T::r#ref("$PropertyValuesArray")), ("$output", T::r#ref("$PropertyValuesArray")),
              ("$layout", T::r#ref("$PropertyShape")), ("$size", T::I32)], Some(T::I32),
            &[("$i", T::I32), ("$d", T::r#ref("$Object")), ("$shape", T::r#ref("$PropertyShape")),
              ("$attrs", T::r#ref("$I32Array")), ("$flags", T::I32), ("$clean", T::I32)],
            "block $end
               local.get $layout struct.get $PropertyShape $attributes br_on_null $end local.set $attrs
               loop $next
                 (block $object (result (ref $Object)) local.get $input local.get $i array.get $PropertyValuesArray
                   br_on_cast $object anyref (ref $Object) drop br $end)
                 local.tee $d struct.get $Object $value ref.is_null i32.eqz br_if $end
              block $parent_ok
                (block $parent (result (ref $Object))
                  local.get $d struct.get $Object $own_prototype br_on_cast $parent anyref (ref $Object)
                  call $is_null_or_undefined i32.eqz br_if $end br $parent_ok)
                global.get $global_object_prototype ref.eq i32.eqz br_if $end
                local.get $clean i32.eqz if
                  global.get $fs_descriptor_epoch global.get $fs_watch_epoch i32.ne br_if $end
                  global.get $fs_descriptor_epoch i32.const 0 i32.le_s br_if $end
                  global.get $global_object_prototype struct.get $Object $identity i32.const 536870911 i32.and
                  global.get $fs_descriptor_parent_id i32.ne br_if $end i32.const 1 local.set $clean end end
                 local.get $d struct.get $Object $shape br_on_null $end local.tee $shape global.get $fs_value_descriptor_shape ref.eq
                 if (result i32) i32.const 0 else
                   local.get $shape global.get $fs_config_descriptor_shape ref.eq i32.eqz br_if $end
                   (block $bool (result (ref i31)) local.get $d struct.get $Object $values i32.const 1 array.get $PropertyValuesArray
                    br_on_cast $bool anyref (ref i31) drop br $end)
                   i31.get_u local.tee $flags i32.const 1 i32.gt_u br_if $end local.get $flags i32.const 2 i32.shl end
                 local.get $attrs local.get $i array.get $I32Array i32.ne br_if $end
                 local.get $output local.get $i local.get $d struct.get $Object $values i32.const 0 array.get $PropertyValuesArray
                 array.set $PropertyValuesArray local.get $i i32.const 1 i32.add local.tee $i local.get $size i32.lt_u br_if $next end
             end local.get $i");
        let operands = "local.get $func local.get $target local.get $name local.get $value local.get $flags";
        crate::ecmascript::raw(module, "fs_try_define_named_literal", params, Some(T::I32), locals,
            &format!("{guard} i32.const 1 return end {operands} return_call $fs_try_define_named_slow"));
        let mut call_params = params.to_vec();
        call_params.insert(1, ("$receiver", T::Anyref));
        crate::ecmascript::raw(module, "fs_call_define_named_literal", &call_params, Some(T::Anyref), locals,
            &format!("{guard} local.get $target return end
                      local.get $func local.get $receiver local.get $target local.get $name local.get $value local.get $flags
                      return_call $fs_call_define_named_slow"));
    }
    let box_number = if module.get_function("fs_box_number").is_some() {
        "call $fs_box_number"
    } else {
        "struct.new $Number"
    };
    let small_numbers = module.globals.contains_key("$fs_small_numbers");
    let regexp_test = regexp_test_ready(module);
    for (intrinsic, name, variant) in variants() {
        let codes: Option<Vec<usize>> = intrinsic
            .builtins
            .iter()
            .map(|builtin| entries.iter().position(|entry| entry == builtin))
            .collect();
        let Some(codes) = codes else { continue };
        let is_char_code = intrinsic.method == "charCodeAt";
        let emit = Emit {
            variant,
            box_number,
            small_numbers,
            narrow_only: is_char_code,
            codes: codes.clone(),
            regexp_test,
        };
        let Some(body) = fast(intrinsic, &emit) else { continue };
        let Some(stub) = module.get_function(name.trim_start_matches('$')) else { continue };
        ensure!(stub.params.len() == intrinsic.arity + 2, "intrinsic signature changed");
        // Intrinsics can be enabled independently of numeric locals. Install
        // imul's dependency here, only when its fast path is actually emitted.
        if intrinsic.method == "imul" && module.get_function("fs_number_to_int32").is_none() {
            module.add_function(crate::numeric_locals::integer_conversion_helper(module)?);
        }
        let mut function = signature(name, variant);
        let need_function_local = codes.len() > 1 || dispatches_itself(intrinsic) || intrinsic.method == "call";
        if need_function_local {
            function.add_local_exact("$function", T::r#ref("$Function"));
        }
        for (local, ty) in body.locals {
            function.add_local_exact(local, ty);
        }
        let check = if dispatches_itself(intrinsic) {
            "local.set $function".to_string()
        } else if !need_function_local {
            format!("struct.get $Function $func i32.const {} i32.ne br_if $fs_slow", codes[0])
        } else {
            let mut c = String::from("local.set $function\n");
            c.push_str(&codes
                .iter()
                .map(|code| format!("local.get $function struct.get $Function $func i32.const {code} i32.eq"))
                .collect::<Vec<_>>()
                .join("\n"));
            c.push_str(&" i32.or".repeat(codes.len() - 1));
            c.push_str(" i32.eqz br_if $fs_slow");
            c
        };
        let slow = if is_char_code {
            let slow_name = format!("{}_slow", name.trim_start_matches('$'));
            let full_emit = Emit { narrow_only: false, codes: codes.clone(), ..emit };
            let full_body = fast(intrinsic, &full_emit).expect("charCodeAt full body");
            let mut slow_fn = signature(&slow_name, variant);
            for (local, ty) in full_body.locals {
                slow_fn.add_local_exact(local, ty);
            }
            slow_fn.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
                "(block $fs_slow
                   (block $fs_code (result (ref $Function))
                     local.get $func br_on_cast $fs_code anyref (ref $Function)
                     drop br $fs_slow)
                   {check}
                   {})
                 {}",
                full_body.text,
                fallback(variant, box_number),
            ))));
            if let Some(existing) = module.get_function_mut(&slow_name) {
                existing.replace(slow_fn);
            } else {
                module.add_function(slow_fn);
            }
            let arg = if variant.unboxed { "local.get $x0" } else { "local.get $a0" };
            format!("local.get $func local.get $this {arg} return_call ${slow_name}")
        } else {
            fallback(variant, box_number)
        };
        // One control instruction per line (crate::exceptions).
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "(block $fs_slow
               (block $fs_code (result (ref $Function))
                 local.get $func br_on_cast $fs_code anyref (ref $Function)
                 drop br $fs_slow)
               {check}
               {})
             {slow}",
            body.text,
        ))));
        module.get_function_mut(name.trim_start_matches('$')).unwrap().replace(function);
        stats.lowered += 1;
    }
    if let Some(code) = entries.iter().position(|entry| entry == "$String_charCodeAt") {
        let test = entries.iter().position(|entry| entry == "$RegExp_test").filter(|_| regexp_test);
        fuse_string_methods(module, code, box_number, small_numbers, test);
    }
    Ok(stats)
}


/// A small linked caller can allocate the same ordinary object as a literal
/// after checking its already evaluated public callee and prototype. The
/// generic helper owns replacement, primitive and other object-kind cases.
pub(crate) fn localize_object_calls(module: &mut WatModule, entries: &crate::function_tables::RuntimeEntries) {
    let Some(code) = entries.get("$Object_create") else { return };
    let mut queries = own_queries::QuerySites::new(entries);
    fn visit(list: &mut [W], used: &mut bool, methods: &mut bool, bags: &mut bool) {
        for op in list {
            if matches!(op, W::Call(n) if n == "$fs_intrinsic_create_1") {
                *op = W::call("$fs_unit_create");
                *used = true;
            } else if matches!(op, W::Call(n) if n == "$fs_read_object_method") {
                *op = W::call("$fs_unit_object_method");
                *methods = true;
            } else if matches!(op, W::Call(n) if n == "$fs_new_descriptor_bag") {
                *bags = true;
            } else { crate::late_cleanup::for_each_list(op, |nested| visit(nested, used, methods, bags)); }
        }
    }
    let mut used = false;
    let mut methods = false;
    let mut bags = false;
    for f in module.functions_mut() {
        let size = match &mut queries {
            Some(queries) => queries.select_and_count(&mut f.body.borrow_mut()),
            None => crate::global_records::instruction_count(&f.body.borrow()),
        };
        if size < crate::global_records::INLINE_CALLER_SIZE {
            visit(&mut f.body.borrow_mut(), &mut used, &mut methods, &mut bags);
        }
    }
    if let Some(queries) = queries { own_queries::emit(module, queries); }
    if methods {
        crate::ecmascript::raw(module, "fs_unit_object_method",
            &[("$target", T::Anyref), ("$name", T::I32), ("$slot", T::I32)], Some(T::Anyref),
            &[("$f", T::r#ref("$Function")), ("$m", T::r#ref("$PropertyMap")), ("$p", T::r#ref("$Property"))],
            &format!("block $miss {OBJECT_METHOD_ENTRY}
              local.get $p struct.get $Property $value return end local.get $target local.get $name return_call $fs_get_call_property"));
    }
    if bags { descriptor_bags::localize(module); }
    if used {
        crate::ecmascript::raw(module, "fs_unit_create",
            &[("$func", T::Anyref), ("$this", T::Anyref), ("$proto", T::Anyref)], Some(T::Anyref), &[],
            &format!("block $miss
              (block $function (result (ref $Function)) local.get $func br_on_cast $function anyref (ref $Function) drop br $miss)
              struct.get $Function $func i32.const {code} i32.ne br_if $miss
              local.get $proto ref.test (ref $Object) i32.eqz br_if $miss
              i32.const 0 global.get $fs_empty_property_entries i32.const 0 ref.null any i32.const 0
              global.get $fs_compact_properties_enabled if (result (ref null $PropertyShape))
                global.get $fs_empty_property_shape else ref.null $PropertyShape end
              global.get $fs_empty_property_values local.get $proto ref.null any struct.new $Object return
             end local.get $func local.get $this local.get $proto return_call $fs_intrinsic_create_1"));
    }
}

/// Unit-local primitive string intrinsics expose their guarded numeric path to
/// Cranelift. The callee was read before the arguments, exactly as before;
/// all misses tail-call the original variant with those same evaluated values.
/// Fuse `[local.tee $recv; name; site; call $fs_*method_at; local.set $callee;
/// <pure>; local.get $callee; local.get $recv; <pure arg>; call $fs_*charCodeAt_1*]`
/// into one 3-cast helper (`$Function`, `$String`, `$StringBytes`) under
/// Cranelift's 50-CLIF-op small-callee inlining threshold. Avoids testing the
/// string receiver twice per character while preserving full lookup + call
/// fallback on cold sites, StaticString, UTF-16, ropes, OOB, or prototype edits.
/// The same walk handles a local argument passed to RegExp.prototype.test
/// when a whole program owns its method lookup and intrinsic.
fn fuse_string_methods(
    module: &mut WatModule,
    code: usize,
    box_number: &'static str,
    small_numbers: bool,
    test_code: Option<usize>,
) {
    if !module.globals.contains_key("$global_string_prototype")
        || module.get_function("fs_read_method_at").is_none()
    {
        return;
    }
    fn is_arg_temp(name: &str) -> bool {
        name.strip_prefix("$arg")
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('_') || rest.bytes().all(|b| b.is_ascii_digit()))
    }
    fn pure_op(w: &W, recv: &str, callee: &str) -> Option<(isize, isize)> {
        match w {
            W::LocalGet(l) if l.as_str() != callee => Some((0, 1)),
            W::GlobalGet(_) | W::I32Const(_) | W::I64Const(_) | W::F64Const(_) | W::RefNull(_) => Some((0, 1)),
            W::LocalSet(l) if l.as_str() != recv && l.as_str() != callee && is_arg_temp(l.as_str()) => Some((1, 0)),
            W::LocalTee(l) if l.as_str() != recv && l.as_str() != callee && is_arg_temp(l.as_str()) => Some((1, 1)),
            W::Drop => Some((1, 0)),
            W::Nop => Some((0, 0)),
            W::F64ConvertI32S | W::F64ConvertI32U | W::F64Neg | W::F64Floor | W::F64Trunc => Some((1, 1)),
            W::F64Add | W::F64Sub | W::F64Mul | W::F64Div | W::I32Add | W::I32Sub | W::I32Mul | W::I32And | W::I32Or | W::I32Xor | W::I32Shl | W::I32ShrS | W::I32ShrU => Some((2, 1)),
            _ => None,
        }
    }
    fn check_pure(ops: &[W], recv: &str, callee: &str, expected: isize) -> bool {
        let mut depth: isize = 0;
        for op in ops {
            let Some((pops, pushes)) = pure_op(op, recv, callee) else { return false };
            if depth < pops {
                return false;
            }
            depth = depth - pops + pushes;
        }
        depth == expected
    }
    fn target_variant(callee: &str) -> Option<(&'static str, &'static str, Variant)> {
        let suffix = callee
            .strip_prefix("$fs_native_fs_intrinsic_charCodeAt_1")
            .or_else(|| callee.strip_prefix("$fs_intrinsic_charCodeAt_1"))?;
        match suffix {
            "" => Some(("$fs_fused_charCodeAt_1", "$fs_intrinsic_charCodeAt_1", Variant { arity: 1, unboxed: false, split: false })),
            "_f64" => Some(("$fs_fused_charCodeAt_1_f64", "$fs_intrinsic_charCodeAt_1_f64", Variant { arity: 1, unboxed: true, split: false })),
            "_split" => Some(("$fs_fused_charCodeAt_1_split", "$fs_intrinsic_charCodeAt_1_split", Variant { arity: 1, unboxed: false, split: true })),
            "_f64_split" => Some(("$fs_fused_charCodeAt_1_f64_split", "$fs_intrinsic_charCodeAt_1_f64_split", Variant { arity: 1, unboxed: true, split: true })),
            _ => None,
        }
    }
    fn rewrite(
        list: &mut Vec<W>,
        used: &mut std::collections::BTreeMap<&'static str, (&'static str, Variant)>,
        test: bool,
        used_test: &mut bool,
    ) {
        let mut p = 0;
        while p < list.len() {
            if test && matches!(list[p], W::LocalTee(_)) && regexp_site(list, p) {
                *used_test = true;
                p += 6;
                continue;
            }
            let mut matched = None;
            if p + 8 < list.len()
                && let W::LocalTee(recv) = &list[p]
                && matches!(&list[p + 1], W::I32Const(_) | W::GlobalGet(_))
                && matches!(&list[p + 2], W::I32Const(_) | W::GlobalGet(_))
                && matches!(&list[p + 3], W::Call(m) if matches!(m.as_str(),
                    "$fs_read_method_at" | "$fs_local_string_method_at" | "$fs_native_string_method_at" | "$fs_unit_string_method_at"))
                && let W::LocalSet(callee) = &list[p + 4]
                && recv != callee
            {
                let limit = (p + 32).min(list.len());
                for split_at in (p + 5)..limit.saturating_sub(2) {
                    if matches!(&list[split_at], W::LocalGet(c) if c == callee)
                        && matches!(&list[split_at + 1], W::LocalGet(r) if r == recv)
                        && check_pure(&list[p + 5..split_at], recv.as_str(), callee.as_str(), 0)
                    {
                        for q in (split_at + 2)..limit {
                            if let W::Call(call_name) = &list[q]
                                && let Some((fused_name, orig_name, variant)) = target_variant(call_name.as_str())
                                && check_pure(&list[split_at + 2..q], recv.as_str(), callee.as_str(), 1)
                            {
                                matched = Some((split_at, q, fused_name, orig_name, variant));
                                break;
                            }
                        }
                        break;
                    }
                }
            }
            if let Some((split_at, q, fused_name, orig_name, variant)) = matched {
                used.insert(fused_name, (orig_name, variant));
                let recv_name = match &list[p] { W::LocalTee(r) => r.clone(), _ => unreachable!() };
                let name_op = list[p + 1].clone();
                let site_op = list[p + 2].clone();
                let mid = list[p + 5..split_at].to_vec();
                let arg_ops = list[split_at + 2..q].to_vec();
                let mut rep = Vec::with_capacity(mid.len() + arg_ops.len() + 6);
                rep.push(W::LocalSet(recv_name.clone()));
                rep.extend(mid);
                rep.push(W::LocalGet(recv_name));
                rep.extend(arg_ops);
                rep.push(name_op);
                rep.push(site_op);
                rep.push(W::call(fused_name));
                let rep_len = rep.len();
                list.splice(p..=q, rep);
                p += rep_len;
                continue;
            }
            for nested in tarnik_ast::rewrite::nested_lists(&list[p]) {
                rewrite(&mut nested.borrow_mut(), used, test, used_test);
            }
            p += 1;
        }
    }
    let mut used = std::collections::BTreeMap::new();
    let mut used_test = false;
    for f in module.functions_mut() {
        if !f.name.starts_with("fs_intrinsic_") && !f.name.starts_with("fs_native_fs_intrinsic_") && !f.name.starts_with("fs_fused_") {
            rewrite(&mut f.body.borrow_mut(), &mut used, test_code.is_some(), &mut used_test);
        }
    }
    if used_test && let Some(test) = test_code {
        // The method and late branch probes share the same builtin id. A
        // linked unit's own code table contains no runtime entries.
        let name = "$fs_test_builtin_code";
        module.globals.insert(name.into(), tarnik_ast::Global {
            name: name.into(), ty: T::I32, mutable: false, init: vec![W::I32Const(test as i32)],
        });
        define_regexp_method(module, false);
    }
    for (fused_name, (orig_name, variant)) in used {
        if module.get_function(fused_name.trim_start_matches('$')).is_some() {
            continue;
        }
        let mut f = WatFunction::new(fused_name.trim_start_matches('$'));
        f.add_param("$this", &T::Anyref);
        if variant.unboxed {
            f.add_param("$x0", &T::F64);
        } else {
            f.add_param("$a0", &T::Anyref);
        }
        f.add_param("$name", &T::I32);
        f.add_param("$site", &T::I32);
        if variant.split {
            f.results = vec![T::F64, T::Anyref];
            f.add_local_exact("$fs_result", T::Anyref);
        } else {
            f.add_result(T::Anyref);
        }
        for (local, ty) in [
            ("$proto", T::r#ref("$Object")),
            ("$text", T::r#ref("$String")),
            ("$plan", T::I32),
            ("$i0", T::I32),
            ("$code", T::I32),
        ] {
            f.add_local_exact(local, ty);
        }
        if !variant.unboxed {
            f.add_local_exact("$x0", T::F64);
        }
        let emit = Emit {
            variant,
            box_number,
            small_numbers,
            narrow_only: true,
            codes: vec![code],
            regexp_test: false,
        };
        let finish = emit.unsigned_result("$code");
        let arg = if variant.unboxed { "local.get $x0" } else { "local.get $a0" };
        f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "(block $fs_slow
               local.get $site i32.load offset=24 i32.const 131069 i32.ne br_if $fs_slow
               global.get $global_string_prototype br_on_null $fs_slow local.tee $proto
               (block $fs_shape_ok (param (ref $Object)) (result (ref $PropertyShape))
                 struct.get $PropertyMap $shape br_on_non_null $fs_shape_ok
                 local.get $site i32.const 0 i32.store offset=24 br $fs_slow)
               struct.get $PropertyShape $id
               local.get $site i32.load offset=28 local.tee $plan i32.const 16 i32.shr_u i32.ne
               if local.get $site i32.const 0 i32.store offset=24 br $fs_slow end
               (block $fs_fn (result (ref $Function))
                 local.get $proto struct.get $PropertyMap $values
                 local.get $plan i32.const 65535 i32.and array.get $PropertyValuesArray
                 br_on_cast $fs_fn anyref (ref $Function) drop br $fs_slow)
               struct.get $Function $func i32.const {code} i32.ne br_if $fs_slow
               {num}{idx}(block $fs_text (result (ref $String))
                 local.get $this br_on_cast $fs_text anyref (ref $String) drop br $fs_slow)
               local.tee $text struct.get $String $length local.get $i0 i32.gt_u i32.eqz br_if $fs_slow
               (block $fs_bytes (result (ref $StringBytes))
                 local.get $text struct.get $String $data
                 br_on_cast $fs_bytes anyref (ref $StringBytes) drop br $fs_slow)
               local.get $text struct.get $String $info i32.const 536870911 i32.and
               local.get $i0 i32.add array.get_u $StringBytes local.set $code {finish})
             local.get $this local.get $name local.get $site call $fs_read_method_at
             local.get $this {arg} return_call {orig_name}",
            num = emit.number(0),
            idx = integer(0),
        ))));
        module.add_function(f);
    }
}

pub(crate) fn localize_strings(module: &mut WatModule, entries: &crate::function_tables::RuntimeEntries) {
    if !crate::native_ops::enabled("STRING") { return; }
    let small_numbers = module.globals.contains_key("$fs_small_numbers");
    let test = entries.get("$RegExp_test").filter(|_| regexp_test_ready(module));
    let can_test = test.is_some();
    if let Some(code) = entries.get("$String_charCodeAt") {
        fuse_string_methods(module, code as usize, "struct.new $Number", small_numbers, test.map(|n| n as usize));
    }
    fn visit(list: &mut Vec<W>, looping: bool, can_test: bool, used: &mut std::collections::BTreeSet<String>) {
        for w in list {
            if let W::Call(name) = w {
                // charCodeAt and RegExp.prototype.test are hot in straight-line
                // functions too (encodeEntities, tokenizers, validators).
                if (looping && ["$fs_intrinsic_charAt_1", "$fs_intrinsic_codePointAt_1"].iter()
                    .any(|prefix| name.starts_with(prefix)))
                    || name.starts_with("$fs_intrinsic_charCodeAt_1")
                    || (can_test && name.starts_with("$fs_intrinsic_test_1"))
                {
                    used.insert(name.to_string());
                    *name = format!("$fs_native_{}", name.trim_start_matches('$')).into();
                }
            } else {
                let looping = looping || matches!(w, W::Loop { .. });
                for l in tarnik_ast::rewrite::nested_lists(w) { visit(&mut l.borrow_mut(), looping, can_test, used); }
            }
        }
    }
    let mut used = std::collections::BTreeSet::new();
    for f in module.functions_mut() { visit(&mut f.body.borrow_mut(), false, can_test, &mut used); }
    let small_numbers = module.globals.contains_key("$fs_small_numbers");
    for (intrinsic, name, variant) in variants().filter(|(_, name, _)| used.contains(*name)) {
        let codes: Option<Vec<usize>> = intrinsic.builtins.iter().map(|name| entries.get(name).map(|n| n as usize)).collect();
        let codes = codes.expect("localized intrinsic code entry");
        let emit = Emit {
            variant,
            box_number: "struct.new $Number",
            small_numbers,
            narrow_only: intrinsic.method == "charCodeAt",
            codes: codes.clone(),
            regexp_test: can_test,
        };
        let body = fast(intrinsic, &emit).expect("localized intrinsic body");
        let mut f = signature(&format!("$fs_native_{}", name.trim_start_matches('$')), variant);
        for (local, ty) in body.locals { f.add_local_exact(local, ty); }
        let check = format!("struct.get $Function $func i32.const {} i32.ne br_if $fs_slow", codes[0]);
        let arguments = (0..variant.arity).map(|i| format!("local.get ${}{i}", if variant.unboxed { "x" } else { "a" })).collect::<Vec<_>>().join(" ");
        f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "block $fs_slow
               (block $fs_code (result (ref $Function))
                 local.get $func br_on_cast $fs_code anyref (ref $Function)
                 drop br $fs_slow)
               {check} {}
             end
             local.get $func local.get $this {arguments} return_call {name}", body.text))));
        module.add_function(f);
    }
}

pub(crate) fn fn_call_lowering_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OFFSCRIPT_FN_CALL_LOWERING").is_none_or(|v| v != "0"))
}

pub(crate) fn array_hof_inline_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OFFSCRIPT_ARRAY_HOF_INLINE").is_none_or(|v| v != "0"))
}

const UNIT_FN_CALL_SLOT_GLOBAL: &str = "$fs_unit_fn_call_slot";
const WHOLE_FN_CALL_SLOT_GLOBAL: &str = "$fs_whole_fn_call_slot";

/// Direct promoted-unit `fn.call(thisArg, a0..a3)` lowering: eliminates
/// `$fs_unit_query_method` cross-module checks, `$fs_call_own_query_at` /
/// `$fs_intrinsic_call_3` / `$fs_scalar_function_call` intermediate frames,
/// and `$fs_call_wide` `$JSArgs` allocations for 5-arg `.call`, dispatching
/// `PLAIN` targets via a tail `return_call_indirect $fs_scalar_code_table`.
pub(crate) fn localize_function_calls(
    module: &mut WatModule,
    entries: &crate::function_tables::RuntimeEntries,
    has_scalar_this: bool,
) {
    if !has_scalar_this { return; }
    let Some(fn_call_code) = entries.get("$Function_call") else { return };
    let has_own_code = entries.get("$Object_hasOwnProperty");
    let prop_enum_code = entries.get("$Object_propertyIsEnumerable");
    lower_function_calls(module, fn_call_code, has_own_code, prop_enum_code, None, true);
}

/// Whole-program companion to `localize_function_calls`, restricting rewrites
/// to the program's own functions.
pub(crate) fn lower_function_calls_whole(
    module: &mut WatModule,
    entries: &[tarnik_ast::Name],
    program: Option<&std::collections::BTreeSet<String>>,
) {
    lower_array_callback_loops_whole(module, entries, program);
    let find = |name: &str| entries.iter().position(|e| e == name).and_then(|i| i32::try_from(i).ok());
    let Some(fn_call_code) = find("$Function_call") else { return };
    let has_own_code = find("$Object_hasOwnProperty");
    let prop_enum_code = find("$Object_propertyIsEnumerable");
    lower_function_calls(module, fn_call_code, has_own_code, prop_enum_code, program, false);
}

fn lower_function_calls(
    module: &mut WatModule,
    fn_call_code: i32,
    has_own_code: Option<i32>,
    prop_enum_code: Option<i32>,
    program: Option<&std::collections::BTreeSet<String>>,
    is_unit: bool,
) {
    let has_scalar = module.get_function("fs_call_scalar").is_some();
    let has_fixed_scalar = [
        module.get_function("fs_call_scalar0").is_some(),
        module.get_function("fs_call_scalar1").is_some(),
        module.get_function("fs_call_scalar2").is_some(),
        module.get_function("fs_call_scalar3").is_some(),
    ];
    if !fn_call_lowering_enabled()
        || (!has_scalar && !has_fixed_scalar.iter().any(|&b| b))
        || module.get_function("fs_read_method_at").is_none()
        || !module.globals.contains_key("$global_function_prototype")
        || !module.globals.contains_key("$fs_realm_tag")
        || !module.globals.contains_key("$global_strict_mode")
        || (!is_unit && (module.get_function("fs_call_scalar_this").is_none()
            || !module.globals.contains_key("$fs_scalar_code")))
    {
        return;
    }
    let call_bytes: Vec<u8> = "call".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let Some(call_offset) = module.data_offset_of(&call_bytes).and_then(|o| i32::try_from(o).ok()) else {
        return;
    };
    let shift = ((call_offset as u32).wrapping_mul(-1028477387i32 as u32) >> 26) & 63;
    let call_key_bit = (1u64 << shift) as i64;
    let has_wide = module.get_function("fs_call_wide").is_some();
    let has_wide8 = module.get_function("fs_call_wide8").is_some();
    let has_unit_own_query_5 = module.get_function("fs_unit_own_query_5").is_some();
    let has_call_own_query_at = module.get_function("fs_call_own_query_at").is_some();
    let has_scalar_explicit = !is_unit && module.get_function("fs_call_scalar_explicit").is_some();

    fn site_expr_len(list: &[W], at: usize) -> Option<usize> {
        if let Some([W::GlobalGet(n), W::I32Const(_), W::I32Add]) = list.get(at..at + 3)
            && n.starts_with("$fs_unit_data_")
        {
            return Some(3);
        }
        match list.get(at)? {
            W::I32Const(_) => Some(1),
            W::GlobalGet(n) if n.starts_with("$fs_unit_data_") => Some(1),
            _ => None,
        }
    }
    fn site_expr_back_len(list: &[W], end_inclusive: usize) -> Option<usize> {
        if end_inclusive >= 2
            && let [W::GlobalGet(n), W::I32Const(_), W::I32Add] = &list[end_inclusive - 2..=end_inclusive]
            && n.starts_with("$fs_unit_data_")
        {
            return Some(3);
        }
        match list.get(end_inclusive)? {
            W::I32Const(_) => Some(1),
            W::GlobalGet(n) if n.starts_with("$fs_unit_data_") => Some(1),
            _ => None,
        }
    }
    fn is_arg_temp(name: &str) -> bool {
        name.strip_prefix("$arg")
            .is_some_and(|rest| {
                rest.is_empty()
                    || rest.starts_with('-')
                    || rest.starts_with('_')
                    || rest.bytes().all(|b| b.is_ascii_digit())
            })
    }
    fn is_pure_global(name: &str, module: &WatModule) -> bool {
        name.starts_with("$fs_constant_string_")
            || name.starts_with("$fs_constant_number_")
            || name.starts_with("$fs_unit_data_")
            || matches!(name, "$global_null" | "$global_undefined" | "$global_object")
            || module.globals.get(name).is_some_and(|g| !g.mutable)
    }
    fn pure_op(w: &W, recv: &str, callee: &str, module: &WatModule) -> Option<(isize, isize)> {
        match w {
            W::LocalGet(l) if l.as_str() != callee => Some((0, 1)),
            W::GlobalGet(g) if is_pure_global(g.as_str(), module) => Some((0, 1)),
            W::I32Const(_) | W::I64Const(_) | W::F64Const(_) | W::RefNull(_) => Some((0, 1)),
            W::RefI31 => Some((1, 1)),
            W::StructNew(ty) if ty == "$Number" => Some((1, 1)),
            W::Call(c) if matches!(c.as_str(), "$fs_box_number" | "$new_number" | "$new_boolean") => Some((1, 1)),
            W::LocalSet(l) if l.as_str() != recv && l.as_str() != callee && is_arg_temp(l.as_str()) => Some((1, 0)),
            W::LocalTee(l) if l.as_str() != recv && l.as_str() != callee && is_arg_temp(l.as_str()) => Some((1, 1)),
            W::Drop => Some((1, 0)),
            W::Nop => Some((0, 0)),
            W::F64ConvertI32S | W::F64ConvertI32U | W::F64Neg | W::F64Floor | W::F64Trunc => Some((1, 1)),
            W::F64Add | W::F64Sub | W::F64Mul | W::F64Div | W::I32Add | W::I32Sub | W::I32Mul | W::I32And | W::I32Or | W::I32Xor | W::I32Shl | W::I32ShrS | W::I32ShrU => Some((2, 1)),
            _ => None,
        }
    }
    fn check_pure(ops: &[W], recv: &str, callee: &str, expected: isize, module: &WatModule) -> bool {
        let mut depth: isize = 0;
        for op in ops {
            let Some((pops, pushes)) = pure_op(op, recv, callee, module) else { return false };
            if depth < pops { return false; }
            depth = depth - pops + pushes;
        }
        depth == expected
    }
    fn count_local_gets(list: &[W], counts: &mut std::collections::HashMap<tarnik_ast::Name, usize>) {
        for w in list {
            match w {
                W::LocalGet(l) => *counts.entry(l.clone()).or_default() += 1,
                W::Identifier(raw) => {
                    for tok in raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')')) {
                        if tok.starts_with("$callee") {
                            *counts.entry(tok.into()).or_default() += 2;
                        }
                    }
                }
                _ => {
                    for nested in tarnik_ast::rewrite::nested_lists(w) {
                        count_local_gets(&nested.borrow(), counts);
                    }
                }
            }
        }
    }

    #[derive(Default)]
    struct Used {
        method: bool,
        unit_call: [bool; 6],
        fused_call: [bool; 6],
        wide8_fallback: bool,
    }

    enum FusedMatch {
        Standard { site_len: usize, split_at: usize, q: usize, arity: usize, arg_end: usize },
        OwnQuery { site_len: usize, split_at: usize, q: usize, arg_end: usize, qsite: Vec<W> },
    }

    #[allow(clippy::too_many_arguments)]
    fn rewrite(
        module: &WatModule,
        list: &mut Vec<W>,
        call_offset: i32,
        has_wide: bool,
        has_wide8: bool,
        is_unit: bool,
        get_counts: &std::collections::HashMap<tarnik_ast::Name, usize>,
        call_locals: &mut std::collections::HashSet<tarnik_ast::Name>,
        used: &mut Used,
    ) {
        let mut p = 0;
        while p < list.len() {
            // Pattern A: Fused pure-argument `fn.call(a0..a_{k-1})` (k in 0..=5).
            let mut fused = None;
            if p + 6 < list.len()
                && let W::LocalTee(recv) = &list[p]
                && list[p + 1].data_identity() == Some(call_offset)
                && let Some(site_len) = site_expr_len(list, p + 2)
                && p + 3 + site_len < list.len()
                && matches!(
                    &list[p + 2 + site_len],
                    W::Call(m) if matches!(
                        m.as_str(),
                        "$fs_unit_query_method"
                            | "$fs_query_method_at"
                            | "$fs_read_method_at"
                            | "$fs_unit_method_at"
                    )
                )
                && let W::LocalSet(callee) = &list[p + 3 + site_len]
                && recv != callee
                && callee.starts_with("$callee")
                && get_counts.get(callee).copied() == Some(1)
            {
                let after_set = p + 4 + site_len;
                let limit = (after_set + 48).min(list.len());
                for split_at in after_set..limit.saturating_sub(2) {
                    if matches!(&list[split_at], W::LocalGet(c) if c == callee)
                        && matches!(&list[split_at + 1], W::LocalGet(r) if r == recv)
                        && check_pure(&list[after_set..split_at], recv.as_str(), callee.as_str(), 0, module)
                    {
                        for q in (split_at + 2)..limit {
                            match &list[q] {
                                W::Call(c) if c == "$fs_call_scalar" && q >= split_at + 8 => {
                                    if list[q - 1] == W::ref_null_any()
                                        && let W::I32Const(arity @ 0..=4) = list[q - 2]
                                    {
                                        let arity = arity as usize;
                                        let pad = 4 - arity;
                                        let arg_end = q - 2 - pad;
                                        if arg_end >= split_at + 2
                                            && list[arg_end..q - 2].iter().all(|w| *w == W::ref_null_any())
                                            && check_pure(&list[split_at + 2..arg_end], recv.as_str(), callee.as_str(), arity as isize, module)
                                        {
                                            fused = Some(FusedMatch::Standard { site_len, split_at, q, arity, arg_end });
                                            break;
                                        }
                                    }
                                }
                                W::Call(c)
                                    if matches!(
                                        c.as_str(),
                                        "$fs_call_scalar0"
                                            | "$fs_call_scalar1"
                                            | "$fs_call_scalar2"
                                            | "$fs_call_scalar3"
                                    ) =>
                                {
                                    let arity = (c.as_bytes()[c.len() - 1] - b'0') as usize;
                                    if check_pure(
                                        &list[split_at + 2..q],
                                        recv.as_str(),
                                        callee.as_str(),
                                        arity as isize,
                                        module,
                                    ) {
                                        fused = Some(FusedMatch::Standard {
                                            site_len,
                                            split_at,
                                            q,
                                            arity,
                                            arg_end: q,
                                        });
                                        break;
                                    }
                                }
                                W::Call(c) if c == "$fs_intrinsic_call_3" => {
                                    if check_pure(&list[split_at + 2..q], recv.as_str(), callee.as_str(), 3, module) {
                                        fused = Some(FusedMatch::Standard { site_len, split_at, q, arity: 3, arg_end: q });
                                        break;
                                    }
                                }
                                W::Call(c) if matches!(c.as_str(), "$fs_unit_own_query_5" | "$fs_call_own_query_at") && q >= split_at + 5 => {
                                    if let Some(qlen) = site_expr_back_len(list, q - 1)
                                        && q >= split_at + 4 + qlen
                                        && list[q - qlen - 1] == W::I32Const(5)
                                        && list[q - qlen - 2] == W::I32Const(0)
                                    {
                                        let arg_end = q - qlen - 2;
                                        if check_pure(&list[split_at + 2..arg_end], recv.as_str(), callee.as_str(), 2, module) {
                                            let qsite = list[q - qlen..q].to_vec();
                                            fused = Some(FusedMatch::OwnQuery { site_len, split_at, q, arg_end, qsite });
                                            break;
                                        }
                                    }
                                }
                                W::Call(c) if has_wide && c == "$fs_call_wide" && q >= split_at + 10 => {
                                    if list[q - 1] == W::ref_null_any()
                                        && list[q - 2] == W::I32Const(5)
                                        && list[q - 3] == W::ref_null_any()
                                        && check_pure(&list[split_at + 2..q - 3], recv.as_str(), callee.as_str(), 5, module)
                                    {
                                        fused = Some(FusedMatch::Standard { site_len, split_at, q, arity: 5, arg_end: q - 3 });
                                        break;
                                    }
                                }
                                W::Call(c) if has_wide8 && c == "$fs_call_wide8" && q >= split_at + 12 => {
                                    if list[q - 1] == W::ref_null_any()
                                        && list[q - 2] == W::I32Const(5)
                                        && list[q - 5..q - 2].iter().all(|w| *w == W::ref_null_any())
                                        && check_pure(&list[split_at + 2..q - 5], recv.as_str(), callee.as_str(), 5, module)
                                    {
                                        used.wide8_fallback = true;
                                        fused = Some(FusedMatch::Standard { site_len, split_at, q, arity: 5, arg_end: q - 5 });
                                        break;
                                    }
                                }
                                _ => {}
                            }
                        }
                        break;
                    }
                }
            }
            if let Some(matched) = fused {
                let recv_name = match &list[p] { W::LocalTee(r) => r.clone(), _ => unreachable!() };
                let name_op = list[p + 1].clone();
                let (site_len, split_at, q, arity, arg_end, extra) = match matched {
                    FusedMatch::Standard { site_len, split_at, q, arity, arg_end } => (site_len, split_at, q, arity, arg_end, None),
                    FusedMatch::OwnQuery { site_len, split_at, q, arg_end, qsite } => (site_len, split_at, q, 2, arg_end, Some(qsite)),
                };
                used.fused_call[arity] = true;
                let site_ops = list[p + 2..p + 2 + site_len].to_vec();
                let mid = list[p + 4 + site_len..split_at].to_vec();
                let arg_ops = list[split_at + 2..arg_end].to_vec();
                let mut rep = Vec::with_capacity(mid.len() + arg_ops.len() + site_ops.len() + 8);
                rep.push(W::LocalSet(recv_name.clone()));
                rep.extend(mid);
                rep.push(W::LocalGet(recv_name));
                rep.extend(arg_ops);
                rep.push(name_op);
                rep.extend(site_ops);
                if let Some(qsite) = extra {
                    rep.extend(qsite);
                }
                let fused_prefix = if is_unit { "$fs_fused_fn_call_" } else { "$fs_whole_fused_fn_call_" };
                rep.push(W::call(format!("{fused_prefix}{arity}")));
                let rep_len = rep.len();
                list.splice(p..=q, rep);
                p += rep_len;
                continue;
            }

            // Pattern B: Non-fused `.call` method read (`$fs_unit_query_method` / `$fs_query_method_at` / `$fs_read_method_at`).
            if p + 2 < list.len()
                && list[p].data_identity() == Some(call_offset)
                && let Some(site_len) = site_expr_len(list, p + 1)
                && p + 1 + site_len < list.len()
                && matches!(
                    &list[p + 1 + site_len],
                    W::Call(m) if matches!(
                        m.as_str(),
                        "$fs_unit_query_method"
                            | "$fs_query_method_at"
                            | "$fs_read_method_at"
                            | "$fs_unit_method_at"
                    )
                )
            {
                let call_at = p + 1 + site_len;
                list[call_at] = W::call(if is_unit { "$fs_unit_fn_call_method" } else { "$fs_whole_fn_call_method" });
                used.method = true;
                if let Some(W::LocalSet(callee) | W::LocalTee(callee)) = list.get(call_at + 1) {
                    call_locals.insert(callee.clone());
                    p = call_at + 2;
                } else {
                    p = call_at + 1;
                }
                continue;
            }

            // Pattern C: Non-fused `.call` call dispatch.
            if let W::Call(c) = &list[p] {
                let call_prefix = if is_unit { "$fs_unit_fn_call_" } else { "$fs_whole_fn_call_" };
                if c == "$fs_intrinsic_call_3" {
                    list[p] = W::call(format!("{call_prefix}3"));
                    used.unit_call[3] = true;
                    p += 1;
                    continue;
                }
                if matches!(
                    c.as_str(),
                    "$fs_call_scalar0" | "$fs_call_scalar1" | "$fs_call_scalar2" | "$fs_call_scalar3"
                ) && !call_locals.is_empty()
                {
                    let arity = (c.as_bytes()[c.len() - 1] - b'0') as usize;
                    if let Some(slices) =
                        crate::call_protocol::operand_slices(module, &list[..p], 2 + arity)
                        && let [W::LocalGet(callee)] = slices[0]
                        && call_locals.contains(callee)
                    {
                        list[p] = W::call(format!("{call_prefix}{arity}"));
                        used.unit_call[arity] = true;
                        p += 1;
                        continue;
                    }
                }
                if c == "$fs_call_scalar" && !call_locals.is_empty() && p >= 8
                    && list[p - 1] == W::ref_null_any()
                    && let W::I32Const(arity @ 0..=4) = list[p - 2]
                {
                    let arity = arity as usize;
                    let pad = 4 - arity;
                    if p >= pad + 2
                        && list[p - 2 - pad..p - 2].iter().all(|w| *w == W::ref_null_any())
                        && let Some(slices) = crate::call_protocol::operand_slices(module, &list[..p], 8)
                        && let [W::LocalGet(callee)] = slices[0]
                        && call_locals.contains(callee)
                    {
                        let cut = p - 2 - pad;
                        list.splice(cut..=p, [W::call(format!("{call_prefix}{arity}"))]);
                        used.unit_call[arity] = true;
                        p = cut + 1;
                        continue;
                    }
                }
                if has_wide && c == "$fs_call_wide" && !call_locals.is_empty() && p >= 10
                    && list[p - 1] == W::ref_null_any()
                    && list[p - 2] == W::I32Const(5)
                    && list[p - 3] == W::ref_null_any()
                    && let Some(slices) = crate::call_protocol::operand_slices(module, &list[..p], 10)
                    && let [W::LocalGet(callee)] = slices[0]
                    && call_locals.contains(callee)
                {
                    let cut = p - 3;
                    list.splice(cut..=p, [W::call(format!("{call_prefix}5"))]);
                    used.unit_call[5] = true;
                    p = cut + 1;
                    continue;
                }
                if has_wide8 && c == "$fs_call_wide8" && !call_locals.is_empty() && p >= 12
                    && list[p - 1] == W::ref_null_any()
                    && list[p - 2] == W::I32Const(5)
                    && list[p - 5..p - 2].iter().all(|w| *w == W::ref_null_any())
                    && let Some(slices) = crate::call_protocol::operand_slices(module, &list[..p], 12)
                    && let [W::LocalGet(callee)] = slices[0]
                    && call_locals.contains(callee)
                {
                    let cut = p - 5;
                    list.splice(cut..=p, [W::call(format!("{call_prefix}5"))]);
                    used.unit_call[5] = true;
                    used.wide8_fallback = true;
                    p = cut + 1;
                    continue;
                }
            }

            if let W::LocalSet(l) | W::LocalTee(l) = &list[p] {
                call_locals.remove(l);
            }

            for nested in tarnik_ast::rewrite::nested_lists(&list[p]) {
                rewrite(module, &mut nested.borrow_mut(), call_offset, has_wide, has_wide8, is_unit, get_counts, call_locals, used);
            }
            p += 1;
        }
    }

    let own: Vec<tarnik_ast::Name> = module
        .functions()
        .iter()
        .filter(|f| {
            let n = f.name.as_str();
            if n.starts_with("fs_intrinsic_")
                || n.starts_with("fs_native_")
                || n.starts_with("fs_fused_")
                || n.starts_with("fs_unit_")
                || n.starts_with("fs_whole_")
                || n.starts_with("fs_local_")
                || n.starts_with("fs_scalar_function_")
                || n.starts_with("fs_scalar_invoke")
                || n.starts_with("fs_scalar_apply")
                || n.starts_with("fs_call_")
                || n.starts_with("fs_query_")
                || n.starts_with("fs_read_")
                || n.starts_with("Function_")
            {
                return false;
            }
            program.is_none_or(|p| p.contains(n.trim_start_matches("fs_scalar_body_")))
        })
        .map(|f| f.name.clone())
        .collect();

    let mut used = Used::default();
    for name in &own {
        let body = module.get_function(name).unwrap().body.clone();
        let mut get_counts = std::collections::HashMap::new();
        count_local_gets(&body.borrow(), &mut get_counts);
        let mut call_locals = std::collections::HashSet::new();
        rewrite(module, &mut body.borrow_mut(), call_offset, has_wide, has_wide8, is_unit, &get_counts, &mut call_locals, &mut used);
    }

    let plain = crate::call_protocol::PLAIN;
    let agnostic = crate::call_protocol::AGNOSTIC;
    let mask = !(255 ^ plain);
    let flip_bits = 1 | agnostic;

    let non_plain_dispatcher = if has_scalar_explicit {
        "$fs_call_scalar_explicit"
    } else {
        "$fs_call_scalar_this"
    };
    let dispatch_fn = |this_expr: &str, forwarded: &str, fwd_count: usize| -> String {
        format!(
            "local.get $fn struct.get $Function $strict
             global.get $fs_realm_tag global.get $global_strict_mode i32.or i32.const {plain} i32.or
             i32.xor local.tee $flags
             i32.const {mask} i32.and
             local.get $flags i32.const {flip_bits} i32.and i32.const 1 i32.eq
             i32.or
             if
               local.get $fn {this_expr} {forwarded} i32.const {fwd_count} ref.null any
               return_call {non_plain_dispatcher}
             end
             local.get $fn struct.get $Function $scope
             local.get $fn struct.get $Function $builtin i32.const 0 i32.lt_s
             if (result anyref) local.get $fn struct.get $Function $this else {this_expr} end
             {forwarded} i32.const {fwd_count} ref.null any
             local.get $fn struct.get $Function $func local.tee $code global.set $fs_scalar_code
             local.get $code return_call_indirect $fs_scalar_code_table (type $fs_scalar_signature)"
        )
    };

    // Upgrade `$fs_unit_own_query_5` miss path so non-hasOwnProperty 2-arg `.call`
    // sites (e.g. string-literal 2nd arg or side-effecting args) skip all 6 fallback frames.
    if has_unit_own_query_5 && let (Some(has_own), Some(prop_enum)) = (has_own_code, prop_enum_code)
        && let Some(q5) = module.get_function_mut("fs_unit_own_query_5")
    {
        let tail = "local.get $func local.get $receiver local.get $a local.get $b local.get $name local.get $mode local.get $site return_call $fs_call_own_query_at";
        let mut patched = false;
        {
            let mut body = q5.body.borrow_mut();
            if let Some(W::Identifier(text)) = body.last_mut()
                && let Some(prefix) = text.trim_end().strip_suffix(tail)
            {
                let disp = dispatch_fn("local.get $a", "local.get $b ref.null any ref.null any ref.null any", 1);
                let new_body = format!(
                    "{prefix}
                     block $slow
                       (block $cf (result (ref $Function))
                         local.get $func br_on_cast $cf anyref (ref $Function) drop br $slow)
                       local.tee $fn struct.get $Function $func i32.const {fn_call_code} i32.ne br_if $slow
                       local.get $fn struct.get $Function $strict global.get $fs_realm_tag i32.xor i32.const -256 i32.and br_if $slow
                       (block $rf (result (ref $Function))
                         local.get $receiver br_on_cast $rf anyref (ref $Function) drop br $slow)
                       local.tee $fn struct.get $Function $func local.tee $code
                       i32.const {has_own} i32.eq local.get $code i32.const {prop_enum} i32.eq i32.or br_if $slow
                       local.get $name if local.get $name call $offset_to_string local.set $b end
                       {disp}
                     end
                     {tail}"
                );
                *text = crate::allocator::flat_body(&new_body);
                patched = true;
            }
        }
        if patched {
            q5.add_local_exact("$fn", T::r#ref("$Function"));
        }
    }

    let slot_global = if is_unit { UNIT_FN_CALL_SLOT_GLOBAL } else { WHOLE_FN_CALL_SLOT_GLOBAL };
    let method_name = if is_unit { "fs_unit_fn_call_method" } else { "fs_whole_fn_call_method" };
    let need_slot_global = used.method || used.fused_call.iter().any(|&b| b);
    if need_slot_global && !module.globals.contains_key(slot_global) {
        module.globals.insert(
            slot_global.into(),
            tarnik_ast::Global {
                name: slot_global.into(),
                ty: T::I32,
                mutable: true,
                init: vec![W::I32Const(1)],
            },
        );
    }

    if used.method && module.get_function(method_name).is_none() {
        crate::ecmascript::raw(
            module,
            method_name,
            &[("$target", T::Anyref), ("$name", T::I32), ("$site", T::I32)],
            Some(T::Anyref),
            &[
                ("$fn", T::r#ref("$Function")),
                ("$proto", T::r#ref("$Function")),
                ("$map", T::r#ref("$PropertyMap")),
                ("$prop", T::r#ref("$Property")),
                ("$slot", T::I32),
                ("$val", T::Anyref),
            ],
            &format!(
                "(block $miss
                   (block $f (result (ref $Function))
                     local.get $target br_on_cast $f anyref (ref $Function) drop br $miss)
                   local.tee $fn struct.get $Function $home_object local.tee $val ref.is_null i32.eqz
                   if local.get $val ref.test (ref $ProxyRecord) br_if $miss end
                   (block $no_own
                     local.get $fn struct.get $Function $properties local.tee $val ref.is_null br_if $no_own
                     (block $pm (result (ref $PropertyMap))
                       local.get $val br_on_cast $pm anyref (ref $PropertyMap) drop br $no_own)
                     struct.get $PropertyMap $shape br_on_null $miss
                     struct.get $PropertyShape $filter i64.const {call_key_bit} i64.and i64.eqz i32.eqz br_if $miss)
                   (block $p (result (ref $Function))
                     local.get $fn struct.get $Function $own_prototype
                     br_on_cast $p anyref (ref $Function) drop br $miss)
                   local.tee $proto global.get $global_function_prototype ref.eq i32.eqz br_if $miss
                   (block $pm2 (result (ref $PropertyMap))
                     local.get $proto struct.get $Function $properties
                     br_on_cast $pm2 anyref (ref $PropertyMap) drop br $miss)
                   local.tee $map
                   global.get {slot_global} local.tee $slot
                   local.get $map struct.get $PropertyMap $size i32.ge_u br_if $miss
                   (block $compact (result (ref $PropertyShape))
                     local.get $map struct.get $PropertyMap $shape br_on_non_null $compact
                     local.get $map struct.get $PropertyMap $entries local.get $slot array.get $PropertyEntriesArray
                     br_on_null $miss local.tee $prop
                     struct.get $Property $key local.get $name i32.ne br_if $miss
                     local.get $prop struct.get $Property $flags i32.const 24 i32.and br_if $miss
                     local.get $prop struct.get $Property $value return)
                   struct.get $PropertyShape $keys local.get $slot array.get $I32Array local.get $name i32.ne br_if $miss
                   local.get $map struct.get $PropertyMap $values local.get $slot array.get $PropertyValuesArray
                   local.tee $val ref.test (ref $AccessorMethod) br_if $miss
                   local.get $val return)
                 local.get $target local.get $name local.get $site call $fs_read_method_at local.set $val
                 local.get $site i32.load offset=8 i32.const -7 i32.eq
                 if local.get $site i32.load offset=4 global.set {slot_global} end
                 local.get $val"
            ),
        );
    }

    let arg_names = ["$a0", "$a1", "$a2", "$a3", "$a4"];
    let call_fn_prefix = if is_unit { "fs_unit_fn_call_" } else { "fs_whole_fn_call_" };
    let fused_fn_prefix = if is_unit { "fs_fused_fn_call_" } else { "fs_whole_fused_fn_call_" };
    for arity in 0..=5 {
        let name = format!("{call_fn_prefix}{arity}");
        if used.unit_call[arity] && module.get_function(&name).is_none() {
            let mut params = vec![("$func", T::Anyref), ("$this", T::Anyref)];
            for &a in &arg_names[..arity] {
                params.push((a, T::Anyref));
            }
            let (this_expr, fwd_count) = if arity == 0 {
                ("ref.null any", 0)
            } else {
                ("local.get $a0", arity - 1)
            };
            let mut forwarded = String::new();
            for i in 0..4 {
                if i < fwd_count {
                    forwarded.push_str(&format!("local.get {} ", arg_names[i + 1]));
                } else {
                    forwarded.push_str("ref.null any ");
                }
            }
            let disp = dispatch_fn(this_expr, &forwarded, fwd_count);
            let fallback = if arity <= 3 && !has_scalar && has_fixed_scalar[arity] {
                let mut fb = String::from("local.get $func local.get $this ");
                for &a in &arg_names[..arity] {
                    fb.push_str(&format!("local.get {a} "));
                }
                fb.push_str(&format!("return_call $fs_call_scalar{arity}"));
                fb
            } else if arity <= 4 {
                let mut fb = String::from("local.get $func local.get $this ");
                for i in 0..4 {
                    if i < arity {
                        fb.push_str(&format!("local.get {} ", arg_names[i]));
                    } else {
                        fb.push_str("ref.null any ");
                    }
                }
                fb.push_str(&format!("i32.const {arity} ref.null any return_call $fs_call_scalar"));
                fb
            } else if used.wide8_fallback || !has_wide {
                "local.get $func local.get $this local.get $a0 local.get $a1 local.get $a2 local.get $a3 local.get $a4 ref.null any ref.null any ref.null any i32.const 5 ref.null any return_call $fs_call_wide8".to_string()
            } else {
                "local.get $func local.get $this local.get $a0 local.get $a1 local.get $a2 local.get $a3 local.get $a4 ref.null any i32.const 5 ref.null any return_call $fs_call_wide".to_string()
            };
            crate::ecmascript::raw(
                module,
                &name,
                &params,
                Some(T::Anyref),
                &[("$fn", T::r#ref("$Function")), ("$flags", T::I32), ("$code", T::I32)],
                &format!(
                    "(block $miss
                       (block $c (result (ref $Function))
                         local.get $func br_on_cast $c anyref (ref $Function) drop br $miss)
                       local.tee $fn struct.get $Function $func i32.const {fn_call_code} i32.ne br_if $miss
                       local.get $fn struct.get $Function $strict global.get $fs_realm_tag i32.xor i32.const -256 i32.and br_if $miss
                       (block $t (result (ref $Function))
                         local.get $this br_on_cast $t anyref (ref $Function) drop br $miss)
                       local.set $fn
                       {disp})
                     {fallback}"
                ),
            );
        }

        let fused_name = format!("{fused_fn_prefix}{arity}");
        if used.fused_call[arity] && module.get_function(&fused_name).is_none() {
            let mut params = vec![("$target", T::Anyref)];
            for &a in &arg_names[..arity] {
                params.push((a, T::Anyref));
            }
            params.push(("$name", T::I32));
            params.push(("$site", T::I32));
            if arity == 2 {
                params.push(("$qsite", T::I32));
            }
            let (this_expr, fwd_count) = if arity == 0 {
                ("ref.null any", 0)
            } else {
                ("local.get $a0", arity - 1)
            };
            let mut forwarded = String::new();
            for i in 0..4 {
                if i < fwd_count {
                    forwarded.push_str(&format!("local.get {} ", arg_names[i + 1]));
                } else {
                    forwarded.push_str("ref.null any ");
                }
            }
            let disp = dispatch_fn(this_expr, &forwarded, fwd_count);
            let own_query_target = if has_unit_own_query_5 {
                "$fs_unit_own_query_5"
            } else if has_call_own_query_at {
                "$fs_call_own_query_at"
            } else {
                "$fs_call_scalar"
            };
            let own_query_check = if arity == 2
                && let (Some(has_own), Some(prop_enum)) = (has_own_code, prop_enum_code)
                && own_query_target != "$fs_call_scalar"
            {
                format!(
                    "local.get $fn struct.get $Function $func local.tee $code
                     i32.const {has_own} i32.eq local.get $code i32.const {prop_enum} i32.eq i32.or
                     if
                       local.get $callee local.get $target local.get $a0 local.get $a1
                       i32.const 0 i32.const 5 local.get $qsite
                       return_call {own_query_target}
                     end"
                )
            } else {
                String::new()
            };
            let fallback = if arity == 2 && own_query_target != "$fs_call_scalar" {
                format!(
                    "local.get $callee local.get $target local.get $a0 local.get $a1
                     i32.const 0 i32.const 5 local.get $qsite return_call {own_query_target}"
                )
            } else if arity <= 3 && !has_scalar && has_fixed_scalar[arity] {
                let mut fb = String::from("local.get $callee local.get $target ");
                for &a in &arg_names[..arity] {
                    fb.push_str(&format!("local.get {a} "));
                }
                fb.push_str(&format!("return_call $fs_call_scalar{arity}"));
                fb
            } else if arity <= 4 {
                let mut fb = String::from("local.get $callee local.get $target ");
                for i in 0..4 {
                    if i < arity {
                        fb.push_str(&format!("local.get {} ", arg_names[i]));
                    } else {
                        fb.push_str("ref.null any ");
                    }
                }
                fb.push_str(&format!("i32.const {arity} ref.null any return_call $fs_call_scalar"));
                fb
            } else if used.wide8_fallback || !has_wide {
                "local.get $callee local.get $target local.get $a0 local.get $a1 local.get $a2 local.get $a3 local.get $a4 ref.null any ref.null any ref.null any i32.const 5 ref.null any return_call $fs_call_wide8".to_string()
            } else {
                "local.get $callee local.get $target local.get $a0 local.get $a1 local.get $a2 local.get $a3 local.get $a4 ref.null any i32.const 5 ref.null any return_call $fs_call_wide".to_string()
            };
            crate::ecmascript::raw(
                module,
                &fused_name,
                &params,
                Some(T::Anyref),
                &[
                    ("$fn", T::r#ref("$Function")),
                    ("$proto", T::r#ref("$Function")),
                    ("$map", T::r#ref("$PropertyMap")),
                    ("$prop", T::r#ref("$Property")),
                    ("$callee", T::Anyref),
                    ("$slot", T::I32),
                    ("$flags", T::I32),
                    ("$code", T::I32),
                ],
                &format!(
                    "(block $miss
                       (block $f (result (ref $Function))
                         local.get $target br_on_cast $f anyref (ref $Function) drop br $miss)
                       local.tee $fn struct.get $Function $home_object local.tee $callee ref.is_null i32.eqz
                       if local.get $callee ref.test (ref $ProxyRecord) br_if $miss end
                       (block $no_own
                         local.get $fn struct.get $Function $properties local.tee $callee ref.is_null br_if $no_own
                         (block $pm (result (ref $PropertyMap))
                           local.get $callee br_on_cast $pm anyref (ref $PropertyMap) drop br $no_own)
                         struct.get $PropertyMap $shape br_on_null $miss
                         struct.get $PropertyShape $filter i64.const {call_key_bit} i64.and i64.eqz i32.eqz br_if $miss)
                       (block $p (result (ref $Function))
                         local.get $fn struct.get $Function $own_prototype
                         br_on_cast $p anyref (ref $Function) drop br $miss)
                       local.tee $proto global.get $global_function_prototype ref.eq i32.eqz br_if $miss
                       (block $pm2 (result (ref $PropertyMap))
                         local.get $proto struct.get $Function $properties
                         br_on_cast $pm2 anyref (ref $PropertyMap) drop br $miss)
                       local.tee $map
                       global.get {slot_global} local.tee $slot
                       local.get $map struct.get $PropertyMap $size i32.ge_u br_if $miss
                       (block $got (result anyref)
                         (block $compact (result (ref $PropertyShape))
                           local.get $map struct.get $PropertyMap $shape br_on_non_null $compact
                           local.get $map struct.get $PropertyMap $entries local.get $slot array.get $PropertyEntriesArray
                           br_on_null $miss local.tee $prop
                           struct.get $Property $key local.get $name i32.ne br_if $miss
                           local.get $prop struct.get $Property $flags i32.const 24 i32.and br_if $miss
                           local.get $prop struct.get $Property $value br $got)
                         struct.get $PropertyShape $keys local.get $slot array.get $I32Array local.get $name i32.ne br_if $miss
                         local.get $map struct.get $PropertyMap $values local.get $slot array.get $PropertyValuesArray)
                       local.set $callee
                       (block $cf (result (ref $Function))
                         local.get $callee br_on_cast $cf anyref (ref $Function) drop br $miss)
                       local.tee $proto struct.get $Function $func i32.const {fn_call_code} i32.ne br_if $miss
                       local.get $proto struct.get $Function $strict global.get $fs_realm_tag i32.xor i32.const -256 i32.and br_if $miss
                       {own_query_check}
                       {disp})
                     local.get $target local.get $name local.get $site call $fs_read_method_at local.set $callee
                     local.get $site i32.load offset=8 i32.const -7 i32.eq
                     if local.get $site i32.load offset=4 global.set {slot_global} end
                     {fallback}"
                ),
            );
        }
    }
}

pub(crate) fn lower_array_callback_loops_unit(
    module: &mut WatModule,
    entries: &crate::function_tables::RuntimeEntries,
    base: usize,
) {
    let builtins = [
        ("forEach", 0u8, entries.get("$Array_forEach")),
        ("map", 1u8, entries.get("$Array_map")),
        ("filter", 2u8, entries.get("$Array_filter")),
        ("some", 3u8, entries.get("$Array_some")),
        ("every", 4u8, entries.get("$Array_every")),
        ("find", 5u8, entries.get("$Array_find")),
        ("findIndex", 6u8, entries.get("$Array_findIndex")),
        ("flatMap", 7u8, entries.get("$Array_flatMap")),
        ("reduce", 8u8, entries.get("$Array_reduce")),
    ];
    let unit_entries: Vec<String> = module
        .function_tables
        .get(&tarnik_ast::Name::from("$fs_js_code_table"))
        .map(|t| t.functions.iter().map(|n| n.to_string()).collect())
        .unwrap_or_default();
    let changed_hof = lower_array_callback_loops(module, &builtins, None, base, &unit_entries);
    let changed_iife = elide_iife_closures(module, None, base, &unit_entries);
    if changed_hof || changed_iife {
        crate::spec_inline::inline_committed_direct_sites(
            module,
            None,
            &Default::default(),
            false,
        );
    }
}

pub(crate) fn lower_array_callback_loops_whole(
    module: &mut WatModule,
    entries: &[tarnik_ast::Name],
    program: Option<&std::collections::BTreeSet<String>>,
) {
    let find = |name: &str| {
        entries
            .iter()
            .position(|e| e == name)
            .and_then(|i| i32::try_from(i).ok())
    };
    let builtins = [
        ("forEach", 0u8, find("$Array_forEach")),
        ("map", 1u8, find("$Array_map")),
        ("filter", 2u8, find("$Array_filter")),
        ("some", 3u8, find("$Array_some")),
        ("every", 4u8, find("$Array_every")),
        ("find", 5u8, find("$Array_find")),
        ("findIndex", 6u8, find("$Array_findIndex")),
        ("flatMap", 7u8, find("$Array_flatMap")),
        ("reduce", 8u8, find("$Array_reduce")),
    ];
    let all_entries: Vec<String> = entries.iter().map(|n| n.to_string()).collect();
    lower_array_callback_loops(module, &builtins, program, 0, &all_entries);
    elide_iife_closures(module, program, 0, &all_entries);
    crate::spec_inline::inline_committed_direct_sites(
        module,
        program,
        &Default::default(),
        true,
    );
}

fn site_len_at_hof(list: &[W], at: usize) -> Option<usize> {
    if let Some([W::GlobalGet(n), W::I32Const(_), W::I32Add]) = list.get(at..at + 3)
        && n.starts_with("$fs_unit_data_")
    {
        return Some(3);
    }
    match list.get(at)? {
        W::I32Const(_) => Some(1),
        W::GlobalGet(n) if n.starts_with("$fs_unit_data_") => Some(1),
        _ => None,
    }
}

fn is_arg_temp_hof(name: &str) -> bool {
    name.strip_prefix("$arg").is_some_and(|rest| {
        rest.is_empty()
            || rest.starts_with('-')
            || rest.starts_with('_')
            || rest.bytes().all(|b| b.is_ascii_digit())
    })
}

fn count_local_mentions_hof(
    list: &[W],
    gets: &mut std::collections::HashMap<tarnik_ast::Name, usize>,
    sets: &mut std::collections::HashMap<tarnik_ast::Name, usize>,
) {
    for w in list {
        match w {
            W::LocalGet(l) => *gets.entry(l.clone()).or_default() += 1,
            W::LocalSet(l) => *sets.entry(l.clone()).or_default() += 1,
            W::LocalTee(l) => {
                *gets.entry(l.clone()).or_default() += 1;
                *sets.entry(l.clone()).or_default() += 1;
            }
            W::Identifier(raw) => {
                for tok in raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')')) {
                    if tok.starts_with('$') {
                        *gets.entry(tok.into()).or_default() += 2;
                        *sets.entry(tok.into()).or_default() += 2;
                    }
                }
            }
            _ => {
                crate::late_cleanup::for_each_list(w, |child| {
                    count_local_mentions_hof(child, gets, sets);
                });
            }
        }
    }
}

fn body_touches_param_hof(callee: &WatFunction, param_idx: usize) -> bool {
    let Some(pname) = callee.params.get(param_idx).and_then(|(n, _)| n.as_ref()) else {
        return true;
    };
    fn check(list: &[W], pname: &tarnik_ast::Name) -> bool {
        for w in list {
            match w {
                W::LocalGet(l) | W::LocalSet(l) | W::LocalTee(l) if l == pname => return true,
                W::Identifier(s) if s.contains(pname.as_str()) => return true,
                _ => {
                    let mut found = false;
                    crate::late_cleanup::for_each_list(w, |child| {
                        if !found && check(child, pname) {
                            found = true;
                        }
                    });
                    if found {
                        return true;
                    }
                }
            }
        }
        false
    }
    callee.body.try_borrow().map_or(true, |b| check(&b, pname))
}

#[derive(Clone)]
struct InlineClosure {
    scope_ops: Vec<W>,
    this_op: W,
    scalar_body: String,
    strict_bit: i32,
    agnostic: bool,
    uses_p3: bool,
    uses_p4: bool,
    uses_p5: bool,
}

fn parse_inline_closure_prefix(
    cb_ops: &[W],
    module: &WatModule,
    base: usize,
    table_entries: &[String],
    recv_name: &str,
    callee_name: &str,
) -> Option<(InlineClosure, usize)> {
    if cb_ops.len() < 5 {
        return None;
    }
    let mut scope_ops = Vec::with_capacity(2);
    match &cb_ops[0] {
        W::LocalGet(l) if l.as_str() != recv_name && l.as_str() != callee_name => {
            scope_ops.push(cb_ops[0].clone());
        }
        W::GlobalGet(g) if g == "$global_scope" => {
            scope_ops.push(cb_ops[0].clone());
        }
        _ => return None,
    }
    let mut idx_pos = 1usize;
    if matches!(cb_ops.get(idx_pos), Some(W::RefCast(_) | W::RefAsNonNull)) {
        scope_ops.push(cb_ops[idx_pos].clone());
        idx_pos += 1;
    }
    if idx_pos >= cb_ops.len() {
        return None;
    }
    let entry_name = if let Some(code) = cb_ops[idx_pos].i32_identity() {
        let idx = usize::try_from(code).ok()?.checked_sub(base)?;
        table_entries.get(idx)?.as_str()
    } else if let W::GlobalGet(g) = &cb_ops[idx_pos]
        && let Some(off_str) = g.strip_prefix("$fs_unit_code_")
        && let Ok(code) = off_str.parse::<usize>()
    {
        let idx = code.checked_sub(base)?;
        table_entries.get(idx)?.as_str()
    } else {
        return None;
    };
    let mut pos = idx_pos + 1;
    let mut this_op = W::ref_null_any();
    let flags: i32;

    if matches!(cb_ops.get(pos), Some(W::RefNull(_)))
        && matches!(cb_ops.get(pos + 1), Some(W::Call(c)) if c == "$new_function")
    {
        let Some(&W::I32Const(fl)) = cb_ops.get(pos + 2) else {
            return None;
        };
        flags = fl;
        pos += 3;
        if let Some(slen) = site_len_at_hof(cb_ops, pos)
            && matches!(cb_ops.get(pos + slen), Some(W::Call(c)) if c == "$fs_function_with_site")
        {
            pos += slen + 1;
        } else if matches!(
            cb_ops.get(pos..pos + 3),
            Some([W::Call(ws), W::I32Const(_), W::Call(wl)])
                if ws == "$fs_function_with_strict" && wl == "$fs_function_with_length"
        ) {
            pos += 3;
        } else {
            return None;
        }
    } else if let Some(&W::I32Const(fl)) = cb_ops.get(pos)
        && let Some(slen) = site_len_at_hof(cb_ops, pos + 1)
    {
        flags = fl;
        let after_site = pos + 1 + slen;
        if matches!(
            cb_ops.get(after_site),
            Some(W::Call(c)) if c == "$fs_new_function_at" || c == "$fs_new_method_at"
        ) {
            pos = after_site + 1;
        } else if let Some([home_op, t_arg, W::Call(c)]) = cb_ops.get(after_site..after_site + 3)
            && c == "$fs_new_arrow_at"
            && matches!(
                home_op,
                W::RefNull(_) | W::GlobalGet(_) | W::LocalGet(_)
            )
            && match t_arg {
                W::RefNull(_) => true,
                W::LocalGet(l) => l.as_str() != callee_name && l.as_str() != recv_name,
                _ => false,
            }
        {
            this_op = t_arg.clone();
            pos = after_site + 3;
        } else {
            return None;
        }
    } else {
        return None;
    }

    if flags & crate::call_protocol::PLAIN == 0 {
        return None;
    }

    while pos < cb_ops.len() {
        if matches!(
            cb_ops.get(pos..pos + 2),
            Some([W::RefNull(_) | W::GlobalGet(_), W::Call(h)]) if h == "$fs_set_function_home_object"
        ) {
            pos += 2;
        } else if matches!(
            cb_ops.get(pos),
            Some(W::Call(nc)) if nc == "$fs_nonconstructible_without_prototype"
        ) {
            pos += 1;
        } else if let Some([t_arg, W::Call(bt)]) = cb_ops.get(pos..pos + 2)
            && bt == "$bind_this"
            && match t_arg {
                W::RefNull(_) => true,
                W::LocalGet(l) => l.as_str() != callee_name && l.as_str() != recv_name,
                _ => false,
            }
        {
            this_op = t_arg.clone();
            pos += 2;
        } else if matches!(
            cb_ops.get(pos..pos + 4),
            Some([_, W::I32Const(_), W::Call(nss), W::Call(ln)])
                if nss == "$new_static_string" && ln == "$fs_literal_name"
        ) {
            pos += 4;
        } else if matches!(
            cb_ops.get(pos..pos + 2),
            Some([W::GlobalGet(_), W::Call(ln)]) if ln == "$fs_literal_name"
        ) {
            pos += 2;
        } else {
            break;
        }
    }

    let scalar_body = format!("fs_scalar_body_{}", entry_name.trim_start_matches('$'));
    let callee_fn = module.get_function(&scalar_body)?;
    if callee_fn.params.len() != 8 || callee_fn.results.as_slice() != [T::Anyref] {
        return None;
    }
    let uses_p3 = body_touches_param_hof(callee_fn, 3);
    let uses_p4 = body_touches_param_hof(callee_fn, 4);
    let uses_p5 = body_touches_param_hof(callee_fn, 5);
    Some((
        InlineClosure {
            scope_ops,
            this_op,
            scalar_body,
            strict_bit: flags & 1,
            agnostic: (flags & crate::call_protocol::AGNOSTIC) != 0,
            uses_p3,
            uses_p4,
            uses_p5,
        },
        pos,
    ))
}

fn parse_inline_closure(
    cb_ops: &[W],
    module: &WatModule,
    base: usize,
    table_entries: &[String],
    recv_name: &str,
    callee_name: &str,
) -> Option<InlineClosure> {
    let (closure, end_pos) = parse_inline_closure_prefix(
        cb_ops,
        module,
        base,
        table_entries,
        recv_name,
        callee_name,
    )?;
    (end_pos == cb_ops.len()).then_some(closure)
}

fn ops_do_not_write_locals(ops: &[W], protected: &[&str]) -> bool {
    for w in ops {
        match w {
            W::LocalSet(l) | W::LocalTee(l) if protected.contains(&l.as_str()) => return false,
            W::Identifier(raw) if protected.iter().any(|p| !p.is_empty() && raw.contains(p)) => {
                return false;
            }
            _ => {
                let mut ok = true;
                crate::late_cleanup::for_each_list(w, |child| {
                    if ok && !ops_do_not_write_locals(child, protected) {
                        ok = false;
                    }
                });
                if !ok {
                    return false;
                }
            }
        }
    }
    true
}

fn single_value_expr_end(
    ops: &[W],
    module: &WatModule,
    protected: &[&str],
) -> Option<usize> {
    if ops.is_empty() {
        return None;
    }
    let mut depth: isize = 0;
    for (idx, w) in ops.iter().enumerate() {
        let (pop, push): (isize, isize) = match w {
            W::LocalGet(_)
            | W::GlobalGet(_)
            | W::I32Const(_)
            | W::I64Const(_)
            | W::F64Const(_)
            | W::RefNull(_)
            | W::RefFunc(_) => (0, 1),
            W::LocalSet(l) => {
                if protected.contains(&l.as_str()) {
                    return None;
                }
                (1, 0)
            }
            W::LocalTee(l) => {
                if protected.contains(&l.as_str()) {
                    return None;
                }
                (1, 1)
            }
            W::GlobalSet(_) | W::Drop => (1, 0),
            W::RefI31
            | W::RefCast(_)
            | W::RefTest(_)
            | W::RefAsNonNull
            | W::I31GetS
            | W::I31GetU
            | W::I32Eqz
            | W::F64ConvertI32S
            | W::F64ConvertI32U
            | W::F64Neg
            | W::F64Floor
            | W::F64Trunc
            | W::StructGet(..)
            | W::ArrayLen => (1, 1),
            W::I32Add
            | W::I32Sub
            | W::I32Mul
            | W::I32And
            | W::I32Or
            | W::I32Xor
            | W::I32Shl
            | W::I32ShrS
            | W::I32ShrU
            | W::I32Eq
            | W::I32Ne
            | W::I32LtS
            | W::I32LtU
            | W::I32LeS
            | W::I32LeU
            | W::I32GtS
            | W::I32GtU
            | W::I32GeS
            | W::I32GeU
            | W::F64Add
            | W::F64Sub
            | W::F64Mul
            | W::F64Div
            | W::F64Eq
            | W::F64Ne
            | W::F64Lt
            | W::F64Le
            | W::F64Gt
            | W::F64Ge
            | W::ArrayGet(..)
            | W::RefEq => (2, 1),
            W::StructSet(..) => (2, 0),
            W::ArraySet(..) => (3, 0),
            W::ArrayNewFixed(_, size) => (*size as isize, 1),
            W::StructNew(ty) => {
                let Some(T::Struct(fields)) = module.get_type_by_name(ty.as_str()) else {
                    return None;
                };
                (fields.len() as isize, 1)
            }
            W::Call(fname) => {
                let f = module.get_function(fname.trim_start_matches('$'))?;
                (f.params.len() as isize, f.results.len() as isize)
            }
            _ => return None,
        };
        if depth < pop {
            return None;
        }
        depth = depth - pop + push;
        if depth == 1 && idx + 1 == ops.len() {
            return Some(idx + 1);
        }
    }
    None
}

/// Elide `$Function` heap allocation on immediately-invoked `PLAIN` + `AGNOSTIC`
/// inline arrow / function expressions (`((a, b) => ...)(x, y)`), lowering straight
/// to a direct `call $fs_scalar_body_<cb>` so `spec_inline` can inline the body.
fn elide_iife_closures(
    module: &mut WatModule,
    program: Option<&std::collections::BTreeSet<String>>,
    base: usize,
    table_entries: &[String],
) -> bool {
    if !array_hof_inline_enabled() {
        return false;
    }

    fn split_n_args<'a>(
        ops: &'a [W],
        n: usize,
        module: &WatModule,
        protected: &[&str],
    ) -> Option<Vec<&'a [W]>> {
        if n == 0 {
            return ops.is_empty().then_some(Vec::new());
        }
        let mut out = Vec::with_capacity(n);
        let mut start = 0usize;
        for rem in (1..=n).rev() {
            if rem == 1 {
                let len = single_value_expr_end(&ops[start..], module, protected)?;
                if start + len != ops.len() {
                    return None;
                }
                out.push(&ops[start..]);
                return Some(out);
            }
            let mut found = None;
            for end in (start + 1)..=(ops.len().saturating_sub(rem - 1)) {
                if single_value_expr_end(&ops[start..end], module, protected) == Some(end - start) {
                    found = Some(end);
                    break;
                }
            }
            let end = found?;
            out.push(&ops[start..end]);
            start = end;
        }
        Some(out)
    }

    fn rewrite_iife_list(
        list: &mut Vec<W>,
        module: &WatModule,
        base: usize,
        table_entries: &[String],
        gets: &std::collections::HashMap<tarnik_ast::Name, usize>,
        sets: &std::collections::HashMap<tarnik_ast::Name, usize>,
    ) -> usize {
        let mut changed = 0usize;
        let mut p = 0usize;
        while p < list.len() {
            crate::late_cleanup::for_each_list(&mut list[p], |child| {
                changed += rewrite_iife_list(child, module, base, table_entries, gets, sets);
            });

            // Pattern 1: `<closure_ops>; ref.null any; <args>; call $fs_call_scalar{0..3 | ""}`
            if let Some((closure, cb_len)) =
                parse_inline_closure_prefix(&list[p..], module, base, table_entries, "", "")
                && closure.agnostic
            {
                let mut after_cb = p + cb_len;
                let mut callee_tmp_name = "";
                if let Some(W::LocalSet(c_tmp)) = list.get(after_cb)
                    && c_tmp.starts_with("$callee")
                    && gets.get(c_tmp).copied() == Some(1)
                    && sets.get(c_tmp).copied() == Some(1)
                    && list.get(after_cb + 1) == Some(&W::LocalGet(c_tmp.clone()))
                {
                    callee_tmp_name = c_tmp.as_str();
                    after_cb += 2;
                }
                if matches!(list.get(after_cb), Some(W::RefNull(_))) {
                    let args_start = after_cb + 1;
                    let scan_end = (args_start + 32).min(list.len());
                    let mut protected = Vec::with_capacity(3);
                    if !callee_tmp_name.is_empty() {
                        protected.push(callee_tmp_name);
                    }
                    for sop in &closure.scope_ops {
                        if let W::LocalGet(l) = sop {
                            protected.push(l.as_str());
                        }
                    }
                    if let W::LocalGet(l) = &closure.this_op {
                        protected.push(l.as_str());
                    }

                    let mut replacement: Option<(usize, Vec<W>)> = None;
                    for q in args_start..scan_end {
                        let W::Call(cname) = &list[q] else { continue };
                        let fixed_arity = match cname.as_str() {
                            "$fs_call_scalar0" => Some((0usize, q)),
                            "$fs_call_scalar1" => Some((1usize, q)),
                            "$fs_call_scalar2" => Some((2usize, q)),
                            "$fs_call_scalar3" => Some((3usize, q)),
                            "$fs_call_scalar" if q >= args_start + 6 => {
                                if let W::I32Const(argc) = list[q - 2]
                                    && (0..=4).contains(&argc)
                                    && list[q - 1] == W::ref_null_any()
                                {
                                    let pad = 4 - (argc as usize);
                                    if q >= args_start + 2 + pad
                                        && list[q - 2 - pad..q - 2]
                                            .iter()
                                            .all(|w| *w == W::ref_null_any())
                                    {
                                        Some((argc as usize, q - 2 - pad))
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        };
                        if let Some((arity, args_end)) = fixed_arity
                            && let Some(arg_slices) = split_n_args(
                                &list[args_start..args_end],
                                arity,
                                module,
                                &protected,
                            )
                        {
                            let mut rep = Vec::with_capacity(args_end - args_start + 12);
                            rep.extend(closure.scope_ops.iter().cloned());
                            rep.push(closure.this_op.clone());
                            for s in &arg_slices {
                                rep.extend(s.iter().cloned());
                            }
                            for _ in arity..4 {
                                rep.push(W::ref_null_any());
                            }
                            rep.push(W::I32Const(arity as i32));
                            rep.push(W::ref_null_any());
                            rep.push(W::call(format!("${}", closure.scalar_body)));
                            replacement = Some((q, rep));
                            break;
                        }
                    }
                    if let Some((end_q, rep)) = replacement {
                        let rep_len = rep.len();
                        list.splice(p..=end_q, rep);
                        changed += 1;
                        p += rep_len;
                        continue;
                    }
                }
            }
            p += 1;
        }
        changed
    }

    let candidate_names: Vec<String> = module
        .own_function_values()
        .filter(|f| {
            let fname = f.name.as_str();
            if module.is_frozen(fname) {
                return false;
            }
            if let Some(prog) = program {
                if !prog.contains(fname)
                    && !prog.contains(crate::call_protocol::program_function(fname))
                    && !crate::late_cleanup::is_program_function(fname, program)
                {
                    return false;
                }
            } else if fname != "init"
                && !fname.starts_with("fs_scalar_body_")
                && !fname.starts_with("fs_async_")
            {
                return false;
            }
            let body = f.body.borrow();
            !body.is_empty() && crate::global_records::instruction_count(&body) < 10_000
        })
        .map(|f| f.name.to_string())
        .collect();

    let mut pending: Vec<(String, Vec<W>)> = Vec::new();
    for fname in candidate_names {
        let Some(func) = module.get_function(&fname) else {
            continue;
        };
        let mut gets = std::collections::HashMap::new();
        let mut sets = std::collections::HashMap::new();
        {
            let body = func.body.borrow();
            count_local_mentions_hof(&body, &mut gets, &mut sets);
        }
        let mut body_clone = tarnik_ast::deep_clone_instructions(&func.body.borrow());
        if rewrite_iife_list(&mut body_clone, module, base, table_entries, &gets, &sets) > 0 {
            pending.push((fname, body_clone));
        }
    }
    let any_changed = !pending.is_empty();
    for (fname, new_body) in pending {
        if let Some(func) = module.get_function_mut(&fname) {
            func.set_body(new_body);
        }
    }
    any_changed
}

/// Guarded `Array.prototype.{forEach,map,filter,some,every,find,findIndex,flatMap,reduce}`
/// inline loop lowering:
/// - Validates `%Array.prototype.<method>%` code + realm, dense `$Array` receiver
///   (`sparse_tail == 0`), default species (`map`/`filter`/`flatMap`), and `$fs_call_budget > 0`.
/// - When the callback is a `PLAIN` inline arrow or function expression (`$new_function` /
///   `$fs_new_arrow_at` / `$fs_new_function_at`), sinks closure allocation to the cold
///   `$miss` fallback, skips boxing `new_number(k)` when `index` is unread, and emits a
///   direct `call $fs_scalar_body_<cb>` inside the loop so `spec_inline::inline_committed_direct_sites`
///   inlines the callback body straight into the dense `$AnyrefArray` loop with zero calls per element.
/// - Also supports variable callbacks (`arr.map(fn)`) by hoisting the `PLAIN` + realm +
///   strictness check out of the loop and dispatching via `$fs_scalar_code_table`.
fn lower_array_callback_loops(
    module: &mut WatModule,
    builtins: &[(&str, u8, Option<i32>)],
    program: Option<&std::collections::BTreeSet<String>>,
    base: usize,
    table_entries: &[String],
) -> bool {
    use tarnik_ast::{Name, Nullable, Signature};

    let has_call_scalar = module.get_function("fs_call_scalar").is_some();
    let has_call_scalar1 = module.get_function("fs_call_scalar1").is_some();
    let has_call_scalar2 = module.get_function("fs_call_scalar2").is_some();
    let has_method_read = module.get_function("fs_read_method_at").is_some()
        || module.get_function("fs_unit_method_at").is_some()
        || module.get_function("fs_unit_array_method_at").is_some();

    if !array_hof_inline_enabled()
        || (!has_call_scalar && !has_call_scalar1 && !has_call_scalar2)
        || !has_method_read
        || module.get_function("fs_array_species_is_default").is_none()
        || module.get_function("fs_numbers_callback_pass").is_none()
        || module.get_function("fs_array_present_element").is_none()
        || module.get_function("fs_array_element_value").is_none()
        || module.get_function("create_array").is_none()
        || module.get_function("fs_create_array_data_property").is_none()
        || !module.globals.contains_key("$fs_realm_tag")
        || !module.globals.contains_key("$global_strict_mode")
        || !module.globals.contains_key("$fs_call_budget")
    {
        return false;
    }

    let has_flatmap_helpers = module.get_function("fs_is_array_for_tag").is_some()
        && module.get_function("fs_array_flatten_into").is_some();
    let has_array_cell = module.get_function("fs_array_cell").is_some();

    // (name_offset, mode, builtin_code, scalar_body_name)
    let mut active_methods: Vec<(i32, u8, i32, String)> = Vec::new();
    for &(name, mode, opt_code) in builtins {
        if mode == 7 && !has_flatmap_helpers {
            continue;
        }
        let Some(code) = opt_code else { continue };
        let bytes: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        if let Some(off) = module.data_offset_of(&bytes).and_then(|o| i32::try_from(o).ok())
            && off > 0
        {
            active_methods.push((off, mode, code, format!("$fs_scalar_body_Array_{name}")));
        }
    }
    if active_methods.is_empty() {
        return false;
    }

    let box_number = if module.get_function("fs_box_number").is_some() {
        "$fs_box_number"
    } else if module.get_function("new_number").is_some() {
        "$new_number"
    } else {
        return false;
    };
    let cast_bool = if module.get_function("fs_local_cast_ref_to_i32_bool").is_some() {
        "$fs_local_cast_ref_to_i32_bool"
    } else if module.get_function("cast_ref_to_i32_bool").is_some() {
        "$cast_ref_to_i32_bool"
    } else {
        return false;
    };
    let has_scalar_table = module
        .function_tables
        .contains_key(&Name::from("$fs_scalar_code_table"))
        && module.get_type_by_name("$fs_scalar_signature").is_some();
    let has_scalar_code_global = module.globals.contains_key("$fs_scalar_code");

    let param0_non_null = |fn_name: &str| -> bool {
        module.get_function(fn_name).is_some_and(|f| {
            matches!(
                f.params.first(),
                Some((_, T::Ref(_, Nullable::False)))
            )
        })
    };
    let numbers_pass_non_null = param0_non_null("fs_numbers_callback_pass");
    let present_elem_non_null = param0_non_null("fs_array_present_element");
    let elem_value_non_null = param0_non_null("fs_array_element_value");
    let create_prop_non_null = param0_non_null("fs_create_array_data_property");
    let flatten_into_non_null = param0_non_null("fs_array_flatten_into");
    let array_cell_non_null = param0_non_null("fs_array_cell");
    let create_array_returns_any = module
        .get_function("create_array")
        .is_some_and(|f| f.results.as_slice() == [T::Anyref]);

    fn is_pure_cb_expr(ops: &[W], recv: &str, callee: &str, module: &WatModule) -> bool {
        if ops.is_empty() {
            return false;
        }
        match ops {
            [W::LocalGet(l)] => l.as_str() != callee && l.as_str() != recv,
            [W::GlobalGet(g)] => module.globals.get(g.as_str()).is_some_and(|glob| !glob.mutable),
            _ => false,
        }
    }

    #[derive(Default)]
    struct HofLocals {
        depths_used: [bool; 2],
        needs_res: [bool; 2],
        needs_sel: [bool; 2],
        needs_acc: [bool; 2],
        needs_kf: [bool; 2],
        needs_dyn_cb: [bool; 2],
    }

    impl HofLocals {
        fn install(&self, func: &mut WatFunction) {
            for d in 0..2 {
                if !self.depths_used[d] {
                    continue;
                }
                func.add_local_exact(&format!("$fs_hof_arr_{d}"), T::ref_null("$Array"));
                func.add_local_exact(&format!("$fs_hof_fn_{d}"), T::ref_null("$Function"));
                func.add_local_exact(&format!("$fs_hof_elem_{d}"), T::Anyref);
                func.add_local_exact(&format!("$fs_hof_out_{d}"), T::Anyref);
                func.add_local_exact(&format!("$fs_hof_ret_{d}"), T::Anyref);
                func.add_local_exact(&format!("$fs_hof_k_{d}"), T::I32);
                func.add_local_exact(&format!("$fs_hof_len_{d}"), T::I32);
                func.add_local_exact(&format!("$fs_hof_pres_{d}"), T::I32);
                if self.needs_res[d] {
                    func.add_local_exact(&format!("$fs_hof_res_{d}"), T::ref_null("$Array"));
                }
                if self.needs_sel[d] {
                    func.add_local_exact(&format!("$fs_hof_sel_{d}"), T::I32);
                }
                if self.needs_acc[d] {
                    func.add_local_exact(&format!("$fs_hof_acc_{d}"), T::Anyref);
                }
                if self.needs_kf[d] {
                    func.add_local_exact(&format!("$fs_hof_kf_{d}"), T::F64);
                }
                if self.needs_dyn_cb[d] {
                    func.add_local_exact(&format!("$fs_hof_cb_{d}"), T::Anyref);
                    func.add_local_exact(&format!("$fs_hof_this_{d}"), T::Anyref);
                    func.add_local_exact(&format!("$fs_hof_code_{d}"), T::I32);
                    func.add_local_exact(&format!("$fs_hof_flags_{d}"), T::I32);
                }
            }
        }
    }

    #[derive(Clone)]
    enum CallbackKind {
        Closure {
            closure: InlineClosure,
            raw_closure_ops: Vec<W>,
        },
        Dynamic {
            cb_ops: Vec<W>,
        },
    }

    struct EmitParams<'a> {
        active_methods: &'a [(i32, u8, i32, String)],
        module: &'a WatModule,
        base: usize,
        table_entries: &'a [String],
        box_number: &'static str,
        cast_bool: &'static str,
        has_call_scalar: bool,
        has_call_scalar1: bool,
        has_call_scalar2: bool,
        has_scalar_table: bool,
        has_scalar_code_global: bool,
        has_array_cell: bool,
        numbers_pass_non_null: bool,
        present_elem_non_null: bool,
        elem_value_non_null: bool,
        create_prop_non_null: bool,
        flatten_into_non_null: bool,
        array_cell_non_null: bool,
        create_array_returns_any: bool,
    }

    impl EmitParams<'_> {
        #[allow(clippy::too_many_arguments)]
        fn emit_hof_site(
            &self,
            site_id: usize,
            d: usize,
            mode: u8,
            method_code: i32,
            recv: &Name,
            callee: &Name,
            cb_kind: CallbackKind,
            init_ops: Option<Vec<W>>,
            hof_locals: &mut HofLocals,
        ) -> Vec<W> {
            let is_reduce = mode == 8 || mode == 9;
            hof_locals.depths_used[d] = true;
            if mode == 1 || mode == 2 || mode == 7 {
                hof_locals.needs_res[d] = true;
            }
            if mode == 2 || mode == 7 {
                hof_locals.needs_sel[d] = true;
            }
            if is_reduce {
                hof_locals.needs_acc[d] = true;
            }

            let l_arr = format!("$fs_hof_arr_{d}");
            let l_fn = format!("$fs_hof_fn_{d}");
            let l_elem = format!("$fs_hof_elem_{d}");
            let l_out = format!("$fs_hof_out_{d}");
            let l_ret = format!("$fs_hof_ret_{d}");
            let l_k = format!("$fs_hof_k_{d}");
            let l_len = format!("$fs_hof_len_{d}");
            let l_pres = format!("$fs_hof_pres_{d}");
            let l_res = format!("$fs_hof_res_{d}");
            let l_sel = format!("$fs_hof_sel_{d}");
            let l_acc = format!("$fs_hof_acc_{d}");
            let l_kf = format!("$fs_hof_kf_{d}");
            let l_cb = format!("$fs_hof_cb_{d}");
            let l_this = format!("$fs_hof_this_{d}");
            let l_code = format!("$fs_hof_code_{d}");
            let l_flags = format!("$fs_hof_flags_{d}");

            let lbl_done = format!("$fs_hof_done_{site_id}");
            let lbl_miss = format!("$fs_hof_miss_{site_id}");
            let lbl_early = format!("$fs_hof_early_{site_id}");
            let lbl_break = format!("$fs_hof_break_{site_id}");
            let lbl_loop = format!("$fs_hof_loop_{site_id}");

            let mut pre = Vec::new();
            if let CallbackKind::Dynamic { cb_ops } = &cb_kind {
                hof_locals.needs_dyn_cb[d] = true;
                hof_locals.needs_kf[d] = true;
                pre.extend(cb_ops.iter().cloned());
                pre.push(W::local_set(&l_cb));
            } else if let CallbackKind::Closure { closure, .. } = &cb_kind {
                let uses_index = if is_reduce {
                    closure.uses_p4
                } else {
                    closure.uses_p3
                };
                if uses_index {
                    hof_locals.needs_kf[d] = true;
                }
            }
            if let Some(i_ops) = init_ops {
                debug_assert_eq!(mode, 9);
                pre.extend(i_ops);
                pre.push(W::local_set(&l_acc));
            }

            let mut fast = Vec::new();
            // 1. Validate `$callee` is `%Array.prototype.<method>%` in the running realm.
            fast.extend([
                W::local_get(callee),
                W::ref_test(T::r#ref("$Function")),
                W::I32Eqz,
                W::br_if(&lbl_miss),
                W::local_get(callee),
                W::ref_cast(T::r#ref("$Function")),
                W::local_tee(&l_fn),
                W::struct_get("$Function", "$func"),
                W::I32Const(method_code),
                W::I32Ne,
                W::br_if(&lbl_miss),
                W::local_get(&l_fn),
                W::struct_get("$Function", "$strict"),
                W::global_get("$fs_realm_tag"),
                W::I32Xor,
                W::I32Const(-256),
                W::I32And,
                W::br_if(&lbl_miss),
            ]);

            // 2. Validate callback & call budget before committing.
            match &cb_kind {
                CallbackKind::Closure { closure, .. } => {
                    fast.extend([
                        W::RefNull(T::ref_null("$Function")),
                        W::local_set(&l_fn),
                    ]);
                    if !closure.agnostic {
                        fast.extend([
                            W::global_get("$global_strict_mode"),
                            W::I32Const(closure.strict_bit),
                            W::I32Ne,
                            W::br_if(&lbl_miss),
                        ]);
                    }
                    fast.extend([
                        W::global_get("$fs_call_budget"),
                        W::I32Const(0),
                        W::I32LeS,
                        W::br_if(&lbl_miss),
                    ]);
                }
                CallbackKind::Dynamic { .. } => {
                    let plain = crate::call_protocol::PLAIN;
                    let agnostic = crate::call_protocol::AGNOSTIC;
                    fast.extend([
                        W::local_get(&l_cb),
                        W::ref_test(T::r#ref("$Function")),
                        W::I32Eqz,
                        W::br_if(&lbl_miss),
                        W::local_get(&l_cb),
                        W::ref_cast(T::r#ref("$Function")),
                        W::local_tee(&l_fn),
                        W::struct_get("$Function", "$strict"),
                        W::global_get("$fs_realm_tag"),
                        W::I32Xor,
                        W::local_tee(&l_flags),
                        W::I32Const(!(255 ^ plain)),
                        W::I32And,
                        W::I32Const(plain),
                        W::I32Ne,
                        W::br_if(&lbl_miss),
                        W::local_get(&l_flags),
                        W::global_get("$global_strict_mode"),
                        W::I32Xor,
                        W::I32Const(1 | agnostic),
                        W::I32And,
                        W::I32Const(1),
                        W::I32Eq,
                        W::br_if(&lbl_miss),
                        W::global_get("$fs_call_budget"),
                        W::I32Const(0),
                        W::I32LeS,
                        W::br_if(&lbl_miss),
                    ]);
                }
            }

            // 3. Validate receiver `$recv` is a dense `$Array` (`sparse_tail == 0`) with default species.
            fast.extend([
                W::local_get(recv),
                W::ref_test(T::r#ref("$Array")),
                W::I32Eqz,
                W::br_if(&lbl_miss),
                W::local_get(recv),
                W::ref_cast(T::r#ref("$Array")),
                W::local_tee(&l_arr),
                W::struct_get("$Array", "$sparse_tail"),
                W::br_if(&lbl_miss),
                W::local_get(&l_arr),
                W::struct_get("$Array", "$length"),
                W::local_set(&l_len),
            ]);
            if mode == 1 {
                fast.extend([
                    W::local_get(&l_len),
                    W::I32Const(16384),
                    W::I32GtU,
                    W::br_if(&lbl_miss),
                ]);
            }
            if mode == 1 || mode == 2 || mode == 7 {
                fast.extend([
                    W::local_get(recv),
                    W::call("$fs_array_species_is_default"),
                    W::I32Eqz,
                    W::br_if(&lbl_miss),
                ]);
            }
            // For 1-arg `reduce(cb)` (`mode == 8`), verify `l_len > 0` and fetch non-hole index 0
            // into `$l_acc` BEFORE mutating `length_writable` via `fs_numbers_callback_pass`.
            if mode == 8 {
                fast.extend([
                    W::local_get(&l_len),
                    W::I32Const(0),
                    W::I32LeS,
                    W::br_if(&lbl_miss),
                ]);
                let num_cell0 = if self.has_array_cell {
                    let mut v = vec![W::local_get(&l_arr)];
                    if self.array_cell_non_null {
                        v.push(W::RefAsNonNull);
                    }
                    v.extend([
                        W::I32Const(0),
                        W::call("$fs_array_cell"),
                        W::local_set(&l_acc),
                    ]);
                    v
                } else {
                    vec![W::br(&lbl_miss)]
                };
                fast.extend([
                    W::local_get(&l_arr),
                    W::struct_get("$Array", "$numbers"),
                    W::ref_test(T::NullRef),
                    W::r#if(
                        vec![
                            W::local_get(&l_arr),
                            W::struct_get("$Array", "$array"),
                            W::I32Const(0),
                            W::array_get("$AnyrefArray"),
                            W::local_set(&l_acc),
                        ],
                        Some(num_cell0),
                    ),
                    W::local_get(&l_acc),
                    W::ref_test(T::r#ref("i31")),
                    W::r#if(
                        vec![
                            W::local_get(&l_acc),
                            W::ref_cast(T::r#ref("i31")),
                            W::I31GetU,
                            W::I32Const(3),
                            W::I32Eq,
                            W::r#if(
                                vec![
                                    W::ref_null_any(),
                                    W::local_set(&l_acc),
                                    W::br(&lbl_miss),
                                ],
                                None,
                            ),
                        ],
                        None,
                    ),
                ]);
            }

            // 4. Committed point: prepare numeric backing, dynamic callback fields, and result array.
            let mut num_pass_call = vec![W::local_get(&l_arr)];
            if self.numbers_pass_non_null {
                num_pass_call.push(W::RefAsNonNull);
            }
            num_pass_call.push(W::call("$fs_numbers_callback_pass"));
            fast.extend([
                W::local_get(&l_arr),
                W::struct_get("$Array", "$numbers"),
                W::ref_test(T::NullRef),
                W::I32Eqz,
                W::r#if(num_pass_call, None),
            ]);

            if matches!(cb_kind, CallbackKind::Dynamic { .. }) {
                fast.extend([
                    W::local_get(&l_fn),
                    W::struct_get("$Function", "$func"),
                    W::local_set(&l_code),
                    W::local_get(&l_fn),
                    W::struct_get("$Function", "$builtin"),
                    W::I32Const(0),
                    W::I32LtS,
                    W::r#if(
                        vec![
                            W::local_get(&l_fn),
                            W::struct_get("$Function", "$this"),
                            W::local_set(&l_this),
                        ],
                        Some(vec![W::ref_null_any(), W::local_set(&l_this)]),
                    ),
                ]);
            }

            if mode == 1 {
                fast.extend([W::local_get(&l_len), W::call("$create_array")]);
                if self.create_array_returns_any {
                    fast.push(W::ref_cast(T::ref_null("$Array")));
                }
                fast.push(W::local_set(&l_res));
            } else if mode == 2 || mode == 7 {
                fast.extend([W::I32Const(0), W::call("$create_array")]);
                if self.create_array_returns_any {
                    fast.push(W::ref_cast(T::ref_null("$Array")));
                }
                fast.extend([
                    W::local_set(&l_res),
                    W::I32Const(0),
                    W::local_set(&l_sel),
                ]);
            }
            fast.extend([
                W::I32Const(if mode == 8 { 1 } else { 0 }),
                W::local_set(&l_k),
            ]);

            // 5. Build `<slow_fetch>` for holes / numeric `$F64Array` / shortened `$length`.
            let slow_fetch: Vec<W> = if mode == 5 || mode == 6 {
                let mut v = vec![W::local_get(&l_arr)];
                if self.elem_value_non_null {
                    v.push(W::RefAsNonNull);
                }
                v.extend([
                    W::local_get(&l_k),
                    W::call("$fs_array_element_value"),
                    W::local_set(&l_elem),
                    W::I32Const(1),
                    W::local_set(&l_pres),
                ]);
                v
            } else {
                let mut v = vec![W::local_get(&l_arr)];
                if self.present_elem_non_null {
                    v.push(W::RefAsNonNull);
                }
                v.extend([
                    W::local_get(&l_k),
                    W::call("$fs_array_present_element"),
                    W::local_tee(&l_elem),
                    W::ref_test(T::r#ref("i31")),
                    W::r#if(
                        vec![
                            W::local_get(&l_elem),
                            W::ref_cast(T::r#ref("i31")),
                            W::I31GetU,
                            W::I32Const(3),
                            W::I32Ne,
                            W::local_set(&l_pres),
                        ],
                        Some(vec![W::I32Const(1), W::local_set(&l_pres)]),
                    ),
                ]);
                v
            };

            let mut when_present = Vec::new();
            match &cb_kind {
                CallbackKind::Closure { closure, .. } => {
                    let (uses_index, uses_array) = if is_reduce {
                        (closure.uses_p4, closure.uses_p5)
                    } else {
                        (closure.uses_p3, closure.uses_p4)
                    };
                    if uses_index {
                        when_present.extend([
                            W::local_get(&l_k),
                            W::F64ConvertI32S,
                            W::local_set(&l_kf),
                        ]);
                    }
                    when_present.extend(closure.scope_ops.iter().cloned());
                    when_present.push(closure.this_op.clone());
                    if is_reduce {
                        when_present.push(W::local_get(&l_acc));
                        when_present.push(W::local_get(&l_elem));
                        if uses_index {
                            when_present.extend([W::local_get(&l_kf), W::call(self.box_number)]);
                        } else {
                            when_present.push(W::ref_null_any());
                        }
                        if uses_array {
                            when_present.push(W::local_get(recv));
                        } else {
                            when_present.push(W::ref_null_any());
                        }
                        when_present.extend([
                            W::I32Const(4),
                            W::ref_null_any(),
                            W::call(format!("${}", closure.scalar_body)),
                            W::local_set(&l_acc),
                        ]);
                    } else {
                        when_present.push(W::local_get(&l_elem));
                        if uses_index {
                            when_present.extend([W::local_get(&l_kf), W::call(self.box_number)]);
                        } else {
                            when_present.push(W::ref_null_any());
                        }
                        if uses_array {
                            when_present.push(W::local_get(recv));
                        } else {
                            when_present.push(W::ref_null_any());
                        }
                        when_present.extend([
                            W::ref_null_any(),
                            W::I32Const(3),
                            W::ref_null_any(),
                            W::call(format!("${}", closure.scalar_body)),
                            W::local_set(&l_out),
                        ]);
                    }
                }
                CallbackKind::Dynamic { .. } => {
                    when_present.extend([
                        W::local_get(&l_k),
                        W::F64ConvertI32S,
                        W::local_set(&l_kf),
                        W::local_get(&l_fn),
                        W::struct_get("$Function", "$scope"),
                        W::local_get(&l_this),
                    ]);
                    if is_reduce {
                        when_present.extend([
                            W::local_get(&l_acc),
                            W::local_get(&l_elem),
                            W::local_get(&l_kf),
                            W::call(self.box_number),
                            W::local_get(recv),
                            W::I32Const(4),
                            W::ref_null_any(),
                        ]);
                    } else {
                        when_present.extend([
                            W::local_get(&l_elem),
                            W::local_get(&l_kf),
                            W::call(self.box_number),
                            W::local_get(recv),
                            W::ref_null_any(),
                            W::I32Const(3),
                            W::ref_null_any(),
                        ]);
                    }
                    if self.has_scalar_code_global {
                        when_present.extend([
                            W::local_get(&l_code),
                            W::global_set("$fs_scalar_code"),
                        ]);
                    }
                    when_present.extend([
                        W::local_get(&l_code),
                        W::CallIndirect {
                            table: "$fs_scalar_code_table".into(),
                            signature: "$fs_scalar_signature".into(),
                        },
                        W::local_set(if is_reduce { &l_acc } else { &l_out }),
                    ]);
                }
            }

            match mode {
                0 | 8 | 9 => {}
                1 => {
                    when_present.extend([
                        W::local_get(&l_res),
                        W::struct_get("$Array", "$array"),
                        W::local_get(&l_k),
                        W::local_get(&l_out),
                        W::array_set("$AnyrefArray"),
                    ]);
                }
                2 => {
                    let mut push_sel = vec![W::local_get(&l_res)];
                    if self.create_prop_non_null {
                        push_sel.push(W::RefAsNonNull);
                    }
                    push_sel.extend([
                        W::local_get(&l_sel),
                        W::local_get(&l_elem),
                        W::call("$fs_create_array_data_property"),
                        W::local_get(&l_sel),
                        W::I32Const(1),
                        W::I32Add,
                        W::local_set(&l_sel),
                    ]);
                    when_present.extend([
                        W::local_get(&l_out),
                        W::call(self.cast_bool),
                        W::r#if(push_sel, None),
                    ]);
                }
                3 => {
                    when_present.extend([
                        W::local_get(&l_out),
                        W::call(self.cast_bool),
                        W::r#if(
                            vec![
                                W::I32Const(1),
                                W::RefI31,
                                W::local_set(&l_ret),
                                W::br(&lbl_early),
                            ],
                            None,
                        ),
                    ]);
                }
                4 => {
                    when_present.extend([
                        W::local_get(&l_out),
                        W::call(self.cast_bool),
                        W::I32Eqz,
                        W::r#if(
                            vec![
                                W::I32Const(0),
                                W::RefI31,
                                W::local_set(&l_ret),
                                W::br(&lbl_early),
                            ],
                            None,
                        ),
                    ]);
                }
                5 => {
                    when_present.extend([
                        W::local_get(&l_out),
                        W::call(self.cast_bool),
                        W::r#if(
                            vec![
                                W::local_get(&l_elem),
                                W::local_set(&l_ret),
                                W::br(&lbl_early),
                            ],
                            None,
                        ),
                    ]);
                }
                6 => {
                    when_present.extend([
                        W::local_get(&l_out),
                        W::call(self.cast_bool),
                        W::r#if(
                            vec![
                                W::local_get(&l_k),
                                W::F64ConvertI32S,
                                W::call(self.box_number),
                                W::local_set(&l_ret),
                                W::br(&lbl_early),
                            ],
                            None,
                        ),
                    ]);
                }
                7 => {
                    let mut flat_branch = vec![W::local_get(&l_res)];
                    if self.flatten_into_non_null {
                        flat_branch.push(W::RefAsNonNull);
                    }
                    flat_branch.extend([
                        W::local_get(&l_sel),
                        W::local_get(&l_out),
                        W::call("$fs_array_flatten_into"),
                        W::local_set(&l_sel),
                    ]);
                    let mut push_one = vec![W::local_get(&l_res)];
                    if self.create_prop_non_null {
                        push_one.push(W::RefAsNonNull);
                    }
                    push_one.extend([
                        W::local_get(&l_sel),
                        W::local_get(&l_out),
                        W::call("$fs_create_array_data_property"),
                        W::local_get(&l_sel),
                        W::I32Const(1),
                        W::I32Add,
                        W::local_set(&l_sel),
                    ]);
                    when_present.extend([
                        W::local_get(&l_out),
                        W::call("$fs_is_array_for_tag"),
                        W::r#if(flat_branch, Some(push_one)),
                    ]);
                }
                _ => unreachable!(),
            }

            let loop_body = vec![
                W::local_get(&l_k),
                W::local_get(&l_len),
                W::I32GeS,
                W::br_if(&lbl_break),
                W::local_get(&l_k),
                W::local_get(&l_arr),
                W::struct_get("$Array", "$length"),
                W::I32LtS,
                W::local_get(&l_arr),
                W::struct_get("$Array", "$numbers"),
                W::ref_test(T::NullRef),
                W::I32And,
                W::r#if(
                    vec![
                        W::local_get(&l_arr),
                        W::struct_get("$Array", "$array"),
                        W::local_get(&l_k),
                        W::array_get("$AnyrefArray"),
                        W::local_tee(&l_elem),
                        W::ref_test(T::r#ref("i31")),
                        W::r#if(
                            vec![
                                W::local_get(&l_elem),
                                W::ref_cast(T::r#ref("i31")),
                                W::I31GetU,
                                W::I32Const(3),
                                W::I32Eq,
                                W::r#if(
                                    slow_fetch.clone(),
                                    Some(vec![W::I32Const(1), W::local_set(&l_pres)]),
                                ),
                            ],
                            Some(vec![W::I32Const(1), W::local_set(&l_pres)]),
                        ),
                    ],
                    Some(slow_fetch),
                ),
                W::local_get(&l_pres),
                W::r#if(when_present, None),
                W::local_get(&l_k),
                W::I32Const(1),
                W::I32Add,
                W::local_set(&l_k),
                W::br(&lbl_loop),
            ];

            let mut early_body = vec![W::block(
                &lbl_break,
                Signature::default(),
                vec![W::r#loop(&lbl_loop, loop_body)],
            )];
            match mode {
                0 | 5 => early_body.extend([W::ref_null_any(), W::local_set(&l_ret)]),
                1 | 2 | 7 => early_body.extend([W::local_get(&l_res), W::local_set(&l_ret)]),
                3 => early_body.extend([W::I32Const(0), W::RefI31, W::local_set(&l_ret)]),
                4 => early_body.extend([W::I32Const(1), W::RefI31, W::local_set(&l_ret)]),
                6 => early_body.extend([
                    W::F64Const(-1.0),
                    W::call(self.box_number),
                    W::local_set(&l_ret),
                ]),
                8 | 9 => early_body.extend([W::local_get(&l_acc), W::local_set(&l_ret)]),
                _ => unreachable!(),
            }
            fast.push(W::block(&lbl_early, Signature::default(), early_body));

            // 6. Release all temporary GC roots before leaving the fast path.
            fast.extend([
                W::RefNull(T::ref_null("$Array")),
                W::local_set(&l_arr),
                W::ref_null_any(),
                W::local_set(&l_elem),
                W::ref_null_any(),
                W::local_set(&l_out),
            ]);
            if mode == 1 || mode == 2 || mode == 7 {
                fast.extend([W::RefNull(T::ref_null("$Array")), W::local_set(&l_res)]);
            }
            if is_reduce {
                fast.extend([W::ref_null_any(), W::local_set(&l_acc)]);
            }
            if matches!(cb_kind, CallbackKind::Dynamic { .. }) {
                fast.extend([
                    W::RefNull(T::ref_null("$Function")),
                    W::local_set(&l_fn),
                    W::ref_null_any(),
                    W::local_set(&l_this),
                    W::ref_null_any(),
                    W::local_set(&l_cb),
                ]);
            }
            fast.push(W::br(&lbl_done));

            // 7. Cold `$miss` fallback: constructs closure on demand if sunk, then invokes `$fs_call_scalar*`.
            let mut done_body = vec![W::block(&lbl_miss, Signature::default(), fast)];
            done_body.extend([
                W::RefNull(T::ref_null("$Function")),
                W::local_set(&l_fn),
                W::RefNull(T::ref_null("$Array")),
                W::local_set(&l_arr),
                W::local_get(callee),
                W::local_get(recv),
            ]);
            match &cb_kind {
                CallbackKind::Closure { raw_closure_ops, .. } => {
                    done_body.extend(raw_closure_ops.iter().cloned());
                }
                CallbackKind::Dynamic { .. } => {
                    done_body.push(W::local_get(&l_cb));
                }
            }
            if mode == 9 {
                done_body.push(W::local_get(&l_acc));
                if self.has_call_scalar2 {
                    done_body.push(W::call("$fs_call_scalar2"));
                } else {
                    done_body.extend([
                        W::ref_null_any(),
                        W::ref_null_any(),
                        W::I32Const(2),
                        W::ref_null_any(),
                        W::call("$fs_call_scalar"),
                    ]);
                }
                done_body.extend([
                    W::local_set(&l_ret),
                    W::ref_null_any(),
                    W::local_set(&l_acc),
                ]);
            } else {
                if self.has_call_scalar1 {
                    done_body.push(W::call("$fs_call_scalar1"));
                } else {
                    done_body.extend([
                        W::ref_null_any(),
                        W::ref_null_any(),
                        W::ref_null_any(),
                        W::I32Const(1),
                        W::ref_null_any(),
                        W::call("$fs_call_scalar"),
                    ]);
                }
                done_body.push(W::local_set(&l_ret));
            }
            if matches!(cb_kind, CallbackKind::Dynamic { .. }) {
                done_body.extend([W::ref_null_any(), W::local_set(&l_cb)]);
            }

            pre.push(W::block(&lbl_done, Signature::default(), done_body));
            pre.extend([
                W::local_get(&l_ret),
                W::ref_null_any(),
                W::local_set(&l_ret),
            ]);
            pre
        }

        fn match_native_direct_array_call(
            &self,
            list: &[W],
            at: usize,
            callee: &Name,
            recv: &Name,
            arg_tmp: &Name,
            arg1_tmp: Option<&Name>,
            expected_scalar: &str,
        ) -> Option<usize> {
            let matches_win = |win: &[W]| -> bool {
                match arg1_tmp {
                    None => matches!(
                        win,
                        [
                            W::LocalGet(r),
                            W::LocalGet(a),
                            W::RefNull(_),
                            W::RefNull(_),
                            W::RefNull(_),
                            W::I32Const(1),
                            W::RefNull(_),
                            W::Call(sc),
                            W::LocalSet(dr),
                        ] if r == recv && a == arg_tmp && sc == expected_scalar && dr == crate::call_protocol::DIRECT_RESULT
                    ),
                    Some(a1) => matches!(
                        win,
                        [
                            W::LocalGet(r),
                            W::LocalGet(a0),
                            W::LocalGet(b1),
                            W::RefNull(_),
                            W::RefNull(_),
                            W::I32Const(2),
                            W::RefNull(_),
                            W::Call(sc),
                            W::LocalSet(dr),
                        ] if r == recv && a0 == arg_tmp && b1 == a1 && sc == expected_scalar && dr == crate::call_protocol::DIRECT_RESULT
                    ),
                }
            };

            if at + 1 < list.len()
                && let W::Block { label, instructions, .. } = &list[at]
                && label == crate::spec_inline::DONE_LABEL
                && matches!(&list[at + 1], W::LocalGet(dr) if dr == crate::call_protocol::DIRECT_RESULT)
            {
                let outer = instructions.borrow();
                if let Some(W::Block { label: miss_lbl, instructions: inner_rc, .. }) = outer.first()
                    && miss_lbl == crate::call_protocol::INLINE_TARGET_MISS
                {
                    let inner = inner_rc.borrow();
                    if inner.first() == Some(&W::LocalGet(callee.clone()))
                        && inner.windows(9).any(matches_win)
                    {
                        return Some(at + 1);
                    }
                }
            }
            if at + 6 < list.len()
                && list[at] == W::LocalGet(callee.clone())
                && matches!(&list[at + 3], W::LocalTee(dc) if dc == crate::call_protocol::DIRECT_CALLEE)
                && matches!(&list[at + 4], W::RefTest(T::NullRef))
                && let W::If { r#else: Some(direct_rc), .. } = &list[at + 5]
                && matches!(&list[at + 6], W::LocalGet(dr) if dr == crate::call_protocol::DIRECT_RESULT)
            {
                let direct = direct_rc.borrow();
                if direct.windows(9).any(matches_win) {
                    return Some(at + 6);
                }
            }
            None
        }

        fn classify_cb(
            &self,
            cb_slice: &[W],
            recv: &Name,
            callee: &Name,
        ) -> Option<CallbackKind> {
            if let Some(closure) = parse_inline_closure(
                cb_slice,
                self.module,
                self.base,
                self.table_entries,
                recv.as_str(),
                callee.as_str(),
            ) {
                Some(CallbackKind::Closure {
                    closure,
                    raw_closure_ops: cb_slice.to_vec(),
                })
            } else if self.has_scalar_table
                && is_pure_cb_expr(cb_slice, recv.as_str(), callee.as_str(), self.module)
            {
                Some(CallbackKind::Dynamic {
                    cb_ops: cb_slice.to_vec(),
                })
            } else {
                None
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn rewrite_list(
            &self,
            list: &mut Vec<W>,
            hof_depth: usize,
            anyref_locals: &std::collections::HashSet<Name>,
            gets: &std::collections::HashMap<Name, usize>,
            sets: &std::collections::HashMap<Name, usize>,
            site_counter: &mut usize,
            hof_locals: &mut HofLocals,
        ) {
            if hof_depth >= 2 {
                return;
            }
            let mut p = 0usize;
            while p < list.len() {
                if *site_counter < 8
                    && p + 5 < list.len()
                    && let W::LocalTee(recv) | W::LocalGet(recv) = &list[p]
                    && anyref_locals.contains(recv)
                    && let Some(name_off) = list[p + 1].data_identity()
                    && let Some(&(_, base_mode, method_code, ref expected_scalar)) = self
                        .active_methods
                        .iter()
                        .find(|(off, ..)| *off == name_off)
                    && let Some(site_len) = site_len_at_hof(list, p + 2)
                    && p + 3 + site_len < list.len()
                    && matches!(
                        &list[p + 2 + site_len],
                        W::Call(m)
                            if matches!(
                                m.as_str(),
                                "$fs_read_method_at"
                                    | "$fs_unit_method_at"
                                    | "$fs_unit_array_method_at"
                            )
                    )
                    && let W::LocalSet(callee) = &list[p + 3 + site_len]
                    && callee != recv
                    && callee.starts_with("$callee")
                {
                    let after_set = p + 4 + site_len;
                    let callee_gets = gets.get(callee).copied().unwrap_or(0);
                    let callee_sets = sets.get(callee).copied().unwrap_or(0);
                    let can_1arg = self.has_call_scalar1 || self.has_call_scalar;
                    let can_2arg =
                        base_mode == 8 && (self.has_call_scalar2 || self.has_call_scalar);

                    let mut matched: Option<(usize, u8, CallbackKind, Option<Vec<W>>)> = None;

                    if callee_gets == 1 && callee_sets == 1 {
                        let scan_end = (after_set + 48).min(list.len());
                        if after_set + 4 <= scan_end
                            && list[after_set] == W::LocalGet(callee.clone())
                            && list[after_set + 1] == W::LocalGet(recv.clone())
                        {
                            for q in (after_set + 3)..scan_end {
                                let W::Call(cname) = &list[q] else { continue };
                                // 1-arg stack calls (`$fs_call_scalar1` or `$fs_call_scalar` with argc=1)
                                if can_1arg {
                                    let cb_end = if cname == "$fs_call_scalar1" {
                                        Some(q)
                                    } else if cname == "$fs_call_scalar"
                                        && q >= after_set + 8
                                        && list[q - 1] == W::ref_null_any()
                                        && list[q - 2] == W::I32Const(1)
                                        && list[q - 5..q - 2]
                                            .iter()
                                            .all(|w| *w == W::ref_null_any())
                                    {
                                        Some(q - 5)
                                    } else {
                                        None
                                    };
                                    if let Some(end_cb) = cb_end {
                                        let cb_slice = &list[after_set + 2..end_cb];
                                        if let Some(cb_kind) =
                                            self.classify_cb(cb_slice, recv, callee)
                                        {
                                            matched = Some((q, base_mode, cb_kind, None));
                                        }
                                        break;
                                    }
                                }
                                // 2-arg stack `reduce(cb, init)` (`$fs_call_scalar2` or `$fs_call_scalar` with argc=2)
                                if can_2arg {
                                    let args_end = if cname == "$fs_call_scalar2" {
                                        Some(q)
                                    } else if cname == "$fs_call_scalar"
                                        && q >= after_set + 8
                                        && list[q - 1] == W::ref_null_any()
                                        && list[q - 2] == W::I32Const(2)
                                        && list[q - 4..q - 2]
                                            .iter()
                                            .all(|w| *w == W::ref_null_any())
                                    {
                                        Some(q - 4)
                                    } else {
                                        None
                                    };
                                    if let Some(end_args) = args_end {
                                        let args_slice = &list[after_set + 2..end_args];
                                        if let Some((closure, cb_len)) =
                                            parse_inline_closure_prefix(
                                                args_slice,
                                                self.module,
                                                self.base,
                                                self.table_entries,
                                                recv.as_str(),
                                                callee.as_str(),
                                            )
                                            && cb_len < args_slice.len()
                                        {
                                            let init_slice = &args_slice[cb_len..];
                                            let mut prot =
                                                vec![recv.as_str(), callee.as_str()];
                                            for sop in &closure.scope_ops {
                                                if let W::LocalGet(l) = sop {
                                                    prot.push(l.as_str());
                                                }
                                            }
                                            if let W::LocalGet(l) = &closure.this_op {
                                                prot.push(l.as_str());
                                            }
                                            if single_value_expr_end(
                                                init_slice,
                                                self.module,
                                                &prot,
                                            ) == Some(init_slice.len())
                                            {
                                                matched = Some((
                                                    q,
                                                    9,
                                                    CallbackKind::Closure {
                                                        closure,
                                                        raw_closure_ops: args_slice[..cb_len]
                                                            .to_vec(),
                                                    },
                                                    Some(init_slice.to_vec()),
                                                ));
                                                break;
                                            }
                                        } else if self.has_scalar_table
                                            && args_slice.len() >= 2
                                            && is_pure_cb_expr(
                                                &args_slice[..1],
                                                recv.as_str(),
                                                callee.as_str(),
                                                self.module,
                                            )
                                        {
                                            let init_slice = &args_slice[1..];
                                            let mut prot =
                                                vec![recv.as_str(), callee.as_str()];
                                            if let W::LocalGet(l) = &args_slice[0] {
                                                prot.push(l.as_str());
                                            }
                                            if single_value_expr_end(
                                                init_slice,
                                                self.module,
                                                &prot,
                                            ) == Some(init_slice.len())
                                            {
                                                matched = Some((
                                                    q,
                                                    9,
                                                    CallbackKind::Dynamic {
                                                        cb_ops: args_slice[..1].to_vec(),
                                                    },
                                                    Some(init_slice.to_vec()),
                                                ));
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Spilled `$arg` temp locals before `$fs_call_scalar{,1,2}`
                        if matched.is_none() {
                            for set_pos in (after_set + 1)..scan_end.saturating_sub(4) {
                                let W::LocalSet(arg_tmp) = &list[set_pos] else {
                                    continue;
                                };
                                if !is_arg_temp_hof(arg_tmp.as_str())
                                    || arg_tmp == recv
                                    || arg_tmp == callee
                                    || gets.get(arg_tmp).copied() != Some(1)
                                    || sets.get(arg_tmp).copied() != Some(1)
                                {
                                    continue;
                                }
                                let cb_slice = &list[after_set..set_pos];

                                // 1-arg spilled `$fs_call_scalar1` or `$fs_call_scalar`
                                if can_1arg {
                                    let end_1arg = if set_pos + 4 < list.len()
                                        && list[set_pos + 1] == W::LocalGet(callee.clone())
                                        && list[set_pos + 2] == W::LocalGet(recv.clone())
                                        && list[set_pos + 3] == W::LocalGet(arg_tmp.clone())
                                        && matches!(&list[set_pos + 4], W::Call(c) if c == "$fs_call_scalar1")
                                    {
                                        Some(set_pos + 4)
                                    } else if set_pos + 9 < list.len()
                                        && list[set_pos + 1] == W::LocalGet(callee.clone())
                                        && list[set_pos + 2] == W::LocalGet(recv.clone())
                                        && list[set_pos + 3] == W::LocalGet(arg_tmp.clone())
                                        && list[set_pos + 4..set_pos + 7]
                                            .iter()
                                            .all(|w| *w == W::ref_null_any())
                                        && list[set_pos + 7] == W::I32Const(1)
                                        && list[set_pos + 8] == W::ref_null_any()
                                        && matches!(&list[set_pos + 9], W::Call(c) if c == "$fs_call_scalar")
                                    {
                                        Some(set_pos + 9)
                                    } else {
                                        None
                                    };
                                    if let Some(end_q) = end_1arg {
                                        if let Some(cb_kind) =
                                            self.classify_cb(cb_slice, recv, callee)
                                        {
                                            matched = Some((end_q, base_mode, cb_kind, None));
                                        }
                                        break;
                                    }
                                }

                                // 2-arg spilled `reduce(cb, init)` (`$arg0` + `$arg1` or `$arg0` + inline `init`)
                                if can_2arg
                                    && let Some(cb_kind) = self.classify_cb(cb_slice, recv, callee)
                                {
                                    let mut prot_owned = vec![
                                        recv.to_string(),
                                        callee.to_string(),
                                        arg_tmp.to_string(),
                                    ];
                                    match &cb_kind {
                                        CallbackKind::Closure { closure, .. } => {
                                            for sop in &closure.scope_ops {
                                                if let W::LocalGet(l) = sop {
                                                    prot_owned.push(l.to_string());
                                                }
                                            }
                                            if let W::LocalGet(l) = &closure.this_op {
                                                prot_owned.push(l.to_string());
                                            }
                                        }
                                        CallbackKind::Dynamic { cb_ops } => {
                                            if let Some(W::LocalGet(l)) = cb_ops.first() {
                                                prot_owned.push(l.to_string());
                                            }
                                        }
                                    }
                                    let prot: Vec<&str> =
                                        prot_owned.iter().map(String::as_str).collect();

                                    // Case 2a: `<cb>; local.set $arg0; local.get $callee; local.get $recv; local.get $arg0; <init>; call ...`
                                    if set_pos + 5 < list.len()
                                        && list[set_pos + 1] == W::LocalGet(callee.clone())
                                        && list[set_pos + 2] == W::LocalGet(recv.clone())
                                        && list[set_pos + 3] == W::LocalGet(arg_tmp.clone())
                                    {
                                        let init_start = set_pos + 4;
                                        let sub_end = (init_start + 16).min(list.len());
                                        for q2 in (init_start + 1)..sub_end {
                                            let W::Call(cname) = &list[q2] else { continue };
                                            let init_end = if cname == "$fs_call_scalar2" {
                                                Some(q2)
                                            } else if cname == "$fs_call_scalar"
                                                && q2 >= init_start + 5
                                                && list[q2 - 1] == W::ref_null_any()
                                                && list[q2 - 2] == W::I32Const(2)
                                                && list[q2 - 4..q2 - 2]
                                                    .iter()
                                                    .all(|w| *w == W::ref_null_any())
                                            {
                                                Some(q2 - 4)
                                            } else {
                                                None
                                            };
                                            if let Some(ie) = init_end {
                                                let init_slice = &list[init_start..ie];
                                                if single_value_expr_end(
                                                    init_slice,
                                                    self.module,
                                                    &prot,
                                                ) == Some(init_slice.len())
                                                {
                                                    matched = Some((
                                                        q2,
                                                        9,
                                                        cb_kind.clone(),
                                                        Some(init_slice.to_vec()),
                                                    ));
                                                }
                                                break;
                                            }
                                        }
                                        if matched.is_some() {
                                            break;
                                        }
                                    }

                                    // Case 2b: `<cb>; local.set $arg0; <init>; local.set $arg1; local.get $callee; local.get $recv; local.get $arg0; local.get $arg1; call ...`
                                    let sub_end = (set_pos + 24).min(list.len());
                                    for set1_pos in (set_pos + 2)..sub_end.saturating_sub(4) {
                                        let W::LocalSet(arg1_tmp) = &list[set1_pos] else {
                                            continue;
                                        };
                                        if !is_arg_temp_hof(arg1_tmp.as_str())
                                            || arg1_tmp == recv
                                            || arg1_tmp == callee
                                            || arg1_tmp == arg_tmp
                                            || gets.get(arg1_tmp).copied() != Some(1)
                                            || sets.get(arg1_tmp).copied() != Some(1)
                                        {
                                            continue;
                                        }
                                        let init_slice = &list[set_pos + 1..set1_pos];
                                        if !ops_do_not_write_locals(init_slice, &prot) {
                                            break;
                                        }
                                        let end_2arg = if set1_pos + 5 < list.len()
                                            && list[set1_pos + 1] == W::LocalGet(callee.clone())
                                            && list[set1_pos + 2] == W::LocalGet(recv.clone())
                                            && list[set1_pos + 3] == W::LocalGet(arg_tmp.clone())
                                            && list[set1_pos + 4] == W::LocalGet(arg1_tmp.clone())
                                            && matches!(&list[set1_pos + 5], W::Call(c) if c == "$fs_call_scalar2")
                                        {
                                            Some(set1_pos + 5)
                                        } else if set1_pos + 9 < list.len()
                                            && list[set1_pos + 1] == W::LocalGet(callee.clone())
                                            && list[set1_pos + 2] == W::LocalGet(recv.clone())
                                            && list[set1_pos + 3] == W::LocalGet(arg_tmp.clone())
                                            && list[set1_pos + 4] == W::LocalGet(arg1_tmp.clone())
                                            && list[set1_pos + 5..set1_pos + 7]
                                                .iter()
                                                .all(|w| *w == W::ref_null_any())
                                            && list[set1_pos + 7] == W::I32Const(2)
                                            && list[set1_pos + 8] == W::ref_null_any()
                                            && matches!(&list[set1_pos + 9], W::Call(c) if c == "$fs_call_scalar")
                                        {
                                            Some(set1_pos + 9)
                                        } else {
                                            None
                                        };
                                        if let Some(end_q) = end_2arg {
                                            matched = Some((
                                                end_q,
                                                9,
                                                cb_kind.clone(),
                                                Some(init_slice.to_vec()),
                                            ));
                                            break;
                                        }
                                    }
                                    break;
                                }
                            }
                        }
                    }

                    // Shape 3: Native direct call (`$fs_scalar_body_Array_<method>`)
                    if matched.is_none() && callee_sets == 1 {
                        let scan_end = (after_set + 36).min(list.len());
                        for set_pos in (after_set + 1)..scan_end {
                            let W::LocalSet(arg_tmp) = &list[set_pos] else {
                                continue;
                            };
                            if !is_arg_temp_hof(arg_tmp.as_str())
                                || arg_tmp == recv
                                || arg_tmp == callee
                                || sets.get(arg_tmp).copied() != Some(1)
                                || gets.get(arg_tmp).copied() != Some(2)
                            {
                                continue;
                            }
                            let cb_slice = &list[after_set..set_pos];
                            if can_1arg
                                && let Some(end_idx) = self.match_native_direct_array_call(
                                    list,
                                    set_pos + 1,
                                    callee,
                                    recv,
                                    arg_tmp,
                                    None,
                                    expected_scalar.as_str(),
                                )
                            {
                                if let Some(cb_kind) = self.classify_cb(cb_slice, recv, callee) {
                                    matched = Some((end_idx, base_mode, cb_kind, None));
                                }
                                break;
                            }
                            if can_2arg
                                && let Some(cb_kind) = self.classify_cb(cb_slice, recv, callee)
                            {
                                let mut prot =
                                    vec![recv.as_str(), callee.as_str(), arg_tmp.as_str()];
                                match &cb_kind {
                                    CallbackKind::Closure { closure, .. } => {
                                        for sop in &closure.scope_ops {
                                            if let W::LocalGet(l) = sop {
                                                prot.push(l.as_str());
                                            }
                                        }
                                        if let W::LocalGet(l) = &closure.this_op {
                                            prot.push(l.as_str());
                                        }
                                    }
                                    CallbackKind::Dynamic { cb_ops } => {
                                        if let Some(W::LocalGet(l)) = cb_ops.first() {
                                            prot.push(l.as_str());
                                        }
                                    }
                                }
                                let sub_end = (set_pos + 24).min(list.len());
                                for set1_pos in (set_pos + 2)..sub_end {
                                    let W::LocalSet(arg1_tmp) = &list[set1_pos] else {
                                        continue;
                                    };
                                    if !is_arg_temp_hof(arg1_tmp.as_str())
                                        || arg1_tmp == recv
                                        || arg1_tmp == callee
                                        || arg1_tmp == arg_tmp
                                        || sets.get(arg1_tmp).copied() != Some(1)
                                        || gets.get(arg1_tmp).copied() != Some(2)
                                    {
                                        continue;
                                    }
                                    let init_slice = &list[set_pos + 1..set1_pos];
                                    if !ops_do_not_write_locals(init_slice, &prot) {
                                        break;
                                    }
                                    if let Some(end_idx) = self.match_native_direct_array_call(
                                        list,
                                        set1_pos + 1,
                                        callee,
                                        recv,
                                        arg_tmp,
                                        Some(arg1_tmp),
                                        expected_scalar.as_str(),
                                    ) {
                                        matched = Some((
                                            end_idx,
                                            9,
                                            cb_kind.clone(),
                                            Some(init_slice.to_vec()),
                                        ));
                                        break;
                                    }
                                }
                                break;
                            }
                        }
                    }

                    if let Some((end_idx, eff_mode, cb_kind, init_ops)) = matched {
                        let recv_clone = recv.clone();
                        let callee_clone = callee.clone();
                        let sid = *site_counter;
                        *site_counter += 1;
                        let rep = self.emit_hof_site(
                            sid,
                            hof_depth,
                            eff_mode,
                            method_code,
                            &recv_clone,
                            &callee_clone,
                            cb_kind,
                            init_ops,
                            hof_locals,
                        );
                        let rep_len = rep.len();
                        list.splice(after_set..=end_idx, rep);
                        p = after_set + rep_len;
                        continue;
                    }
                }

                crate::late_cleanup::for_each_list(&mut list[p], |child| {
                    self.rewrite_list(
                        child,
                        hof_depth,
                        anyref_locals,
                        gets,
                        sets,
                        site_counter,
                        hof_locals,
                    );
                });
                p += 1;
            }
        }
    }

    let emit_params = EmitParams {
        active_methods: &active_methods,
        module,
        base,
        table_entries,
        box_number,
        cast_bool,
        has_call_scalar,
        has_call_scalar1,
        has_call_scalar2,
        has_scalar_table,
        has_scalar_code_global,
        has_array_cell,
        numbers_pass_non_null,
        present_elem_non_null,
        elem_value_non_null,
        create_prop_non_null,
        flatten_into_non_null,
        array_cell_non_null,
        create_array_returns_any,
    };

    let candidate_names: Vec<String> = module
        .own_function_values()
        .filter(|f| {
            let fname = f.name.as_str();
            if module.is_frozen(fname) {
                return false;
            }
            if let Some(prog) = program {
                if !prog.contains(fname)
                    && !prog.contains(crate::call_protocol::program_function(fname))
                    && !crate::late_cleanup::is_program_function(fname, program)
                {
                    return false;
                }
            } else if fname != "init"
                && !fname.starts_with("fs_scalar_body_")
                && !fname.starts_with("fs_async_")
            {
                return false;
            }
            let body = f.body.borrow();
            !body.is_empty() && crate::global_records::instruction_count(&body) < 10_000
        })
        .map(|f| f.name.to_string())
        .collect();

    let mut pending_updates: Vec<(String, Vec<W>, HofLocals)> = Vec::new();
    for fname in candidate_names {
        let Some(func) = module.get_function(&fname) else {
            continue;
        };
        let mut anyref_locals = std::collections::HashSet::new();
        for (pname, pty) in &func.params {
            if *pty == T::Anyref
                && let Some(n) = pname
            {
                anyref_locals.insert(n.clone());
            }
        }
        for (lname, lty) in &func.locals {
            if *lty == T::Anyref {
                anyref_locals.insert(lname.clone());
            }
        }
        let mut gets = std::collections::HashMap::new();
        let mut sets = std::collections::HashMap::new();
        {
            let body = func.body.borrow();
            count_local_mentions_hof(&body, &mut gets, &mut sets);
        }
        let mut body_clone = tarnik_ast::deep_clone_instructions(&func.body.borrow());
        let mut site_counter = 0usize;
        let mut hof_locals = HofLocals::default();
        emit_params.rewrite_list(
            &mut body_clone,
            0,
            &anyref_locals,
            &gets,
            &sets,
            &mut site_counter,
            &mut hof_locals,
        );
        if site_counter != 0 {
            pending_updates.push((fname, body_clone, hof_locals));
        }
    }

    let any_changed = !pending_updates.is_empty();
    for (fname, new_body, hof_locals) in pending_updates {
        if let Some(func) = module.get_function_mut(&fname) {
            func.set_body(new_body);
            hof_locals.install(func);
        }
    }
    any_changed
}

#[cfg(test)]
mod tests {
    #[test]
    fn promoted_unit_lowers_function_call_sites() {
        let source = r#"
            function call0(f) { return f.call(); }
            function call1(f, t) { return f.call(t); }
            function call2(f, t, a) { return f.call(t, a); }
            function call2Lit(f, t) { return f.call(t, "k"); }
            function call3(f, t, a, b) { return f.call(t, a, b); }
            function call4(f, t, a, b, c) { return f.call(t, a, b, c); }
            function call5(f, t, a, b, c, d) { return f.call(t, a, b, c, d); }
            function callEffect(f, g, a) { return f.call(g(), a); }
            const ctx = { v: 10 };
            function add(a, b, c, d) { return (this ? this.v : 0) + (a || 0) + (b || 0) + (c || 0) + (d || 0); }
            function key(k) { return this.v + ":" + k; }
            const orig = Function.prototype.call;
            const r = [
                call0(() => 7),
                call1(add, ctx),
                call2(add, ctx, 1),
                call2Lit(key, ctx),
                call3(add, ctx, 1, 2),
                call4(add, ctx, 1, 2, 3),
                call5(add, ctx, 1, 2, 3, 4),
                callEffect(add, () => { Function.prototype.call = () => 999; return ctx; }, 5),
                call2(add, ctx, 5),
            ];
            Function.prototype.call = orig;
            console.log(r.join(","));
        "#;
        let wasm = crate::units::testing::unit(source);
        let mut imports = std::collections::BTreeSet::new();
        for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
            if let wasmparser::Payload::ImportSection(reader) = payload.unwrap() {
                for group in reader {
                    for import in group.unwrap() {
                        imports.insert(import.unwrap().1.name.to_owned());
                    }
                }
            }
        }
        assert!(imports.contains("func/fs_call_scalar_this"), "expected direct fn.call lowering import; got {imports:?}");
        assert!(imports.contains("table/fs_scalar_code_table"), "expected direct indirect dispatch table");
        assert!(!imports.contains("func/fs_intrinsic_call_3"), "expected 3-arg .call lowered away from fs_intrinsic_call_3");
        let output = crate::units::testing::try_run_unit(&wasm, None).unwrap();
        assert_eq!(output.trim(), "7,10,11,10:k,13,16,20,15,999");
    }
}
