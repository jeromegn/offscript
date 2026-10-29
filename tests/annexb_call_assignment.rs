use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn sloppy_call_assignment_evaluates_only_the_lhs_before_reference_error() {
    let source = r#"
      var lhsCalled = false;
      var rhsCalled = false;
      var valueOfCalled = false;
      function lhs() {
        lhsCalled = true;
        return { valueOf:function() { valueOfCalled = true; return 1; } };
      }
      function rhs() { rhsCalled = true; return 2; }
      function async(value) { lhsCalled = true; return value; }
      var asyncArrow = async (value = ((x) => x)(3)) => value;
      if (typeof asyncArrow !== 'function') throw new Error('async arrow head was misparsed');
      if (async(6 / 2) !== 3 || async(1) / 2 !== 0.5) throw new Error('async call lexical goal');
      if (async(1) + 2 !== 3 || async(1) < 2 !== true || (async(1) ? 3 : 4) !== 3) {
        throw new Error('async call expression continuation');
      }
      if (async({ value: 5 }).value !== 5 || async([6])[0] !== 6 || async(function() { return 7; })() !== 7) {
        throw new Error('async call postfix continuation');
      }
      if (async({ value: 8 })?.value !== 8) throw new Error('async optional-chain continuation');
      if (async(function(strings) { return strings[0]; })`tagged` !== 'tagged') {
        throw new Error('async tagged-template continuation');
      }
      var chainedUpdateCaught;
      try { async(1)++; } catch (error) { chainedUpdateCaught = error; }
      if (!(chainedUpdateCaught instanceof ReferenceError)) throw new Error('async postfix update target');
      function checkReferenceError(callback, shouldSkipRhs) {
        lhsCalled = false;
        rhsCalled = false;
        valueOfCalled = false;
        var caught;
        try { callback(); } catch (error) { caught = error; }
        if (!(caught instanceof ReferenceError)) throw new Error('expected ReferenceError');
        if (!lhsCalled || rhsCalled !== !shouldSkipRhs || valueOfCalled) {
          throw new Error('wrong evaluation order');
        }
      }
      checkReferenceError(function() { lhs() = rhs(); }, true);
      checkReferenceError(function() { lhs() += rhs(); }, true);
      checkReferenceError(function() { lhs()++; }, true);
      checkReferenceError(function() { ++lhs(); }, true);
      checkReferenceError(function() { async() = rhs(); }, true);
      checkReferenceError(function() { async() += rhs(); }, true);
      checkReferenceError(function() { async()++; }, true);
      checkReferenceError(function() { ++async(); }, true);
      var asyncArgumentCalled = false;
      function asyncArgument() { asyncArgumentCalled = true; return 1; }
      lhsCalled = false;
      rhsCalled = false;
      var asyncCompoundCaught;
      try { async(asyncArgument()) += rhs(); } catch (error) { asyncCompoundCaught = error; }
      if (!(asyncCompoundCaught instanceof ReferenceError) || !lhsCalled || !asyncArgumentCalled || rhsCalled) {
        throw new Error('non-empty async() call target order');
      }
      asyncArgumentCalled = false;
      rhsCalled = false;
      var longCallCaught;
      try { async(1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,asyncArgument()) = rhs(); }
      catch (error) { longCallCaught = error; }
      if (!(longCallCaught instanceof ReferenceError) || !lhsCalled || !asyncArgumentCalled || rhsCalled) {
        throw new Error('long async() call target was misparsed');
      }
      lhsCalled = false;
      asyncArgumentCalled = false;
      rhsCalled = false;
      var templateCallCaught;
      try { async(`v${asyncArgument()}`) = rhs(); } catch (error) { templateCallCaught = error; }
      if (!(templateCallCaught instanceof ReferenceError) || !lhsCalled || !asyncArgumentCalled || rhsCalled) {
        throw new Error('template async() call target was misparsed');
      }
      var longAsyncArrow = async (
        a = ((x) => x)(1), b = ((x) => x)(2), c = ((x) => x)(3), d = ((x) => x)(4),
        e = ((x) => x)(5), f = ((x) => x)(6), g = ((x) => x)(7), h = ((x) => x)(8),
        i = ((x) => x)(9), j = ((x) => x)(10), k = ((x) => x)(11), l = ((x) => x)(12)
      ) => a + l;
      if (typeof longAsyncArrow !== 'function') throw new Error('long async arrow head was misparsed');
      var nestedAsyncArrow = async (value = ((x) => x)((1 + (2 * 3)))) => value;
      if (typeof nestedAsyncArrow !== 'function') throw new Error('nested async arrow head was misparsed');
      var templateAsyncArrow = async (value = `v${1 + 2}`) => value;
      if (typeof templateAsyncArrow !== 'function') throw new Error('template async arrow head was misparsed');
      var sentinel = {};
      lhsCalled = false;
      rhsCalled = false;
      var abruptCaught;
      function abruptLhs() { lhsCalled = true; throw sentinel; }
      try { abruptLhs() += rhs(); } catch (error) { abruptCaught = error; }
      if (abruptCaught !== sentinel || !lhsCalled || rhsCalled) {
        throw new Error('LHS abrupt completion must be preserved');
      }

      lhsCalled = false;
      valueOfCalled = false;
      var forInRhsEvaluated = false;
      var forInCaught;
      function forInRhs() { forInRhsEvaluated = true; return { key:1 }; }
      try { for (lhs() in forInRhs()) {} } catch (error) { forInCaught = error; }
      if (!(forInCaught instanceof ReferenceError) || !forInRhsEvaluated || !lhsCalled || valueOfCalled) {
        throw new Error('for-in call target order');
      }
      lhsCalled = false;
      forInCaught = undefined;
      try { for (async() in forInRhs()) {} } catch (error) { forInCaught = error; }
      if (!(forInCaught instanceof ReferenceError) || !lhsCalled) throw new Error('async for-in target');

      var iteratorSetup = false;
      var nextCalls = 0;
      var returnCalls = 0;
      var closeSentinel = {};
      var iterable = {
        next:function() { nextCalls++; return { value:1, done:false }; },
        return:function() { returnCalls++; throw closeSentinel; },
        [Symbol.iterator]:function() { iteratorSetup = true; return this; }
      };
      var forOfCaught;
      lhsCalled = false;
      valueOfCalled = false;
      try { for (lhs() of iterable) {} } catch (error) { forOfCaught = error; }
      if (!(forOfCaught instanceof ReferenceError) || !iteratorSetup || nextCalls !== 1 ||
          returnCalls !== 1 || !lhsCalled || valueOfCalled) {
        throw new Error('for-of assignment must close while preserving ReferenceError');
      }
      iteratorSetup = false;
      nextCalls = 0;
      returnCalls = 0;
      forOfCaught = undefined;
      lhsCalled = false;
      try { for (async() of iterable) {} } catch (error) { forOfCaught = error; }
      if (!(forOfCaught instanceof ReferenceError) || !iteratorSetup || nextCalls !== 1 ||
          returnCalls !== 1 || !lhsCalled) throw new Error('async for-of target');

      lhsCalled = false;
      var emptyIterable = { [Symbol.iterator]:function() { return { next:function() { return { done:true }; } }; } };
      for (lhs() of emptyIterable) {}
      for (lhs() in {}) {}
      if (lhsCalled) throw new Error('empty loops must not evaluate the call target');
      print('Annex B call assignment ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Annex B call assignment ok\n"
    );
}

#[test]
fn call_assignment_sloppy_operators_and_invalid_forms() {
    for source in [
        "'use strict'; function f() {} f() = 1;",
        "'use strict'; function f() {} f() += 1;",
        "class C { method() { function f() {} f() = 1; } }",
        "function f() {} f() &&= 1;",
        "function f() {} f() ||= 1;",
        "function f() {} f() ??= 1;",
        "'use strict'; function f() {} f()++;",
        "async ()\n=> 1;",
        "async()\n=> 1;",
        "async(...rest,) => 0;",
        "async(await) => 0;",
        "async(a, a) => 0;",
        "'use strict'; async(...eval) => 0;",
        "'use strict'; async(...arguments) => 0;",
        "'use strict'; function f() {} for (f() in {}) {}",
        "'use strict'; function f() {} for (f() of []) {}",
        "function f() {} f?.()++;",
        "function f() {} f?.() = 1;",
    ] {
        assert!(compile_javascript(source).is_err(), "accepted {source}");
    }
}
