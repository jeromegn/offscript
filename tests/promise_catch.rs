use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn promise_catch_has_intrinsic_method_descriptor_and_metadata() {
    let source = r#"
      var method = Promise.prototype.catch;
      var descriptor = Object.getOwnPropertyDescriptor(Promise.prototype, 'catch');
      var names = Object.getOwnPropertyNames(method);
      var length = Object.getOwnPropertyDescriptor(method, 'length');
      var name = Object.getOwnPropertyDescriptor(method, 'name');
      if (typeof method !== 'function' || method.length !== 1 || method.name !== 'catch' || names.join(',') !== 'length,name')
        throw new Error('catch function metadata');
      if (descriptor.value !== method || !descriptor.writable || descriptor.enumerable || !descriptor.configurable)
        throw new Error('catch method descriptor');
      if (length.value !== 1 || length.writable || length.enumerable || !length.configurable ||
          name.value !== 'catch' || name.writable || name.enumerable || !name.configurable)
        throw new Error('catch metadata descriptors');
      var constructError;
      try { new method(); } catch (error) { constructError = error; }
      if (!(constructError instanceof TypeError)) throw new Error('catch is constructible');
      var receiverError;
      try { method.call(null, function () {}); } catch (error) { receiverError = error; }
      if (!(receiverError instanceof TypeError)) throw new Error('catch accepts null receiver');
      receiverError = undefined;
      try { method.call(undefined, function () {}); } catch (error) { receiverError = error; }
      if (!(receiverError instanceof TypeError)) throw new Error('catch accepts undefined receiver');
      print('Promise.catch metadata ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise.catch metadata ok\n"
    );
}

#[test]
fn promise_catch_uses_invoke_for_primitive_and_abrupt_then_cases() {
    let source = r#"
      var prototypes = [Boolean.prototype, Number.prototype, String.prototype, Symbol.prototype];
      var values = [true, 34, '', Symbol()];
      var saved = [], i;
      for (i = 0; i < prototypes.length; i++) {
        saved[i] = Object.getOwnPropertyDescriptor(prototypes[i], 'then');
        (function (prototype, expected) {
          prototype.then = function (first, second) {
            'use strict';
            if (this !== expected || arguments.length !== 2 || first !== undefined || second !== 11)
              throw new Error('primitive then invocation');
          };
        })(prototypes[i], values[i]);
      }
      for (i = 0; i < values.length; i++) Promise.prototype.catch.call(values[i], 11);
      for (i = 0; i < prototypes.length; i++) {
        if (saved[i]) Object.defineProperty(prototypes[i], 'then', saved[i]);
        else delete prototypes[i].then;
      }

      var got, marker = {}, reads = 0;
      try { Promise.prototype.catch.call({then: 1}); } catch (error) { got = error; }
      if (!(got instanceof TypeError)) throw new Error('noncallable then accepted');
      got = undefined;
      var poisoned = Object.defineProperty({}, 'then', {get:function () { reads++; throw marker; }});
      try { Promise.prototype.catch.call(poisoned); } catch (error) { got = error; }
      if (got !== marker || reads !== 1) throw new Error('then getter completion');
      got = undefined;
      try { Promise.prototype.catch.call({then:function () { throw marker; }}); } catch (error) { got = error; }
      if (got !== marker) throw new Error('then call completion');
      print('Promise.catch Invoke semantics ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise.catch Invoke semantics ok\n"
    );
}

#[test]
fn promise_catch_invokes_then_with_undefined_and_rejection_handler() {
    let source = r#"
      var target = {}, result = {}, handler = function () {}, calls = 0, receiver, first, second, count;
      target.then = function (onFulfilled, onRejected) {
        calls++; receiver = this; first = onFulfilled; second = onRejected;
        count = arguments.length; return result;
      };
      if (Promise.prototype.catch.call(target, handler) !== result || calls !== 1 || receiver !== target ||
          count !== 2 || first !== undefined || second !== handler)
        throw new Error('catch then invocation');
      print('Promise.catch invocation ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise.catch invocation ok\n"
    );
}
