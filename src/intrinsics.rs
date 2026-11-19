//! Call-site intrinsics for the hottest built-ins (docs/builtin-calls.md,
//! "Call-site intrinsics").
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
        // Map and Set methods on an Object whose internal slot is the
        // collection's table: a Map's (flag 0) for the Map built-ins, a
        // Set's (flag 1) for the Set ones, as fs_collection_receiver
        // requires; the lookup and update are the built-ins' own.
        ("get" | "set" | "has" | "add" | "delete", _) => {
            let set = match intrinsic.method {
                "get" | "set" => "i32.const 0".to_owned(),
                "add" => "i32.const 1".to_owned(),
                // The Set built-in is the second.
                _ => format!("local.get $function struct.get $Function $func i32.const {} i32.eq", emit.codes[1]),
            };
            let receiver = format!(
                "(block $fs_object (result (ref $Object))
                   local.get $this br_on_cast $fs_object anyref (ref $Object)
                   drop br $fs_slow)
                 local.tee $object struct.get $Object $value local.set $inner
                 (block $fs_table (result (ref $CollectionTable))
                   local.get $inner br_on_cast $fs_table anyref (ref $CollectionTable)
                   drop br $fs_slow)
                 local.tee $table struct.get $CollectionTable $flags i32.const 1 i32.and
                 {set} i32.ne br_if $fs_slow "
            );
            let operation = match intrinsic.method {
                "get" => "local.get $table ref.as_non_null local.get $a0 local.get $a0 call $fs_collection_hash call $fs_collection_find local.tee $found
                          i32.const 0 i32.lt_s
                          if ref.null any return end
                          local.get $table struct.get $CollectionTable $entries
                          local.get $found i32.const 1 i32.shl i32.const 1 i32.add array.get $AnyrefArray return",
                "set" => "local.get $object ref.as_non_null local.get $table ref.as_non_null local.get $a0 call $fs_collection_key local.get $a1
                          call $fs_collection_put drop local.get $this return",
                "add" => "local.get $object ref.as_non_null local.get $table ref.as_non_null local.get $a0 call $fs_collection_key ref.null any
                          call $fs_collection_put drop local.get $this return",
                "has" => "local.get $table ref.as_non_null local.get $a0 local.get $a0 call $fs_collection_hash call $fs_collection_find
                          i32.const 0 i32.ge_s ref.i31 return",
                _ => "local.get $object ref.as_non_null local.get $table ref.as_non_null local.get $a0 call $fs_collection_remove ref.i31 return",
            };
            // "set" checks its callee itself (dispatches_itself): Map.prototype.set
            // with one comparison, as when it was the only built-in, then
            // TypedArray.prototype.set's direct case (fs_typedarray_set_direct).
            let text = if dispatches_itself(intrinsic) {
                format!(
                    "(block $fs_not_map
                       local.get $function struct.get $Function $func i32.const {} i32.ne br_if $fs_not_map
                       {receiver}{operation})
                     local.get $function struct.get $Function $func i32.const {} i32.ne br_if $fs_slow
                     local.get $this local.get $a0 local.get $a1 call $fs_typedarray_set_direct
                     i32.eqz br_if $fs_slow
                     ref.null any return ",
                    emit.codes[0],
                    emit.codes[1]
                )
            } else {
                format!("{receiver}{operation}")
            };
            Body {
                locals: vec![
                    ("$object", T::ref_null("$Object")),
                    ("$inner", T::Anyref),
                    ("$table", T::ref_null("$CollectionTable")),
                    ("$found", T::I32),
                ],
                text,
            }
        }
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

/// Whether the fast path compares the callee's code itself, per built-in,
/// instead of the common check: "set", whose Map.prototype.set case then
/// costs one comparison and TypedArray.prototype.set's comes after it.
fn dispatches_itself(intrinsic: &Intrinsic) -> bool {
    intrinsic.method == "set" && intrinsic.builtins.len() > 1
}

/// The runtime's DataView element code (fs_dataview_code_width) of an
/// accessor's name.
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

/// Give each helper whose built-ins are in the module's code table its fast
/// path. Code indices must be final (after `function_tables::lower`); a unit
/// calls its runtime's helpers.
pub(crate) fn lower(module: &mut WatModule) -> Result<Stats> {
    let mut stats = Stats::default();
    let Some(table) = module.function_tables.get(tarnik_ast::NameText::new("$fs_js_code_table")) else {
        return Ok(stats);
    };
    let entries = table.functions.clone();
    for (predicate, builtin) in [("fs_is_create_callee", "$Object_create"), ("fs_is_define_callee", "$Object_defineProperty")] {
        if module.get_function(predicate).is_some()
            && let Some(code) = entries.iter().position(|entry| entry == builtin) {
            crate::ecmascript::raw(module, predicate, &[("$func", T::Anyref)], Some(T::I32), &[],
                &format!("local.get $func ref.test (ref $Function) i32.eqz if i32.const 0 return end
                    local.get $func ref.cast (ref $Function) struct.get $Function $func i32.const {code} i32.eq"));
        }
    }
    // The latest child proves both absence in the parent and the attributes of
    // the new slot. On this path keep the type tests and epoch check in one
    // Wasm frame. Delegate capacity growth to the shared append.
    if let Some(code) = entries.iter().position(|entry| entry == "$Object_defineProperty")
        && module.get_function("fs_try_define_named_literal").is_some() {
        let params = &[("$func", T::Anyref), ("$target", T::Anyref), ("$name", T::I32),
            ("$value", T::Anyref), ("$flags", T::I32)];
        let guard = format!("block $miss
                (block $function (result (ref $Function))
                    local.get $func br_on_cast $function anyref (ref $Function) drop br $miss)
                struct.get $Function $func i32.const {code} i32.ne br_if $miss
                (block $ordinary (result (ref $Object))
                    local.get $target br_on_cast $ordinary anyref (ref $Object) drop br $miss)
                local.tee $o struct.get $Object $value ref.is_null i32.eqz br_if $miss
                local.get $o struct.get $Object $identity i32.const 0 i32.lt_s br_if $miss
                local.get $o global.get $global_array_prototype ref.eq br_if $miss
                local.get $o global.get $global_object_prototype ref.eq br_if $miss
                local.get $o struct.get $Object $identity i32.const 536870912 i32.and br_if $miss
                global.get $fs_descriptor_epoch global.get $fs_watch_epoch i32.ne br_if $miss
                global.get $fs_descriptor_epoch i32.const 0 i32.le_s br_if $miss
                global.get $global_object_prototype br_on_null $miss struct.get $Object $identity
                i32.const 536870911 i32.and global.get $fs_descriptor_parent_id i32.ne br_if $miss
                local.get $o struct.get $Object $shape br_on_null $miss
                struct.get $PropertyShape $transition br_on_null $miss local.tee $child
                struct.get $PropertyShape $key local.get $name i32.ne br_if $miss
                local.get $child struct.get $PropertyShape $count i32.const 7 i32.shr_u local.get $flags i32.ne br_if $miss
                local.get $o struct.get $PropertyMap $values local.tee $values array.len
                local.get $o struct.get $PropertyMap $size local.tee $size i32.le_u
                if
                  local.get $o local.get $child local.get $name local.get $value call $fs_compact_append
                else
                  local.get $values local.get $size local.get $value array.set $PropertyValuesArray
                  local.get $o local.get $child struct.set $PropertyMap $shape
                  local.get $o local.get $size i32.const 1 i32.add struct.set $PropertyMap $size
                  local.get $o struct.get $PropertyMap $identity i32.const 1073741824 i32.and if call $fs_watch_bump end
                end");
        let locals = &[("$o", T::r#ref("$Object")), ("$child", T::r#ref("$PropertyShape")),
            ("$size", T::I32), ("$values", T::r#ref("$PropertyValuesArray"))];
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
    for (intrinsic, name, variant) in variants() {
        let codes: Option<Vec<usize>> = intrinsic
            .builtins
            .iter()
            .map(|builtin| entries.iter().position(|entry| entry == builtin))
            .collect();
        let Some(codes) = codes else { continue };
        let emit = Emit { variant, box_number, small_numbers, flat_wide: false, codes: codes.clone() };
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


/// Unit-local primitive string intrinsics expose their guarded numeric path to
/// Cranelift. The callee was read before the arguments, exactly as before;
/// all misses tail-call the original variant with those same evaluated values.
pub(crate) fn localize_strings(module: &mut WatModule, entries: &crate::function_tables::RuntimeEntries) {
    if !crate::native_ops::enabled("STRING") { return; }
    fn visit(list: &mut Vec<W>, looping: bool, used: &mut std::collections::BTreeSet<String>) {
        for w in list {
            if let W::Call(name) = w {
                if looping && ["$fs_intrinsic_charCodeAt_1", "$fs_intrinsic_charAt_1", "$fs_intrinsic_codePointAt_1"].iter()
                    .any(|prefix| name.starts_with(prefix)) {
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
        let emit = Emit { variant, box_number: "struct.new $Number", small_numbers: false, flat_wide: true, codes: codes.clone() };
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
