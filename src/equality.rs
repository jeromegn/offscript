//! `===` and `!==` (docs/builtin-calls.md).
//!
//! The `wasm!` runtime's `strict_equal` tested the operands' types pairwise
//! in a fixed order (Numbers, Objects, strings, null, Symbols, BigInts,
//! immediates, Functions, Arrays, ...), so comparing an object with `null`
//! or two Arrays took every test: about 280 instructions. Strict equality is
//! identity for everything but Numbers (by value: NaN differs from itself,
//! -0 equals +0), strings (by their units, in either representation) and
//! BigInts (by digits). This WAT replaces the runtime's stub: one reference
//! comparison, then the operand kinds whose values compare.
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

pub(crate) fn install(module: &mut WatModule) {
    if module.get_function("fs_strict_equal_general").is_none() {
        return;
    }
    let mut equal = WatFunction::new("strict_equal");
    equal.add_param("$arg1", &T::Anyref);
    equal.add_param("$arg2", &T::Anyref);
    equal.add_result(T::I31Ref);
    equal.add_local_exact("$left", T::Ref("eq".into(), tarnik_ast::Nullable::True));
    equal.add_local_exact("$text", T::r#ref("$String"));
    equal.add_local_exact("$other_text", T::r#ref("$String"));
    // Not flattened: the text keeps its comments and block types.
    equal.add_instruction(W::Identifier(
        r#"
      ;; Two small integers (docs/small-integers.md): the engine compiles
      ;; these calls to a mask and compare, and a shift.
      local.get $arg1 call $fs_is_small_integer
      if
        local.get $arg2 call $fs_is_small_integer
        if
          local.get $arg1 call $fs_small_integer_value
          local.get $arg2 call $fs_small_integer_value
          i32.eq
          ref.i31
          return
        end
      end
      ;; Objects, the most common operands, by identity.
      local.get $arg1
      ref.test (ref $Object)
      if
        local.get $arg2
        ref.test (ref $Object)
        if
          local.get $arg1 ref.cast (ref $Object)
          local.get $arg2 ref.cast (ref $Object)
          ref.eq
          ref.i31
          return
        end
        i32.const 0
        ref.i31
        return
      end
      local.get $arg1
      ref.test (ref $Number)
      if
        local.get $arg2
        ref.test (ref $Number)
        if
          local.get $arg1 ref.cast (ref $Number) struct.get $Number $value
          local.get $arg2 ref.cast (ref $Number) struct.get $Number $value
          f64.eq
          ref.i31
          return
        end
        i32.const 0
        ref.i31
        return
      end
      block $not_text (result anyref)
        local.get $arg1 br_on_cast_fail $not_text anyref (ref $String)
        local.set $text
        block $not_pair (result anyref)
          local.get $arg2 br_on_cast_fail $not_pair anyref (ref $String)
          local.tee $other_text local.get $text ref.eq
          if
            i32.const 1 ref.i31 return
          end
          local.get $text local.get $other_text call $fs_string_equals ref.i31 return
        end
        drop
        local.get $arg2 ref.test (ref $StaticString)
        if
          local.get $text local.get $arg2 ref.cast (ref $StaticString) call $compare_string_and_static_string ref.i31 return
        end
        i32.const 0 ref.i31 return
      end
      drop
      local.get $arg1
      ref.test (ref $StaticString)
      if
        local.get $arg2
        ref.test (ref $StaticString)
        if
          ;; Literals: one text at one offset, or different lengths, decide.
          local.get $arg1 ref.cast (ref $StaticString) struct.get $StaticString $length
          local.get $arg2 ref.cast (ref $StaticString) struct.get $StaticString $length
          i32.ne
          if
            i32.const 0
            ref.i31
            return
          end
          local.get $arg1 ref.cast (ref $StaticString) struct.get $StaticString $offset
          local.get $arg2 ref.cast (ref $StaticString) struct.get $StaticString $offset
          i32.eq
          if
            i32.const 1
            ref.i31
            return
          end
          local.get $arg1 ref.cast (ref $StaticString) struct.get $StaticString $offset
          local.get $arg2 ref.cast (ref $StaticString) struct.get $StaticString $offset
          local.get $arg1 ref.cast (ref $StaticString) struct.get $StaticString $length
          call $fs_memory_equals
          ref.i31
          return
        end
        local.get $arg2
        ref.test (ref $String)
        if
          local.get $arg2 ref.cast (ref $String)
          local.get $arg1 ref.cast (ref $StaticString)
          call $compare_string_and_static_string
          ref.i31
          return
        end
        i32.const 0
        ref.i31
        return
      end
      ;; BigInts compare by digits.
      local.get $arg1
      ref.test (ref $BigInt)
      if
        local.get $arg1
        local.get $arg2
        return_call $fs_strict_equal_general
      end
      ;; Every other kind by identity: undefined, null and the booleans are
      ;; immediates, so equal values are one reference. A host reference
      ;; outside the eq hierarchy equals nothing, as before.
      block $other (result anyref)
        local.get $arg1
        br_on_cast_fail $other anyref (ref null eq)
        local.set $left
        local.get $arg2
        br_on_cast_fail $other anyref (ref null eq)
        local.get $left
        ref.eq
        ref.i31
        return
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
}

fn replace(module: &mut WatModule, function: WatFunction) {
    match module.get_function_mut(&function.name) {
        Some(stub) => stub.replace(function),
        None => {
            module.add_function(function);
        }
    }
}
