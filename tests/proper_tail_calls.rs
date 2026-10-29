use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn strict_named_function_expression_self_tail_calls_use_constant_stack() {
    let source = r#"
      'use strict';
      function check(value, message) { if (!value) throw new Error(message); }
      var callCount = 0;
      (function f(n) {
        if (n === 0) { callCount += 1; return; }
        return (f(n - 1));
      })(100000);
      check(callCount === 1, 'parenthesized self tail call reaches its base case');

      callCount = 0;
      (function g(n) {
        if (n === 0) { callCount += 1; return; }
        test262: return g(n - 1);
      })(100000);
      check(callCount === 1, 'labeled return self tail call reaches its base case');
      print('strict self tail calls ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "strict self tail calls ok\n"
    );
}

#[test]
fn self_tail_calls_preserve_argument_evaluation_and_strict_receiver() {
    let source = r#"
      'use strict';
      function check(value, message) { if (!value) throw new Error(message); }
      var trace = [], savedArguments = [];
      var result = (function f(n) {
        savedArguments.push(arguments);
        if (n === 0) return this === undefined;
        trace.push('body-' + n);
        return (f((trace.push('arg-' + n), n - 1)));
      })(3);
      check(result === true, 'identifier self calls keep undefined this');
      check(trace.join(',') === 'body-3,arg-3,body-2,arg-2,body-1,arg-1', 'arguments evaluate once from left to right');
      check(savedArguments.length === 4 && savedArguments[0][0] === 3 &&
        savedArguments[1][0] === 2 && savedArguments[2][0] === 1 &&
        savedArguments[3][0] === 0, 'each tail call receives its own arguments');
      print('self tail call arguments ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "self tail call arguments ok\n"
    );
}

#[test]
fn self_tail_position_flows_through_value_selecting_expressions() {
    let source = r#"
      'use strict';
      function check(value, message) { if (!value) throw new Error(message); }
      function unselected() { throw new Error('unselected expression branch ran'); }

      var conditionalResult = (function conditional(n) {
        if (n === 0) return 'conditional-base';
        return n > 0 ? conditional(n - 1) : unselected();
      })(100000);
      check(conditionalResult === 'conditional-base', 'conditional branch is tail-called');

      var commaSteps = 0;
      var commaResult = (function comma(n) {
        if (n === 0) return 'comma-base';
        return (commaSteps += 1, comma(n - 1));
      })(100000);
      check(commaResult === 'comma-base' && commaSteps === 100000,
        'comma evaluates its left side once before tail-calling its right side');

      var andResult = (function and(n) {
        if (n === 0) return 'and-base';
        return n > 0 && and(n - 1);
      })(100000);
      check(andResult === 'and-base', 'logical and tail-calls only its selected right side');

      var orResult = (function or(n) {
        if (n === 0) return 'or-base';
        return n < 0 || or(n - 1);
      })(100000);
      check(orResult === 'or-base', 'logical or tail-calls only its selected right side');

      var nullishResult = (function nullish(n) {
        if (n === 0) return 'nullish-base';
        return null ?? nullish(n - 1);
      })(100000);
      check(nullishResult === 'nullish-base', 'nullish coalescing tail-calls its selected right side');

      check((function () { return true ? 17 : unselected(); })() === 17,
        'unselected conditional branch is not evaluated');
      check((function () { return false && unselected(); })() === false,
        'logical and returns the exact short-circuit value');
      check((function () { return true || unselected(); })() === true,
        'logical or returns the exact short-circuit value');
      check((function () { return 0 ?? unselected(); })() === 0,
        'nullish coalescing returns the exact non-nullish value');

      var shortCircuit = function shortCircuit(n) {
        'use strict';
        if (n === 0) return false && unselected();
        if (n === 1) return true || unselected();
        if (n === 2) return 0 ?? unselected();
        return shortCircuit(n - 1);
      };
      check(shortCircuit(0) === false, 'ordinary return keeps logical and short-circuit values');
      check(shortCircuit(1) === true, 'ordinary return keeps logical or short-circuit values');
      check(shortCircuit(2) === 0, 'ordinary return keeps nullish short-circuit values');
      check(shortCircuit(3) === 0, 'tail call still reaches ordinary short-circuit returns');

      var shadowed = (function shadow(n) {
        'use strict';
        if (n === 0) return 0;
        if (n === 1) {
          let shadow = function () { return 29; };
          return true ? shadow() : unselected();
        }
        return n > 1 ? shadow(n - 1) : unselected();
      })(2);
      check(shadowed === 29, 'strict lexical shadowing keeps the inner binding');
      print('tail position expressions ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "tail position expressions ok\n"
    );
}

#[test]
fn self_tail_calls_keep_exception_and_cleanup_boundaries() {
    let source = r#"
      'use strict';
      function check(value, message) { if (!value) throw new Error(message); }

      var catches = 0;
      var caught;
      try {
        (function f(n) {
          try {
            if (n === 0) throw 'base';
            return f(n - 1);
          } catch (error) {
            catches += 1;
            throw error;
          }
        })(5);
      } catch (error) {
        caught = error;
      }
      check(caught === 'base' && catches === 6, 'active catches handle every recursive throw');

      var finallyTrace = [];
      (function g(n) {
        try {
          if (n === 0) return 0;
          return g(n - 1);
        } finally {
          finallyTrace.push(n);
        }
      })(4);
      check(finallyTrace.join(',') === '0,1,2,3,4', 'finally runs while recursive callers unwind');

      var disposeTrace = [];
      (function h(n) {
        if (n === 0) return 0;
        {
          using resource = { [Symbol.dispose]: function () { disposeTrace.push(n); } };
          return h(n - 1);
        }
      })(3);
      check(disposeTrace.join(',') === '1,2,3', 'using resources dispose after recursive calls return');

      var closeCount = 0;
      var iterable = {
        [Symbol.iterator]: function () {
          return {
            next: function () { return { value: 1, done: false }; },
            return: function () { closeCount += 1; return {}; }
          };
        }
      };
      (function iter(n) {
        for (var value of iterable) {
          if (n === 0) return 0;
          return iter(n - 1);
        }
      })(2);
      check(closeCount === 3, 'for-of iterator close runs before each recursive return');

      var marker = {};
      function outer() {
        try {
          return (function leaf(n) {
            if (n === 0) throw marker;
            return (leaf(n - 1));
          })(1000);
        } catch (error) {
          return error === marker;
        }
      }
      check(outer() === true, 'the original call wrapper propagates tail-call exceptions');
      print('self tail call cleanup ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "self tail call cleanup ok\n"
    );
}

#[test]
fn self_tail_calls_in_catch_and_finally_complete_after_their_handlers() {
    let source = r#"
      'use strict';
      function check(value, message) { if (!value) throw new Error(message); }

      var catchCount = 0;
      (function caught(n) {
        if (n === 0) { catchCount++; return; }
        try { throw null; }
        catch (error) { return caught(n - 1); }
      })(100000);
      check(catchCount === 1, 'catch handler tail calls replace the active frame');

      var finallyCount = 0;
      var finallyValue = (function finalized(n) {
        if (n === 0) { finallyCount++; return 'finally-base'; }
        try { return 'overridden'; }
        finally { return finalized(n - 1); }
      })(100000);
      check(finallyValue === 'finally-base' && finallyCount === 1,
        'finally return tail calls override the saved return completion');

      var bothCount = 0;
      (function caughtAndFinalized(n) {
        if (n === 0) { bothCount++; return; }
        try { throw null; }
        catch (error) { }
        finally { return caughtAndFinalized(n - 1); }
      })(100000);
      check(bothCount === 1, 'finally tail calls work after catch and finally selection');

      var marker = {};
      var observed;
      function throwingArgument() { throw marker; }
      var overridesPendingReturn = (function overridesPendingReturn() {
        try { return 'pending'; }
        finally { return overridesPendingReturn(throwingArgument()); }
      });
      try { overridesPendingReturn(); } catch (error) { observed = error; }
      check(observed === marker,
        'an exception while evaluating a finalizer tail call overrides the pending return');

      var order = [];
      function nestedFinalizers(n) {
        try {
          try { order.push('try-' + n); }
          finally { order.push('inner-' + n); }
        } finally { order.push('outer-' + n); }
        if (n === 0) return 23;
        return nestedFinalizers(n - 1);
      }
      check(nestedFinalizers(2) === 23 && order.join(',') ===
        'try-2,inner-2,outer-2,try-1,inner-1,outer-1,try-0,inner-0,outer-0',
        'nested finalizers complete in order around ordinary recursive returns');

      var enclosedFinallyOrder = [];
      var enclosedFinallyValue = (function enclosedFinally(n) {
        try {
          try { }
          finally {
            if (n === 0) return 19;
            return enclosedFinally(n - 1);
          }
        } finally { enclosedFinallyOrder.push(n); }
      })(4);
      check(enclosedFinallyValue === 19 && enclosedFinallyOrder.join(',') === '0,1,2,3,4',
        'an enclosing finalizer runs after a return from an inner finalizer');

      var enclosedCatchCount = 0;
      var enclosedThrow;
      var thrownFromInnerFinally = {};
      try {
        (function enclosedCatch(n) {
          try {
            try {
              if (n === 0) throw thrownFromInnerFinally;
            } finally {
              if (n !== 0) return enclosedCatch(n - 1);
            }
          } catch (error) {
            enclosedCatchCount++;
            throw error;
          }
        })(4);
      } catch (error) { enclosedThrow = error; }
      check(enclosedThrow === thrownFromInnerFinally && enclosedCatchCount === 5,
        'an enclosing catch observes throws after inner finalizers run');

      var catchFinalizerCount = 0;
      var blockedError;
      try {
        (function blockedByOuterCatch(n) {
          try {
            try { throw null; }
            catch (error) {
              if (n === 0) throw marker;
              return blockedByOuterCatch(n - 1);
            }
          } catch (error) {
            catchFinalizerCount++;
            throw error;
          }
        })(2);
      } catch (error) { blockedError = error; }
      check(blockedError === marker && catchFinalizerCount === 3,
        'an enclosing catch still observes throws from nested catch returns');
      print('catch and finally tail calls ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "catch and finally tail calls ok\n"
    );
}

#[test]
fn self_tail_call_optimization_rejects_shadowing_and_non_strict_functions() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }

      var parameterShadow = (function f(f) { 'use strict'; return f(); })(function () { return 11; });
      check(parameterShadow === 11, 'parameter binding shadows the named function expression');

      var blockShadow = (function g(n) {
        'use strict';
        if (n === 1) {
          let g = function () { return 22; };
          return g();
        }
        if (n === 0) return 0;
        return g(n - 1);
      })(3);
      check(blockShadow === 22, 'nested lexical binding shadows the named function expression');

      var catchShadow = (function h(n) {
        'use strict';
        if (n === 0) return 0;
        try { throw function (value) { return value + 33; }; }
        catch (h) {
          if (n === 1) return h(0);
        }
        return h(n - 1);
      })(3);
      check(catchShadow === 33, 'catch binding calls its own function, not the named function expression');

      var varShadow = (function k(n) {
        'use strict';
        var k = function () { return 44; };
        return k();
      })(1);
      check(varShadow === 44, 'var binding shadows the named function expression');

      var forInShadow = (function m(n) {
        'use strict';
        for (let m in { key: true }) {
          m = function () { return 55; };
          return m();
        }
        return n;
      })(1);
      check(forInShadow === 55, 'for-in lexical binding shadows the named function expression');

      var sloppyReceiver = (function j(n) {
        if (n === 0) return this === globalThis;
        return j(n - 1);
      })(3);
      check(sloppyReceiver === true, 'non-strict recursion keeps its global receiver');
      print('self tail call eligibility ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "self tail call eligibility ok\n"
    );
}

#[test]
fn identity_guarded_dynamic_calls_and_tagged_templates_preserve_fallback_semantics() {
    let source = r#"
      'use strict';
      function check(value, message) { if (!value) throw new Error(message); }
      var count = 0;
      (function f(n) {
        if (n === 0) { count++; return 7; }
        function getF() { return f; }
        return getF()(n - 1);
      })(100000);
      check(count === 1, 'dynamic alias to the current Function is tail-called');

      var order = [], alternate = function (n) { order.push('alternate:' + n); return 40 + n; };
      function dynamic(n) {
        if (n === 0) return 0;
        var target = alternate;
        return (order.push('callee'), target)(order.push('arg'), n - 1);
      }
      check(dynamic(1) === 42, 'different target uses ordinary fallback');
      check(order.join(',') === 'callee,arg,alternate:2', 'callee and arguments are evaluated once in order');

      var typeErrorObserved = false;
      function nonCallableTarget(target) { return target(); }
      try { nonCallableTarget(17); } catch (error) { typeErrorObserved = error instanceof TypeError; }
      check(typeErrorObserved, 'non-callable target reaches JavaScript TypeError fallback');

      var selected = function (value) { return 'selected:' + value; };
      var replacement = function () { return 'replacement'; };
      function mutateDuringArguments(n) {
        if (n === 0) return 'base';
        return selected((selected = replacement, n - 1));
      }
      check(mutateDuringArguments(1) === 'selected:0',
        'callee is captured before argument side effects mutate its binding');

      var receiver = { value: 17, method: null };
      function member(n) {
        if (n === 0) return this.value;
        return receiver.method(n - 1);
      }
      receiver.method = member;
      check(member.call(receiver, 1) === 17, 'member receiver survives identity guard');

      var computedReceiver = { value: 29, method: null };
      function computedMember(n) {
        if (n === 0) return this.value;
        return computedReceiver['method'](n - 1);
      }
      computedReceiver.method = computedMember;
      check(computedMember.call(computedReceiver, 1) === 29,
        'computed member receiver survives identity guard');

      function parenthesized(n) {
        if (n === 0) return 31;
        return (parenthesized)(n - 1);
      }
      check(parenthesized(100000) === 31,
        'parenthesized dynamic callee matches the current Function identity');

      var templateSite;
      function tag(site, n) {
        if (site !== null) {
          if (templateSite === undefined) templateSite = site;
          else check(templateSite === site, 'template object identity is stable across recursion');
        }
        if (+n === 0) return 'done';
        return tag`${+n - 1}`;
      }
      var templateResult = tag(null, 100000);
      check(templateResult === 'done', 'tagged self call is tail-called');

      var templates = [];
      function tagged(site, n) {
        if (+n === 0) return templates.length;
        return getTag()`${+n - 1}`;
      }
      function getTag() { return tagged; }
      check(tagged(null, 100000) === 0, 'dynamic tagged alias reaches base case');
      print('identity guarded tail calls ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "identity guarded tail calls ok\n"
    );
}
