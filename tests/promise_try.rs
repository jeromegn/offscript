use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn promise_try_forwards_arguments_and_resolves_with_the_receiver_constructor() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error(message); }
      class SubPromise extends Promise {}
      var callbackThis = 'unset', received = [], marker = {};
      var callback = function (a, b, c) {
        'use strict';
        callbackThis = this;
        received = [a, b, c];
        return marker;
      };
      callback.apply = function () { throw new Error('mutable callback.apply was used'); };
      var result = SubPromise.try(callback, 4, 'x', marker);
      check(result instanceof SubPromise, 'constructor receiver');
      check(callbackThis === undefined && received.length === 3 && received[0] === 4 &&
            received[1] === 'x' && received[2] === marker, 'callback receiver and forwarded arguments');
      result.then(function (value) {
        check(value === marker, 'resolved callback value');
        print('Promise.try arguments ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise.try arguments ok\n"
    );
}

#[test]
fn promise_try_converts_callback_abrupt_completions_to_rejections() {
    let source = r#"
      class SubPromise extends Promise {}
      var marker = {}, calls = 0, result;
      try {
        result = SubPromise.try(function (a) { calls++; if (a !== 12) throw new Error('argument'); throw marker; }, 12);
      } catch (error) { throw new Error('Promise.try threw synchronously: ' + error); }
      if (!(result instanceof SubPromise) || calls !== 1) throw new Error('rejection capability setup');
      result.then(function () { throw new Error('expected rejected Promise'); }, function (reason) {
        if (reason !== marker) throw new Error('wrong rejection reason');
        var nonCallable = Promise.try(1);
        return nonCallable.then(function () { throw new Error('noncallable callback fulfilled'); }, function (error) {
          if (!(error instanceof TypeError)) throw new Error('noncallable callback reason');
          print('Promise.try abrupt completion ok');
        });
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise.try abrupt completion ok\n"
    );
}

#[test]
fn promise_try_uses_promise_resolve_identity_and_has_builtin_metadata() {
    let source = r#"
      var same = Promise.resolve(1);
      if (Promise.try(function () { return same; }) !== same)
        throw new Error('Promise.try wrapped same-constructor Promise');
      class SubPromise extends Promise {}
      var sub = SubPromise.resolve(2);
      if (SubPromise.try(function () { return sub; }) !== sub)
        throw new Error('Promise.try wrapped subclass Promise');
      var nonConstructor = {}, branded = Promise.resolve(3);
      branded.constructor = nonConstructor;
      if (Promise.try.call(nonConstructor, function () { return branded; }) !== branded)
        throw new Error('Promise.try checked constructor before PromiseResolve identity');
      var method = Promise.try;
      var descriptor = Object.getOwnPropertyDescriptor(Promise, 'try');
      var length = Object.getOwnPropertyDescriptor(method, 'length');
      var name = Object.getOwnPropertyDescriptor(method, 'name');
      if (!descriptor.writable || descriptor.enumerable || !descriptor.configurable ||
          method.length !== 1 || method.name !== 'try' || Object.getOwnPropertyNames(method).join(',') !== 'length,name')
        throw new Error('Promise.try method metadata');
      if (length.value !== 1 || length.writable || length.enumerable || !length.configurable ||
          name.value !== 'try' || name.writable || name.enumerable || !name.configurable)
        throw new Error('Promise.try metadata descriptors');
      var constructError;
      try { new method(function () {}); } catch (error) { constructError = error; }
      if (!(constructError instanceof TypeError)) throw new Error('Promise.try is constructible');
      print('Promise.try identity and metadata ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise.try identity and metadata ok\n"
    );
}

#[test]
fn promise_try_invocation_ignores_mutable_function_call_and_apply() {
    let source = r#"
      var oldCall = Function.prototype.call, oldApply = Function.prototype.apply, result;
      Function.prototype.call = function () { throw new Error('mutable Function.prototype.call was used'); };
      Function.prototype.apply = function () { throw new Error('mutable Function.prototype.apply was used'); };
      try {
        result = Promise.try(function (value) { return value + 1; }, 40);
      } finally {
        Function.prototype.call = oldCall;
        Function.prototype.apply = oldApply;
      }
      result.then(function (value) {
        if (value !== 41) throw new Error('Promise.try result under poisoned call/apply');
        print('Promise.try intrinsic invocation ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise.try intrinsic invocation ok\n"
    );
}

#[test]
fn promise_try_does_not_get_constructor_resolve() {
    let source = r#"
      var oldResolve = Promise.resolve, touched = false, result;
      Promise.resolve = function () { touched = true; throw new Error('C.resolve was accessed'); };
      try {
        result = Promise.try(function () { return 42; });
      } finally {
        Promise.resolve = oldResolve;
      }
      if (touched) throw new Error('Promise.try used C.resolve');
      result.then(function (value) {
        if (value !== 42) throw new Error('Promise.try result');
        print('Promise.try abstract PromiseResolve ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise.try abstract PromiseResolve ok\n"
    );
}

#[test]
fn promise_try_checks_receiver_before_callback_and_constructor_errors_stay_synchronous() {
    let source = r#"
      var calls = 0, got;
      try { Promise.try.call(undefined, function () { calls++; }); } catch (error) { got = error; }
      if (!(got instanceof TypeError) || calls !== 0) throw new Error('receiver validation order');
      got = undefined;
      try { Promise.try.call({}, function () { calls++; return 1; }); } catch (error) { got = error; }
      if (!(got instanceof TypeError) || calls !== 1) throw new Error('nonconstructor capability error');
      var marker = {};
      function ThrowingConstructor(executor) { throw marker; }
      got = undefined;
      try { Promise.try.call(ThrowingConstructor, function () { throw new Error('callback error'); }); }
      catch (error) { got = error; }
      if (got !== marker) throw new Error('constructor error precedence');
      print('Promise.try receiver semantics ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise.try receiver semantics ok\n"
    );
}
