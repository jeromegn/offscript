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
use anyhow::{Result, ensure};
use jawsm::intrinsics::{INTRINSICS, Intrinsic};
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub lowered: usize,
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
    /// Unit copies can read flat UTF-16 without importing fs_string_code.
    flat_wide: bool,
    /// The code indices of the intrinsic's built-ins, in its order.
    codes: Vec<usize>,
    /// The key `lastIndex`, when the module has RegExp's fast scan
    /// (`regexp_test`).
    last_index: Option<usize>,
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

/// `$xN` truncated (ToIntegerOrInfinity, except that NaN and values outside
/// i32 take the slow path) into `$iN`.
fn integer(index: usize) -> String {
    format!(
        "local.get $x{index} f64.trunc local.tee $x{index} i32.trunc_sat_f64_s local.tee $i{index}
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
        ("charCodeAt", 1) => {
            let mut locals = string_locals();
            locals.extend([("$i0", T::I32), ("$code", T::I32)]);
            let wide = if emit.flat_wide { format!(
                "block $fs_rope
                   block $fs_chars (result (ref $StringChars))
                     local.get $text struct.get $String $data
                     br_on_cast $fs_chars anyref (ref $StringChars)
                     drop br $fs_rope
                   end
                   local.get $text struct.get $String $info i32.const 536870911 i32.and
                   local.get $i0 i32.add array.get_u $StringChars local.set $code
                   {}
                 end", emit.unsigned_result("$code")) } else { String::new() };
            let string = format!(
                "local.get $i0 local.get $text struct.get $String $length i32.ge_u br_if $fs_slow
                 (block $fs_wide
                   (block $fs_bytes (result (ref $StringBytes))
                     local.get $text struct.get $String $data
                     br_on_cast $fs_bytes anyref (ref $StringBytes)
                     drop br $fs_wide)
                   local.get $text struct.get $String $info i32.const 536870911 i32.and
                   local.get $i0 i32.add array.get_u $StringBytes local.set $code
                   {})
                 {wide}
                 local.get $text ref.as_non_null local.get $i0 call $fs_string_code local.set $code
                 {}",
                emit.unsigned_result("$code"),
                emit.unsigned_result("$code"),
            );
            let literal = format!(
                "local.get $i0 local.get $literal struct.get $StaticString $length i32.ge_u br_if $fs_slow
                 local.get $literal struct.get $StaticString $offset
                 local.get $i0 i32.const 1 i32.shl i32.add i32.load16_u local.set $code
                 {}",
                emit.unsigned_result("$code"),
            );
            Body {
                locals,
                text: format!("{}{}{}", emit.number(0), integer(0), receiver(&string, &literal)),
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
        ("test", 1) => Body {
            locals: vec![
                ("$found", T::I32),
                ("$object", T::r#ref("$Object")),
                ("$record", T::r#ref("$RegExpRecord")),
                ("$words", T::r#ref("$I32Array")),
                ("$property", T::r#ref("$Property")),
            ],
            text: format!(
                "{} local.tee $found i32.const 0 i32.lt_s br_if $fs_slow
                 local.get $found ref.i31 {}",
                regexp_test(emit.last_index?),
                emit.other_result()
            ),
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

/// The key `lastIndex` when the module has what `regexp_test` calls: the
/// runtime's classified-set scan (src/ecmascript/regexp.rs) and the pinned
/// %RegExp.prototype% cells.
fn regexp_test_key(module: &WatModule) -> Option<usize> {
    if module.get_function("fs_regex_ascii_scan").is_none()
        || module.get_function("fs_regexp_pinned_cell_intact").is_none()
        || !module.globals.contains_key("$fs_regexp_prototype")
    {
        return None;
    }
    let key: Vec<u8> = "lastIndex".encode_utf16().flat_map(u16::to_le_bytes).collect();
    module.data_offset_of(&key)
}

/// RegExp.prototype.test(S) for `$this` and `$a0`, as RegExp_test's own fast
/// path answers it: 1 or 0 on the stack, or -1 when the engine must run, or
/// a branch to `$fs_slow` when the built-in could observe anything. That
/// needs a String subject (ToString runs no code); a RegExp neither global
/// nor sticky whose record holds a classified set (`names`); one own
/// property, lastIndex, holding a Number (RegExpBuiltinExec's ToLength of it
/// always runs, but then runs no code, and its result is unused); and the
/// intrinsic %RegExp.prototype% as prototype, with its original exec (so
/// RegExpExec calls the built-in exec).
fn regexp_test(last_index: usize) -> String {
    format!(
        "(block $fs_receiver (result (ref $Object))
           local.get $this br_on_cast $fs_receiver anyref (ref $Object) drop br $fs_slow)
         local.set $object
         (block $fs_regexp (result (ref $RegExpRecord))
           local.get $object struct.get $Object $value
           br_on_cast $fs_regexp anyref (ref $RegExpRecord) drop br $fs_slow)
         local.tee $record struct.get $RegExpRecord $bits i32.const 130 i32.and br_if $fs_slow
         (block $fs_class (result (ref $I32Array))
           local.get $record struct.get $RegExpRecord $names
           br_on_cast $fs_class anyref (ref $I32Array) drop br $fs_slow)
         local.set $words
         local.get $a0 ref.test (ref $String)
         local.get $a0 ref.test (ref $StaticString) i32.or i32.eqz br_if $fs_slow
         local.get $object struct.get $Object $size i32.const 1 i32.ne br_if $fs_slow
         local.get $object struct.get $Object $shape ref.is_null i32.eqz br_if $fs_slow
         local.get $object struct.get $Object $entries i32.const 0 array.get $PropertyEntriesArray
         br_on_null $fs_slow local.tee $property
         struct.get $Property $key i32.const {last_index} i32.ne br_if $fs_slow
         local.get $property struct.get $Property $value ref.test (ref $Number) i32.eqz br_if $fs_slow
         (block $fs_prototype (result (ref $Object))
           local.get $object struct.get $Object $own_prototype
           br_on_cast $fs_prototype anyref (ref $Object) drop br $fs_slow)
         (block $fs_intrinsic (result (ref $Object))
           global.get $fs_regexp_prototype
           br_on_cast $fs_intrinsic anyref (ref $Object) drop br $fs_slow)
         ref.eq i32.eqz br_if $fs_slow
         i32.const 0 call $fs_regexp_pinned_cell_intact i32.eqz br_if $fs_slow
         local.get $a0 local.get $words i32.const 1 call $fs_regex_ascii_scan"
    )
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
        matches!(intrinsic.method, "get" | "has" | "set" | "add" | "delete")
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
    let last_index = regexp_test_key(module);
    for (intrinsic, name, variant) in variants() {
        let codes: Option<Vec<usize>> = intrinsic
            .builtins
            .iter()
            .map(|builtin| entries.iter().position(|entry| entry == builtin))
            .collect();
        let Some(codes) = codes else { continue };
        let emit = Emit { variant, box_number, small_numbers, flat_wide: false, codes: codes.clone(), last_index };
        let Some(body) = fast(intrinsic, &emit) else { continue };
        let Some(stub) = module.get_function(name.trim_start_matches('$')) else { continue };
        ensure!(stub.params.len() == intrinsic.arity + 2, "intrinsic signature changed");
        // Intrinsics can be enabled independently of numeric locals. Install
        // imul's dependency here, only when its fast path is actually emitted.
        if intrinsic.method == "imul" && module.get_function("fs_number_to_int32").is_none() {
            module.add_function(crate::numeric_locals::integer_conversion_helper(module)?);
        }
        let mut function = signature(name, variant);
        function.add_local_exact("$function", T::r#ref("$Function"));
        for (local, ty) in body.locals {
            function.add_local_exact(local, ty);
        }
        let mut check = codes
            .iter()
            .map(|code| format!("local.get $function struct.get $Function $func i32.const {code} i32.eq"))
            .collect::<Vec<_>>()
            .join("\n");
        check.push_str(&" i32.or".repeat(codes.len() - 1));
        check.push_str(" i32.eqz br_if $fs_slow");
        if dispatches_itself(intrinsic) {
            check.clear();
        }
        // One control instruction per line (crate::exceptions).
        function.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "(block $fs_slow
               (block $fs_code (result (ref $Function))
                 local.get $func br_on_cast $fs_code anyref (ref $Function)
                 drop br $fs_slow)
               local.set $function
               {check}
               {})
             {}",
            body.text,
            fallback(variant, box_number),
        ))));
        module.get_function_mut(name.trim_start_matches('$')).unwrap().replace(function);
        stats.lowered += 1;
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
pub(crate) fn localize_strings(module: &mut WatModule, entries: &crate::function_tables::RuntimeEntries) {
    if !crate::native_ops::enabled("STRING") { return; }
    fn visit(list: &mut Vec<W>, looping: bool, used: &mut std::collections::BTreeSet<String>) {
        for w in list {
            if let W::Call(name) = w {
                // charCodeAt is also hot in straight-line tokenizer code
                // (one call per token); the others pay off only in loops.
                if (looping && ["$fs_intrinsic_charAt_1", "$fs_intrinsic_codePointAt_1"].iter()
                    .any(|prefix| name.starts_with(prefix))) || name.starts_with("$fs_intrinsic_charCodeAt_1") {
                    used.insert(name.to_string());
                    *name = format!("$fs_native_{}", name.trim_start_matches('$')).into();
                }
            } else {
                let looping = looping || matches!(w, W::Loop { .. });
                for l in tarnik_ast::rewrite::nested_lists(w) { visit(&mut l.borrow_mut(), looping, used); }
            }
        }
    }
    let mut used = std::collections::BTreeSet::new();
    for f in module.functions_mut() { visit(&mut f.body.borrow_mut(), false, &mut used); }
    for (intrinsic, name, variant) in variants().filter(|(_, name, _)| used.contains(*name)) {
        let codes: Option<Vec<usize>> = intrinsic.builtins.iter().map(|name| entries.get(name).map(|n| n as usize)).collect();
        let codes = codes.expect("string intrinsic code entry");
        let emit = Emit { variant, box_number: "struct.new $Number", small_numbers: false, flat_wide: true, codes: codes.clone(), last_index: None };
        let body = fast(intrinsic, &emit).expect("string intrinsic body");
        let mut f = signature(&format!("$fs_native_{}", name.trim_start_matches('$')), variant);
        f.add_local_exact("$function", T::r#ref("$Function"));
        for (local, ty) in body.locals { f.add_local_exact(local, ty); }
        let check = format!("local.get $function struct.get $Function $func i32.const {} i32.ne br_if $fs_slow", codes[0]);
        let arguments = (0..variant.arity).map(|i| format!("local.get ${}{i}", if variant.unboxed { "x" } else { "a" })).collect::<Vec<_>>().join(" ");
        f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "block $fs_slow
               block $fs_code (result (ref $Function))
                 local.get $func br_on_cast $fs_code anyref (ref $Function)
                 drop br $fs_slow
               end
               local.set $function {check} {}
             end
             local.get $func local.get $this {arguments} return_call {name}", body.text))));
        module.add_function(f);
    }
}
