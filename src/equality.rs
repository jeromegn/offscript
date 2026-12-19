//! `===` and `!==`.
//!
//! The portable runtime's `strict_equal` tested the operands' types pairwise
//! in a fixed order (Numbers, Objects, strings, null, Symbols, BigInts,
//! immediates, Functions, Arrays, ...), so comparing an object with `null`
//! or two Arrays took every test: about 280 instructions. Strict equality is
//! identity for everything but Numbers (by value: NaN differs from itself,
//! -0 equals +0), strings (by their units, in either representation) and
//! BigInts (by digits). The shared runtime handles each representation.
//! Linked units also get a smaller local predicate for common cases.
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

// Small integer boxes also compare by value in a portable engine.
// When `$arg1` is a nonzero small integer and `$arg2` is not a small integer,
// strict equality is guaranteed false (only `+0` can equal heap `-0.0`).
const SMALL_INTEGERS: &str = "local.get $arg1 call $fs_is_small_integer
  if
    local.get $arg2 call $fs_is_small_integer
    if
      local.get $arg1 call $fs_small_integer_value
      local.get $arg2 call $fs_small_integer_value
      i32.eq ref.i31 return
    end
    local.get $arg1 call $fs_small_integer_value
    if i32.const 0 ref.i31 return end
  end";

pub(crate) fn install(module: &mut WatModule) {
    if module.get_function("fs_strict_equal_general").is_none() {
        return;
    }
    if let Some(identity) = module.get_function_mut("fs_loose_same_reference") {
        // loose_equal has already compared two Numbers by value, including
        // NaN. Host HTMLDDA hooks still run at the loose_equal entry.
        identity.set_body(vec![W::Identifier(crate::allocator::flat_body(
            "block $other (result anyref)
               local.get $arg1 br_on_cast_fail $other anyref (ref null eq)
               local.get $arg2 br_on_cast_fail $other anyref (ref null eq)
               ref.eq return
             end drop i32.const 0",
        ))]);
    }
    let mut equal = WatFunction::new("strict_equal");
    equal.add_param("$arg1", &T::Anyref);
    equal.add_param("$arg2", &T::Anyref);
    equal.add_result(T::I31Ref);
    equal.add_instruction(W::Identifier(crate::allocator::flat_body(SMALL_INTEGERS)));
    equal.add_local_exact("$same_number", T::F64);
    equal.add_local_exact("$text", T::r#ref("$String"));
    equal.add_local_exact("$other_text", T::r#ref("$String"));
    equal.add_local_exact("$lit1", T::r#ref("$StaticString"));
    equal.add_local_exact("$lit2", T::r#ref("$StaticString"));
    // Not flattened: the text keeps its comments and block types.
    equal.add_instruction(W::Identifier(
        r#"
      ;; Number identity needs a self-comparison because NaN can share a box.
      block $different (result anyref)
        local.get $arg1 br_on_cast_fail $different anyref (ref null eq)
        local.get $arg2 br_on_cast_fail $different anyref (ref null eq)
        ref.eq
        if
          block $non_number (result anyref)
            local.get $arg1 br_on_cast_fail $non_number anyref (ref $Number)
            struct.get $Number $value local.tee $same_number local.get $same_number
            f64.eq ref.i31 return
          end
          drop i32.const 1 ref.i31 return
        end
        ref.null any
      end
      drop
      ;; Distinct references: undefined (null) and i31 immediates (null/booleans)
      ;; never strictly equal any different reference.
      local.get $arg1 ref.test i31ref if i32.const 0 ref.i31 return end
      local.get $arg2 ref.test i31ref if i32.const 0 ref.i31 return end
      block $mismatch (result anyref)
        block $not_object (result anyref)
          local.get $arg1 br_on_cast_fail $not_object anyref (ref $Object)
          drop i32.const 0 ref.i31 return
        end
        drop
        block $not_number (result anyref)
          local.get $arg1 br_on_cast_fail $not_number anyref (ref $Number)
          struct.get $Number $value
          local.get $arg2 br_on_cast_fail $mismatch anyref (ref $Number)
          struct.get $Number $value f64.eq ref.i31 return
        end
        drop
      block $not_text (result anyref)
        local.get $arg1 br_on_cast_fail $not_text anyref (ref $String)
        local.set $text
        block $not_pair (result anyref)
          local.get $arg2 br_on_cast_fail $not_pair anyref (ref $String)
          local.set $other_text
          local.get $text local.get $other_text call $fs_string_equals ref.i31 return
        end
        drop
        block $not_rhs_static (result anyref)
          local.get $arg2 br_on_cast_fail $not_rhs_static anyref (ref $StaticString)
          local.set $lit2
          local.get $text local.get $lit2 call $compare_string_and_static_string ref.i31 return
        end
        drop
        i32.const 0 ref.i31 return
      end
      drop
      block $not_static (result anyref)
        local.get $arg1 br_on_cast_fail $not_static anyref (ref $StaticString)
        local.set $lit1
        block $not_static2 (result anyref)
          local.get $arg2 br_on_cast_fail $not_static2 anyref (ref $StaticString)
          local.set $lit2
          ;; Literals: one text at one offset, or different lengths, decide.
          local.get $lit1 struct.get $StaticString $length
          local.get $lit2 struct.get $StaticString $length
          i32.ne
          if
            i32.const 0
            ref.i31
            return
          end
          local.get $lit1 struct.get $StaticString $offset
          local.get $lit2 struct.get $StaticString $offset
          i32.eq
          if
            i32.const 1
            ref.i31
            return
          end
          local.get $lit1 struct.get $StaticString $offset
          local.get $lit2 struct.get $StaticString $offset
          local.get $lit1 struct.get $StaticString $length
          call $fs_memory_equals
          ref.i31
          return
        end
        drop
        block $not_rhs_str (result anyref)
          local.get $arg2 br_on_cast_fail $not_rhs_str anyref (ref $String)
          local.get $lit1
          call $compare_string_and_static_string
          ref.i31
          return
        end
        drop
        i32.const 0
        ref.i31
        return
      end
      drop
      ;; BigInts compare by digits.
      local.get $arg1
      ref.test (ref $BigInt)
      if
        local.get $arg1
        local.get $arg2
        return_call $fs_strict_equal_general
      end
        ref.null any
      end
      drop
      i32.const 0
      ref.i31
"#
        .into(),
    ));
    replace(module, equal);
    let mut not_equal = WatFunction::new("strict_not_equal");
    not_equal.add_param("$arg1", &T::Anyref);
    not_equal.add_param("$arg2", &T::Anyref);
    not_equal.add_result(T::I31Ref);
    not_equal.add_instruction(W::Identifier(crate::allocator::flat_body(
        "local.get $arg1 local.get $arg2 call $strict_equal i31.get_u i32.eqz ref.i31",
    )));
    replace(module, not_equal);
    truthiness(module);
    predicates(module);
    if let Some(loose) = module.get_function_mut("loose_equal") {
        loose.prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(LOOSE_COMMON))]);
    }
}

/// Compact WholeModule predicates matching `unit_predicate`'s fast tag-test
/// order while preserving `fs_ordinary_callable` / `conformance::instrument`
/// (`[[IsHTMLDDA]]` and custom `target.rs` `type_of` hooks).
fn predicates(module: &mut WatModule) {
    if module.get_function("ToBoolean").is_some() {
        crate::ecmascript::raw(
            module,
            "ToBoolean",
            &[("$value", T::Anyref)],
            Some(T::I31Ref),
            &[],
            "local.get $value call $cast_ref_to_i32_bool ref.i31",
        );
    }
    if module.get_function("fs_is_immediate").is_some() {
        crate::ecmascript::raw(
            module,
            "fs_is_immediate",
            &[("$value", T::Anyref), ("$immediate", T::I32)],
            Some(T::I32),
            &[],
            "block $other (result anyref)
               local.get $value br_on_cast_fail $other anyref (ref i31)
               i31.get_u local.get $immediate i32.eq return
             end drop i32.const 0",
        );
    }
    if module.get_function("is_null_or_undefined").is_some() {
        crate::ecmascript::raw(
            module,
            "is_null_or_undefined",
            &[("$arg", T::Anyref)],
            Some(T::I32),
            &[],
            "local.get $arg ref.is_null if i32.const 1 return end
             block $heap (result anyref)
               local.get $arg br_on_cast_fail $heap anyref (ref i31)
               i31.get_u i32.const 2 i32.eq return
             end drop i32.const 0",
        );
    }
    if module.get_function("is_boolean").is_some() {
        crate::ecmascript::raw(
            module,
            "is_boolean",
            &[("$value", T::Anyref)],
            Some(T::I32),
            &[],
            "block $other (result anyref)
               local.get $value br_on_cast_fail $other anyref (ref i31)
               i31.get_u i32.const 2 i32.lt_u return
             end drop i32.const 0",
        );
    }
    if module.get_function("is_string").is_some() {
        crate::ecmascript::raw(
            module,
            "is_string",
            &[("$value", T::Anyref)],
            Some(T::I32),
            &[],
            "local.get $value ref.test (ref $StaticString) if i32.const 1 return end
             local.get $value ref.test (ref $String)",
        );
    }
    if module.get_function("fs_loose_nullish").is_some() {
        crate::ecmascript::raw(
            module,
            "fs_loose_nullish_fn",
            &[("$value", T::r#ref("$Function"))],
            Some(T::I32),
            &[],
            "local.get $value call $fs_ordinary_callable i32.eqz
             if local.get $value i32.const 2 ref.i31 call $loose_equal i31.get_u return end
             i32.const 0",
        );
        crate::ecmascript::raw(
            module,
            "fs_loose_nullish",
            &[("$value", T::Anyref)],
            Some(T::I32),
            &[],
            "local.get $value ref.is_null if i32.const 1 return end
             block $heap (result anyref)
               local.get $value br_on_cast_fail $heap anyref (ref i31)
               i31.get_u i32.const 2 i32.eq return
             end
             block $not_fn (param anyref) (result anyref)
               br_on_cast_fail $not_fn anyref (ref $Function)
               return_call $fs_loose_nullish_fn
             end drop i32.const 0",
        );
    }
    if module.get_function("fs_typeof_is_function").is_some() {
        crate::ecmascript::raw(
            module,
            "fs_typeof_is_function",
            &[("$arg", T::Anyref)],
            Some(T::I32),
            &[],
            "block $other (result anyref)
               local.get $arg br_on_cast_fail $other anyref (ref $Function)
               return_call $fs_ordinary_callable
             end drop i32.const 0",
        );
    }
    if module.get_function("fs_typeof_is_undefined").is_some() {
        crate::ecmascript::raw(
            module,
            "fs_typeof_is_undefined",
            &[("$arg", T::Anyref)],
            Some(T::I32),
            &[],
            "local.get $arg ref.is_null if i32.const 1 return end
             local.get $arg ref.test (ref $Object) if i32.const 0 return end
             block $not_fn (result anyref)
               local.get $arg br_on_cast_fail $not_fn anyref (ref $Function)
               call $fs_ordinary_callable i32.eqz return
             end drop i32.const 0",
        );
    }
    if module.get_function("fs_typeof_is_object").is_some() {
        crate::ecmascript::raw(
            module,
            "fs_typeof_is_object",
            &[("$arg", T::Anyref)],
            Some(T::I32),
            &[],
            "local.get $arg ref.test (ref $Object) if i32.const 1 return end
             local.get $arg ref.is_null if i32.const 0 return end
             block $heap (result anyref)
               local.get $arg br_on_cast_fail $heap anyref (ref i31)
               i31.get_u i32.const 2 i32.eq return
             end drop
             local.get $arg ref.test (ref $Array) if i32.const 1 return end
             local.get $arg ref.test (ref $StaticString) if i32.const 0 return end
             local.get $arg ref.test (ref $String) if i32.const 0 return end
             local.get $arg ref.test (ref $Number) if i32.const 0 return end
             local.get $arg ref.test (ref $Function) if i32.const 0 return end
             local.get $arg call $fs_typeof_kind i32.const 1 i32.eq",
        );
    }
    if module.get_function("fs_typeof_is").is_some() {
        crate::ecmascript::raw(
            module,
            "fs_typeof_is",
            &[("$arg", T::Anyref), ("$kind", T::I32)],
            Some(T::I32),
            &[],
            "local.get $kind i32.const 5 i32.eq if
               block $not_fn5 (result anyref)
                 local.get $arg br_on_cast_fail $not_fn5 anyref (ref $Function)
                 return_call $fs_ordinary_callable
               end drop i32.const 0 return
             end
             local.get $kind i32.const 4 i32.eq if
               local.get $arg ref.test (ref $StaticString) if i32.const 1 return end
               local.get $arg ref.test (ref $String) return
             end
             local.get $kind i32.const 1 i32.eq if
               local.get $arg return_call $fs_typeof_is_object
             end
             local.get $kind i32.eqz if
               local.get $arg return_call $fs_typeof_is_undefined
             end
             local.get $kind i32.const 3 i32.eq if local.get $arg ref.test (ref $Number) return end
             local.get $kind i32.const 2 i32.eq if local.get $arg return_call $is_boolean end
             local.get $kind i32.const 6 i32.eq if local.get $arg ref.test (ref $Symbol) return end
             local.get $kind i32.const 7 i32.eq if local.get $arg ref.test (ref $BigInt) return end
             i32.const 0",
        );
    }
    if module.get_function("fs_typeof_kind").is_some() {
        crate::ecmascript::raw(
            module,
            "fs_typeof_kind",
            &[("$arg", T::Anyref)],
            Some(T::I32),
            &[("$imm", T::I32)],
            "local.get $arg ref.is_null if i32.const 0 return end
             block $heap (result anyref)
               local.get $arg br_on_cast_fail $heap anyref (ref i31)
               i31.get_u local.tee $imm i32.const 2 i32.lt_u if i32.const 2 return end
               local.get $imm i32.const 2 i32.eq return
             end drop
             local.get $arg ref.test (ref $Object) if i32.const 1 return end
             local.get $arg ref.test (ref $StaticString) if i32.const 4 return end
             local.get $arg ref.test (ref $String) if i32.const 4 return end
             local.get $arg ref.test (ref $Number) if i32.const 3 return end
             local.get $arg ref.test (ref $Array) if i32.const 1 return end
             local.get $arg ref.test (ref $Function) if i32.const 5 return end
             local.get $arg ref.test (ref $Symbol) if i32.const 6 return end
             local.get $arg ref.test (ref $BigInt) if i32.const 7 return end
             local.get $arg ref.test (ref $Promise) if i32.const 1 return end
             local.get $arg ref.test (ref $ArgumentsObject) if i32.const 1 return end
             local.get $arg ref.test (ref $Generator) if i32.const 1 return end
             local.get $arg ref.test (ref $AsyncGenerator) if i32.const 1 return end
             local.get $arg ref.test (ref $GlobalThis) if i32.const 1 return end
             i32.const 0",
        );
    }
    if module.get_function("fs_loose_equal_literal").is_some() {
        crate::ecmascript::raw(
            module,
            "fs_loose_equal_literal",
            &[("$value", T::Anyref), ("$offset", T::I32), ("$length", T::I32)],
            Some(T::I32),
            &[("$lit", T::ref_null("$StaticString"))],
            "block $not_static (result anyref)
               local.get $value br_on_cast_fail $not_static anyref (ref $StaticString)
               local.tee $lit struct.get $StaticString $length local.get $length i32.ne
               if i32.const 0 return end
               local.get $lit ref.as_non_null struct.get $StaticString $offset local.get $offset i32.eq
               local.get $length i32.eqz i32.or
               if i32.const 1 return end
               local.get $lit ref.as_non_null struct.get $StaticString $offset local.get $offset local.get $length
               return_call $fs_memory_equals
             end drop
             block $not_str (result anyref)
               local.get $value br_on_cast_fail $not_str anyref (ref $String)
               local.get $offset local.get $length return_call $fs_equal_literal
             end drop
             local.get $value ref.is_null if i32.const 0 return end
             local.get $value ref.test (ref i31) if i32.const 0 return end
             local.get $value ref.test (ref $Number) if i32.const 0 return end
             local.get $value ref.test (ref $Symbol) if i32.const 0 return end
             local.get $value ref.test (ref $BigInt) if i32.const 0 return end
             local.get $value local.get $offset local.get $length call $new_static_string
             call $loose_equal i31.get_u",
        );
    }
}

/// Truthiness for branches and `!`. The portable body tests immediates,
/// Numbers, both string forms and BigInts before it reaches an Object, the
/// commonest operand of `if (object)` and `!object`; `logical_not` boxed a
/// Boolean (`ToBoolean`) and tested it again. The same results, Objects
/// right after the immediates. A Function, an HTMLDDA one included, is
/// truthy here as in the portable body: hosts that make one falsy prepend
/// their test to `cast_ref_to_i32_bool` (conformance::instrument), which
/// `logical_not` calls.
fn truthiness(module: &mut WatModule) {
    if module.get_function("cast_ref_to_i32_bool").is_none() {
        return;
    }
    let arg = &[("$arg", T::Anyref)];
    crate::ecmascript::raw(module, "cast_ref_to_i32_bool", arg, Some(T::I32), &[],
        "local.get $arg ref.is_null if i32.const 0 return end
         block $heap (result anyref)
             local.get $arg br_on_cast_fail $heap anyref (ref i31)
             i31.get_u i32.const -3 i32.and i32.const 0 i32.ne return
         end drop
         local.get $arg call $fs_is_small_integer
         if local.get $arg call $fs_small_integer_value i32.const 0 i32.ne return end
         local.get $arg ref.test (ref $Object) if i32.const 1 return end
         local.get $arg ref.test (ref $Array) if i32.const 1 return end
         local.get $arg ref.test (ref $Function) if i32.const 1 return end
         block $not_number (result anyref)
             local.get $arg br_on_cast_fail $not_number anyref (ref $Number)
             struct.get $Number $value f64.abs f64.const 0 f64.gt return
         end drop
         block $not_text (result anyref)
             local.get $arg br_on_cast_fail $not_text anyref (ref $String)
             struct.get $String $length i32.const 0 i32.ne return
         end drop
         block $not_literal (result anyref)
             local.get $arg br_on_cast_fail $not_literal anyref (ref $StaticString)
             struct.get $StaticString $length i32.const 0 i32.ne return
         end drop
         block $other (result anyref)
             local.get $arg br_on_cast_fail $other anyref (ref $BigInt)
             struct.get $BigInt $digits array.len i32.const 0 i32.ne return
         end drop i32.const 1");
    crate::ecmascript::raw(module, "logical_not", arg, Some(T::I31Ref), &[],
        "local.get $arg call $cast_ref_to_i32_bool i32.eqz ref.i31");
}

/// The common `==` operands, ahead of the portable body (whose small
/// integer test calls two functions per operand before anything else):
/// `undefined` or `null` against anything but a Function (an HTMLDDA
/// object, whose host hooks run at the entry, before this, and in the
/// portable body), the same non-Number reference, two Numbers, two
/// ordinary Objects and two strings. Everything else continues to the
/// portable body.
const LOOSE_COMMON: &str = "block $general
     local.get $arg1 ref.is_null
     if
       local.get $arg2 ref.is_null if i32.const 1 ref.i31 return end
       local.get $arg2 ref.test (ref i31)
       if local.get $arg2 ref.cast (ref i31) i31.get_u i32.const 2 i32.eq ref.i31 return end
       local.get $arg2 ref.test (ref $Function) br_if $general
       i32.const 0 ref.i31 return
     end
     local.get $arg2 ref.is_null
     if
       local.get $arg1 ref.test (ref i31)
       if local.get $arg1 ref.cast (ref i31) i31.get_u i32.const 2 i32.eq ref.i31 return end
       local.get $arg1 ref.test (ref $Function) br_if $general
       i32.const 0 ref.i31 return
     end
     local.get $arg1 ref.test (ref i31)
     if
       local.get $arg1 ref.cast (ref i31) i31.get_u i32.const 2 i32.eq
       if
         local.get $arg2 ref.test (ref i31)
         if local.get $arg2 ref.cast (ref i31) i31.get_u i32.const 2 i32.eq ref.i31 return end
         local.get $arg2 ref.test (ref $Function) br_if $general
         i32.const 0 ref.i31 return
       end
     end
     local.get $arg2 ref.test (ref i31)
     if
       local.get $arg2 ref.cast (ref i31) i31.get_u i32.const 2 i32.eq
       if
         local.get $arg1 ref.test (ref $Function) br_if $general
         i32.const 0 ref.i31 return
       end
     end
     block $distinct (result anyref)
       local.get $arg1 br_on_cast_fail $distinct anyref (ref null eq)
       local.get $arg2 br_on_cast_fail $distinct anyref (ref null eq)
       ref.eq
       if local.get $arg1 ref.test (ref $Number) i32.eqz if i32.const 1 ref.i31 return end end
       ref.null any
     end drop
     local.get $arg1 ref.test (ref $Number)
     if
       local.get $arg2 ref.test (ref $Number) i32.eqz br_if $general
       local.get $arg1 ref.cast (ref $Number) struct.get $Number $value
       local.get $arg2 ref.cast (ref $Number) struct.get $Number $value f64.eq ref.i31 return
     end
     local.get $arg1 ref.test (ref $Object)
     if local.get $arg2 ref.test (ref $Object) if i32.const 0 ref.i31 return end br $general end
     local.get $arg1 ref.test (ref $String) local.get $arg1 ref.test (ref $StaticString) i32.or
     if
       local.get $arg2 ref.test (ref $String) local.get $arg2 ref.test (ref $StaticString) i32.or
       if local.get $arg1 local.get $arg2 return_call $strict_equal end
     end
   end";

/// The unit and interpreter have already settled nonnumeric identity and
/// distinct ordinary Objects. A second general classification on a string
/// miss would repeat all those tests before comparing any code units.
pub(crate) fn install_linked(module: &mut WatModule) {
    crate::ecmascript::raw(module, "fs_equal_remaining",
        &[("$a", T::Anyref), ("$b", T::Anyref)], Some(T::I31Ref),
        &[("$text", T::r#ref("$String")), ("$literal", T::r#ref("$StaticString"))],
        "block $mismatch (result anyref)
           block $not_dynamic (result anyref)
             local.get $a br_on_cast_fail $not_dynamic anyref (ref $String) local.set $text
             block $not_pair (result anyref)
               local.get $text local.get $b br_on_cast_fail $not_pair anyref (ref $String)
               call $fs_string_equals ref.i31 return
             end
             br_on_cast_fail $mismatch anyref (ref $StaticString) local.set $literal
             local.get $text local.get $literal call $compare_string_and_static_string ref.i31 return
           end
           block $not_static (param anyref) (result anyref)
             br_on_cast_fail $not_static anyref (ref $StaticString) local.set $literal
             local.get $b local.get $literal struct.get $StaticString $offset
             local.get $literal struct.get $StaticString $length call $fs_equal_literal ref.i31 return
           end
           block $not_number (param anyref) (result anyref)
             br_on_cast_fail $not_number anyref (ref $Number)
             struct.get $Number $value
             local.get $b br_on_cast_fail $mismatch anyref (ref $Number)
             struct.get $Number $value f64.eq ref.i31 return
           end
           ref.test (ref $BigInt)
           if
             local.get $a local.get $b return_call $fs_strict_equal_general
           end
           ref.null any
         end drop i32.const 0 ref.i31");
    let arg = &[("$arg", T::Anyref)];
    crate::ecmascript::raw(module, "fs_bool_remaining", &[("$value", T::Anyref)], Some(T::I32), &[],
        "block $other (result anyref)
             local.get $value br_on_cast_fail $other anyref (ref $BigInt)
             struct.get $BigInt $digits array.len i32.const 0 i32.ne return
         end drop i32.const 1");
    crate::ecmascript::raw(module, "cast_ref_to_i32_bool", arg, Some(T::I32), &[],
        "local.get $arg ref.is_null if i32.const 0 return end
         block $heap (result anyref)
             local.get $arg br_on_cast_fail $heap anyref (ref i31)
             i31.get_u i32.const -3 i32.and i32.const 0 i32.ne return
         end drop
         local.get $arg call $fs_is_small_integer
         if local.get $arg call $fs_small_integer_value i32.const 0 i32.ne return end
         local.get $arg ref.test (ref $Object) if i32.const 1 return end
         local.get $arg ref.test (ref $Array) if i32.const 1 return end
         local.get $arg ref.test (ref $Function) if i32.const 1 return end
         block $not_number (result anyref)
             local.get $arg br_on_cast_fail $not_number anyref (ref $Number)
             struct.get $Number $value f64.abs f64.const 0 f64.gt return
         end drop
         block $not_text (result anyref)
             local.get $arg br_on_cast_fail $not_text anyref (ref $String)
             struct.get $String $length i32.const 0 i32.ne return
         end drop
         block $not_literal (result anyref)
             local.get $arg br_on_cast_fail $not_literal anyref (ref $StaticString)
             struct.get $StaticString $length i32.const 0 i32.ne return
         end drop
         block $other (result anyref)
             local.get $arg br_on_cast_fail $other anyref (ref $BigInt)
             struct.get $BigInt $digits array.len i32.const 0 i32.ne return
         end drop i32.const 1");
    crate::ecmascript::raw(module, "logical_not", arg, Some(T::I31Ref), &[],
        "local.get $arg call $cast_ref_to_i32_bool i32.eqz ref.i31");
}

const LOCAL_EQUAL: &str = "local.get $a call $fs_is_small_integer
             if local.get $b call $fs_is_small_integer
                if local.get $a call $fs_small_integer_value local.get $b call $fs_small_integer_value
                   i32.eq ref.i31 return end
                local.get $a call $fs_small_integer_value
                if i32.const 0 ref.i31 return end
             end
             block $general (result anyref)
               local.get $a br_on_cast_fail $general anyref (ref null eq)
               local.get $b br_on_cast_fail $general anyref (ref null eq)
               ref.eq
               if
                 block $non_number (result anyref)
                   local.get $a br_on_cast_fail $non_number anyref (ref $Number)
                   struct.get $Number $value local.tee $n local.get $n f64.eq ref.i31 return
                 end
                 drop i32.const 1 ref.i31 return
               end
               local.get $a ref.test i31ref if i32.const 0 ref.i31 return end
               local.get $b ref.test i31ref if i32.const 0 ref.i31 return end
               local.get $a ref.test (ref $Object) if i32.const 0 ref.i31 return end
               local.get $b ref.test (ref $Object) if i32.const 0 ref.i31 return end
               ref.null any
             end drop local.get $a local.get $b return_call $fs_equal_remaining";

/// Number and Boolean operands compare numerically under loose equality.
/// A miss leaves the original operands for the runtime's coercion and host hooks.
fn loose_numeric_arm(operand: &str) -> String {
    format!("block ${operand}_value (result f64)
        block ${operand}_not_number (result anyref)
          local.get ${operand} br_on_cast_fail ${operand}_not_number anyref (ref $Number)
          struct.get $Number $value br ${operand}_value
        end
        block ${operand}_not_boolean (param anyref) (result anyref)
          br_on_cast_fail ${operand}_not_boolean anyref (ref i31)
          i31.get_u local.tee $boolean
          i32.const 1 i32.gt_u br_if $general
          local.get $boolean f64.convert_i32_u br ${operand}_value
        end
        drop br $general
      end")
}

/// The runtime's general predicates are imported calls in a linked script.
/// Keep the common cases local to units that call them. The cold arms still
/// use the runtime's complete operations, including host-specific typeof.
pub(crate) fn unit_predicate(name: &str) -> Option<WatFunction> {
    let binary = &[("$a", T::Anyref), ("$b", T::Anyref)][..];
    let unary = &[("$value", T::Anyref)][..];
    let (params, result, locals, body): (&[(&str, T)], T, &[(&str, T)], &str) = match name {
        "strict_not_equal" => {
            let mut f = WatFunction::new(name);
            for (param, ty) in binary { f.add_param(*param, ty); }
            f.add_result(T::I31Ref);
            // A structured call lets localize select the same local equality body.
            f.add_instructions(vec![
                W::local_get("$a"), W::local_get("$b"), W::call("$strict_equal"),
                W::I31GetU, W::I32Eqz, W::ref_i31(),
            ]);
            return Some(f);
        }
        "strict_equal" => (binary, T::I31Ref, &[("$n", T::F64)], LOCAL_EQUAL),
        "loose_equal" => {
            let mut f = WatFunction::new(name);
            f.add_param("$arg1", &T::Anyref);
            f.add_param("$arg2", &T::Anyref);
            f.add_result(T::I31Ref);
            f.add_local_exact("$boolean", T::I32);
            f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
                "block $general
                   {} {}
                   f64.eq ref.i31 return
                 end
                 local.get $arg1 local.get $arg2 return_call $loose_equal",
                loose_numeric_arm("arg1"),
                loose_numeric_arm("arg2"),
            ))));
            return Some(f);
        }
        "ToBoolean" | "logical_not" => {
            let mut f = WatFunction::new(name);
            f.add_param("$value", &T::Anyref);
            f.add_result(T::I31Ref);
            f.add_instructions(vec![W::local_get("$value"), W::call("$cast_ref_to_i32_bool")]);
            if name == "logical_not" { f.add_instruction(W::I32Eqz); }
            f.add_instruction(W::ref_i31());
            return Some(f);
        }
        // Immediates (`true`, `false`, `null`, small ints) skip all five heap
        // header comparisons when checked right after `undefined` (`null`).
        "cast_ref_to_i32_bool" => (unary, T::I32, &[],
            "local.get $value ref.is_null if i32.const 0 return end
             block $heap (result anyref)
               local.get $value br_on_cast_fail $heap anyref (ref i31)
               i31.get_u i32.const -3 i32.and i32.const 0 i32.ne return
             end drop
             local.get $value call $fs_is_small_integer
             if local.get $value call $fs_small_integer_value i32.const 0 i32.ne return end
             local.get $value ref.test (ref $Object) if i32.const 1 return end
             block $not_number (result anyref)
               local.get $value br_on_cast_fail $not_number anyref (ref $Number)
               struct.get $Number $value f64.abs f64.const 0 f64.gt return
             end drop
             local.get $value ref.test (ref $Array) if i32.const 1 return end
             block $not_function (result anyref)
               local.get $value br_on_cast_fail $not_function anyref (ref $Function)
               struct.get $Function $builtin i32.const 536870912 i32.and
               if local.get $value return_call $cast_ref_to_i32_bool end
               i32.const 1 return
             end drop
             block $not_text (result anyref)
               local.get $value br_on_cast_fail $not_text anyref (ref $String)
               struct.get $String $length i32.const 0 i32.ne return
             end
             block $not_literal (param anyref) (result anyref)
               br_on_cast_fail $not_literal anyref (ref $StaticString)
               struct.get $StaticString $length i32.const 0 i32.ne return
             end drop
             local.get $value return_call $fs_bool_remaining"),
        "fs_is_immediate" => (&[("$value", T::Anyref), ("$immediate", T::I32)][..], T::I32, &[],
            "block $other (result anyref)
               local.get $value br_on_cast_fail $other anyref (ref i31)
               i31.get_u local.get $immediate i32.eq return
             end drop i32.const 0"),
        "fs_loose_nullish" => (unary, T::I32, &[],
            "local.get $value ref.is_null if i32.const 1 return end
             block $heap (result anyref)
               local.get $value br_on_cast_fail $heap anyref (ref i31)
               i31.get_u i32.const 2 i32.eq return
             end ref.test (ref $Function)
             if local.get $value return_call $fs_loose_nullish end i32.const 0"),
        "is_null_or_undefined" => (unary, T::I32, &[],
            "local.get $value ref.is_null if i32.const 1 return end
             block $heap (result anyref)
               local.get $value br_on_cast_fail $heap anyref (ref i31)
               i31.get_u i32.const 2 i32.eq return
             end drop i32.const 0"),
        "fs_typeof_is" => (&[("$value", T::Anyref), ("$kind", T::I32)][..], T::I32, &[],
            "local.get $kind i32.const 5 i32.eq if
               block $other (result anyref)
                 local.get $value br_on_cast_fail $other anyref (ref $Function)
                 struct.get $Function $builtin i32.const 536870912 i32.and i32.eqz if i32.const 1 return end
                 local.get $value local.get $kind return_call $fs_typeof_is
               end drop i32.const 0 return
             end
             local.get $value ref.test (ref $Object) if local.get $kind i32.const 1 i32.eq return end
             local.get $value ref.is_null if local.get $kind i32.eqz return end
             local.get $value local.get $kind return_call $fs_typeof_is"),
        "fs_typeof_is_function" => (unary, T::I32, &[],
            "block $other (result anyref)
               local.get $value br_on_cast_fail $other anyref (ref $Function)
               struct.get $Function $builtin i32.const 536870912 i32.and i32.eqz if i32.const 1 return end
               local.get $value return_call $fs_typeof_is_function
             end drop i32.const 0"),
        "fs_typeof_is_object" => (unary, T::I32, &[],
            "local.get $value ref.test (ref $Object) if i32.const 1 return end
             local.get $value ref.is_null if i32.const 0 return end
             local.get $value ref.test (ref $Array) if i32.const 1 return end
             local.get $value return_call $fs_typeof_is_object"),
        "fs_typeof_is_undefined" => (unary, T::I32, &[],
            "local.get $value ref.is_null if i32.const 1 return end
             local.get $value ref.test (ref $Object) if i32.const 0 return end
             local.get $value return_call $fs_typeof_is_undefined"),
        "is_boolean" => (unary, T::I32, &[],
            "block $other (result anyref)
               local.get $value br_on_cast_fail $other anyref (ref i31)
               i31.get_u i32.const 2 i32.lt_u return
             end drop i32.const 0"),
        "fs_loose_equal_literal" => {
            // Strings compare units with the unit's own fs_equal_literal (a
            // structured call, so localize renames it); other primitives are
            // never equal; objects take the runtime's general comparison.
            let mut f = WatFunction::new(name);
            f.add_param("$value", &T::Anyref);
            f.add_param("$offset", &T::I32);
            f.add_param("$length", &T::I32);
            f.add_result(T::I32);
            let get = || W::local_get("$value");
            let test = |ty: &str| W::ref_test(T::r#ref(ty));
            f.add_instructions(vec![
                get(), test("$String"), get(), test("$StaticString"), W::I32Or,
                W::r#if(vec![get(), W::local_get("$offset"), W::local_get("$length"),
                    W::call("$fs_equal_literal"), W::Return], None),
                get(), W::ref_test(T::NullRef), get(), test("i31"), W::I32Or, get(), test("$Number"), W::I32Or,
                W::r#if(vec![W::i32_const(0), W::Return], None),
                get(), W::local_get("$offset"), W::local_get("$length"),
                W::ReturnCall("$fs_loose_equal_literal".into()),
            ]);
            return Some(f);
        }
        "is_string" => (unary, T::I32, &[],
            "local.get $value ref.test (ref $String) if i32.const 1 return end
             local.get $value ref.test (ref $StaticString)"),
        _ => return None,
    };
    let mut f = WatFunction::new(name);
    for (param, ty) in params { f.add_param(*param, ty); }
    f.add_result(result);
    for (local, ty) in locals { f.add_local_exact(*local, ty.clone()); }
    f.add_instruction(W::Identifier(crate::allocator::flat_body(body)));
    Some(f)
}

/// Specialize canonical comparison results consumed immediately by a branch.
/// Reuse the local numeric helper's entire operand validation and slow path.
pub(crate) fn branch_helper(module: &tarnik_ast::WatModule, original: &str) -> Option<WatFunction> {
    let bare = original.strip_prefix('$')?;
    let mut helper = if bare == "fs_local_strict_equal" {
        let mut f = WatFunction::new("");
        f.add_param("$a", &T::Anyref);
        f.add_param("$b", &T::Anyref);
        f.add_local_exact("$n", T::F64);
        f.add_instruction(W::Identifier(crate::allocator::flat_body(&LOCAL_EQUAL
            .replace("ref.i31 return", "return")
            .replace("return_call $fs_equal_remaining", "call $fs_equal_remaining i31.get_u"))));
        f
    } else if bare == "strict_equal" {
        let mut f = WatFunction::new("");
        f.add_param("$a", &T::Anyref);
        f.add_param("$b", &T::Anyref);
        f.add_local_exact("$n", T::F64);
        f.add_instruction(W::Identifier(crate::allocator::flat_body(&LOCAL_EQUAL
            .replace("ref.i31 return", "return")
            .replace("return_call $fs_equal_remaining", "call $strict_equal i31.get_u"))));
        f
    } else if bare.starts_with("fs_local_fs_pair_") || bare.starts_with("fs_local_fs_unboxed_") {
        let original = module.get_function(bare)?;
        if original.results != [T::I31Ref] { return None; }
        let mut f = original.clone();
        let mut body = tarnik_ast::deep_clone_instructions(&original.body.borrow());
        fn raw_returns(list: &mut Vec<W>) {
            let mut out = Vec::with_capacity(list.len());
            for w in std::mem::take(list) {
                crate::late_cleanup::for_each_list(&w, raw_returns);
                if let W::ReturnCall(target) = w {
                    out.extend([W::call(target), W::I31GetU, W::Return]);
                    continue;
                }
                if matches!(w, W::Return) {
                    if matches!(out.last(), Some(W::RefI31)) { out.pop(); }
                    else { out.push(W::I31GetU); }
                }
                out.push(w);
            }
            *list = out;
        }
        raw_returns(&mut body);
        f.set_body(body);
        f
    } else {
        let (op, iop) = match bare {
            "less_than" => ("lt", "lt_s"),
            "less_than_or_equal" => ("le", "le_s"),
            "greater_than" => ("gt", "gt_s"),
            "greater_than_or_equal" => ("ge", "ge_s"),
            _ => return None,
        };
        let mut f = WatFunction::new("");
        f.add_param("$a", &T::Anyref);
        f.add_param("$b", &T::Anyref);
        f.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "local.get $a call $fs_is_small_integer
             if
               local.get $b call $fs_is_small_integer
               if local.get $a call $fs_small_integer_value local.get $b call $fs_small_integer_value i32.{iop} return end
             end
             block $slow
               block $a_number (result (ref $Number))
                 local.get $a br_on_cast $a_number anyref (ref $Number) drop br $slow
               end struct.get $Number $value
               block $b_number (result (ref $Number))
                 local.get $b br_on_cast $b_number anyref (ref $Number) drop br $slow
               end struct.get $Number $value f64.{op} return
             end local.get $a local.get $b call {original} i31.get_u"))));
        f
    };
    helper.name = format!("fs_branch_{bare}").into();
    helper.results = vec![T::I32];
    Some(helper)
}

fn replace(module: &mut WatModule, function: WatFunction) {
    match module.get_function_mut(&function.name) {
        Some(stub) => stub.replace(function),
        None => {
            module.add_function(function);
        }
    }
}
