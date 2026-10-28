use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn finally_uses_species_and_preserves_source_settlement() {
    let source = r#"
      class SubPromise extends Promise {}
      var calls = 0, source = new SubPromise(function (resolve) { resolve(12); });
      var result = source.finally(function () { calls++; return 99; });
      if (!(result instanceof SubPromise)) throw new Error('finally ignored species');
      result.then(function (value) {
        if (value !== 12 || calls !== 1) throw new Error('finally changed fulfillment');
        var marker = {}, rejected = Promise.reject(marker);
        return rejected.finally(function () {}).then(function () {
          throw new Error('finally changed rejection');
        }, function (reason) {
          if (reason !== marker) throw new Error('finally changed rejection reason');
          print('finally species ok');
        });
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "finally species ok\n"
    );
}

#[test]
fn finally_promise_resolve_does_not_get_species_resolve() {
    let source = r#"
      class SubPromise extends Promise {}
      var source = SubPromise.resolve(4);
      var resolveReads = 0, calls = 0;
      Object.defineProperty(SubPromise, 'resolve', {configurable:true, get:function () {
        resolveReads++;
        throw new Error('PromiseResolve read C.resolve');
      }});
      var result = source.finally(function () { calls++; return 17; });
      result.then(function (value) {
        if (value !== 4 || calls !== 1 || resolveReads !== 0)
          throw new Error('PromiseResolve accessed C.resolve');
        print('finally abstract PromiseResolve ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "finally abstract PromiseResolve ok\n"
    );
}

#[test]
fn finally_invokes_then_with_correct_callbacks_and_noncallable_values() {
    let source = r#"
      var target = new Promise(function () {}), result = {}, calls = 0, receiver, count, first, second;
      target.then = function (a, b) { calls++; receiver = this; count = arguments.length; first = a; second = b; return result; };
      var original = function () {};
      if (Promise.prototype.finally.call(target, original, 2, 3) !== result || calls !== 1 ||
          receiver !== target || count !== 2 || typeof first !== 'function' || typeof second !== 'function')
        throw new Error('callable finally invocation');
      if (first === original || first.length !== 1 || first.name !== '' || second.length !== 1 || second.name !== '')
        throw new Error('finally callback metadata');
      var got;
      try { new first(); } catch (e) { got = e; }
      if (!(got instanceof TypeError)) throw new Error('finally callback is constructible');
      var noncallable = 7;
      if (Promise.prototype.finally.call(target, noncallable) !== result || calls !== 2 ||
          first !== noncallable || second !== noncallable || count !== 2)
        throw new Error('noncallable finally invocation');
      print('finally then invocation ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "finally then invocation ok\n"
    );
}

#[test]
fn finally_validates_receiver_and_species_before_invoking_then() {
    let source = r#"
      var got, marker = {}, thenReads = 0;
      try { Promise.prototype.finally.call(null, function () {}); } catch (e) { got = e; }
      if (!(got instanceof TypeError)) throw new Error('null receiver accepted');
      var object = {};
      Object.defineProperty(object, 'then', {get:function () { thenReads++; return function () {}; }});
      object.constructor = 0;
      got = undefined;
      try { Promise.prototype.finally.call(object, function () {}); } catch (e) { got = e; }
      if (!(got instanceof TypeError) || thenReads !== 0) throw new Error('species validation order');
      var promise = Promise.resolve(1);
      Object.defineProperty(promise, 'constructor', {configurable:true, get:function () { throw marker; }});
      got = undefined;
      try { promise.finally(function () {}); } catch (e) { got = e; }
      if (got !== marker) throw new Error('constructor getter error');
      print('finally receiver validation ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "finally receiver validation ok\n"
    );
}

#[test]
fn finally_uses_constructor_resolve_semantics_for_returned_promises() {
    let source = r#"
      class SubPromise extends Promise {}
      var value = {}, inner = SubPromise.resolve(value), calls = 0;
      var result = SubPromise.resolve(5).finally(function () { calls++; return inner; });
      result.then(function (v) {
        if (v !== 5 || calls !== 1) throw new Error('returned Promise handling');
        var thrown = {}, rejected = Promise.resolve(8).finally(function () { throw thrown; });
        return rejected.then(function () { throw new Error('finally throw fulfilled'); }, function (reason) {
          if (reason !== thrown) throw new Error('finally throw reason');
          print('finally resolve semantics ok');
        });
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "finally resolve semantics ok\n"
    );
}

#[test]
fn finally_has_builtin_metadata_and_method_descriptor() {
    let source = r#"
      var method = Promise.prototype.finally;
      var descriptor = Object.getOwnPropertyDescriptor(Promise.prototype, 'finally');
      var names = Object.getOwnPropertyNames(method);
      var length = Object.getOwnPropertyDescriptor(method, 'length');
      var name = Object.getOwnPropertyDescriptor(method, 'name');
      if (descriptor.value !== method || !descriptor.writable || descriptor.enumerable || !descriptor.configurable)
        throw new Error('finally method descriptor');
      if (method.length !== 1 || method.name !== 'finally' || names.join(',') !== 'length,name')
        throw new Error('finally metadata/order: ' + names.join(','));
      if (length.value !== 1 || length.writable || length.enumerable || !length.configurable ||
          name.value !== 'finally' || name.writable || name.enumerable || !name.configurable)
        throw new Error('finally metadata descriptors');
      var got;
      try { new method(); } catch (e) { got = e; }
      if (!(got instanceof TypeError)) throw new Error('finally is constructible');
      print('finally metadata ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "finally metadata ok\n"
    );
}

#[test]
fn finally_value_and_throw_thunks_are_anonymous_nonconstructors() {
    let source = r#"
      var checks = [], valueSeen, thrownSeen;
      function Species(executor) {
        var self = this;
        executor(function (value) { self.value = value; }, function (reason) { self.reason = reason; });
        this.then = function (handler) {
          if (arguments.length !== 1 || handler.name !== '' || handler.length !== 0)
            throw new Error('finally thunk metadata');
          var constructError;
          try { new handler(); } catch (e) { constructError = e; }
          if (!(constructError instanceof TypeError)) throw new Error('finally thunk is constructible');
          try { checks.push(handler()); } catch (e) { checks.push('threw'); thrownSeen = e; }
          return 1;
        };
      }
      var source = Promise.resolve(4);
      source.constructor = {[Symbol.species]: Species};
      var result = source.finally(function () { return 0; });
      Promise.resolve().then(function () {
        if (checks.length !== 1 || checks[0] !== 4 || result.value !== 1)
          throw new Error('fulfillment value thunk');
        var reason = {};
        var rejected = Promise.reject(reason);
        rejected.constructor = {[Symbol.species]: Species};
        var rejectedResult = rejected.finally(function () { return 0; });
        Promise.resolve().then(function () {
          if (checks.length !== 2 || checks[1] !== 'threw' || thrownSeen !== reason || rejectedResult.value !== 1)
            throw new Error('rejection thrower thunk');
          print('finally thunk metadata ok');
        });
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "finally thunk metadata ok\n"
    );
}

#[test]
fn finally_zero_arity_metadata_does_not_call_object_define_property_per_reaction() {
    let source = r#"
      var original = Object.defineProperty, marker = {}, result;
      Object.defineProperty = function () { throw marker; };
      result = Promise.resolve(23).finally(function () { return 1; });
      result.then(function (value) {
        Object.defineProperty = original;
        if (value !== 23) throw new Error('finally value while defineProperty was poisoned');
        print('finally lazy callback metadata ok');
      }, function (error) {
        Object.defineProperty = original;
        if (error === marker) throw new Error('finally called mutable Object.defineProperty');
        throw error;
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "finally lazy callback metadata ok\n"
    );
}

#[test]
fn finally_thenable_assimilation_uses_nonconstructible_resolvers() {
    let source = r#"
      function isConstructor(fn) {
        try { Reflect.construct(function () {}, [], fn); return true; }
        catch (error) { return false; }
      }
      var originalThen = Promise.prototype.then, value = {}, calls = 0;
      var result = Promise.resolve(value).finally(function () {});
      result.then(function () {
        if (calls !== 2) throw new Error('finally then call count: ' + calls);
        print('finally thenable resolver metadata ok');
      });
      Promise.prototype.then = function (resolve) {
        var expectedLength = calls === 0 ? 0 : 1;
        if (calls > 1 || isConstructor(resolve) || resolve.length !== expectedLength || resolve.name !== '')
          throw new Error('finally then resolver metadata at call ' + calls);
        var constructError;
        try { new resolve(); } catch (error) { constructError = error; }
        if (!(constructError instanceof TypeError)) throw new Error('finally then resolver is constructible');
        if (calls === 0 && resolve() !== value) throw new Error('finally value thunk changed the value');
        calls++;
        return originalThen.call(this, resolve);
      };
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "finally thenable resolver metadata ok\n"
    );
}
