use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn then_uses_species_constructor_and_capability_resolvers() {
    let source = r#"
      var trace = '', speciesReads = 0, constructCount = 0;
      function Species(executor) {
        constructCount++;
        if (arguments.length !== 1 || executor.length !== 2) throw new Error('capability executor shape');
        var resolve, reject;
        executor(function (value) { trace += 'R' + value; resolve = value; },
                 function (reason) { trace += 'J' + reason; reject = reason; });
        this.getResolve = function () { return resolve; };
        this.getReject = function () { return reject; };
      }
      var original = Promise.resolve(3);
      Object.defineProperty(original, 'constructor', {get:function () { trace += 'c'; return ctor; }});
      var ctor = {};
      Object.defineProperty(ctor, Symbol.species, {get:function () { speciesReads++; trace += 's'; return Species; }});
      var child = original.then(function (v) { trace += 'h'; return v + 4; });
      if (!(child instanceof Species) || constructCount !== 1 || speciesReads !== 1 || trace !== 'cs')
        throw new Error('species construction order: ' + trace);
      Promise.resolve().then(function () {
        if (trace !== 'cshR7') throw new Error('reaction order: ' + trace);
        print('then species ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "then species ok\n"
    );
}

#[test]
fn then_species_errors_are_synchronous_and_nonconstructors_rejected() {
    let source = r#"
      var p = Promise.resolve(1), marker = {};
      Object.defineProperty(p, 'constructor', {get:function () { throw marker; }});
      var got;
      try { p.then(); } catch (e) { got = e; }
      if (got !== marker) throw new Error('constructor getter abrupt completion');
      var q = Promise.resolve(2);
      q.constructor = {[Symbol.species]: () => ({})};
      got = undefined;
      try { q.then(); } catch (e) { got = e; }
      if (!(got instanceof TypeError)) throw new Error('species must be constructible');
      var r = Promise.resolve(3), reads = 0;
      Object.defineProperty(r, 'constructor', {get:function () { reads++; return undefined; }});
      if (!(r.then() instanceof Promise) || reads !== 1) throw new Error('undefined constructor fallback');
      print('then species errors ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "then species errors ok\n"
    );
}

#[test]
fn then_uses_captured_reject_for_missing_and_throwing_handlers() {
    let source = r#"
      var trace = '', made = 0;
      function Species(executor) {
        made++;
        var self = this;
        executor(function (value) { trace += 'resolve:' + value; },
                 function (reason) { trace += 'reject:' + reason; self.reason = reason; });
      }
      var source = Promise.reject('source');
      source.constructor = {[Symbol.species]: Species};
      var missing = source.then();
      Promise.resolve().then(function () {
        if (missing.reason !== 'source' || trace !== 'reject:source' || made !== 1)
          throw new Error('missing rejection handler: ' + trace);
        var thrown = Promise.resolve(1);
        thrown.constructor = {[Symbol.species]: Species};
        var marker = {};
        var result = thrown.then(function () { throw marker; });
        Promise.resolve().then(function () {
          if (result.reason !== marker || trace !== 'reject:sourcereject:[object Object]' || made !== 2)
            throw new Error('handler throw rejection: ' + trace);
          print('then custom reject ok');
        });
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "then custom reject ok\n"
    );
}

#[test]
fn then_brand_survives_prototype_changes_and_rejects_forged_objects() {
    let source = r#"
      var promise = Promise.resolve(4), previous = Object.getPrototypeOf(promise);
      var then = Promise.prototype.then;
      Object.setPrototypeOf(promise, {});
      var child = then.call(promise, function (value) { return value + 1; });
      if (!(child instanceof Promise)) throw new Error('real Promise lost its brand');
      var forged = Object.create(Promise.prototype), got;
      try { Promise.prototype.then.call(forged); } catch (e) { got = e; }
      Object.setPrototypeOf(promise, previous);
      if (!(got instanceof TypeError)) throw new Error('prototype forgery accepted');
      child.then(function (value) {
        if (value !== 5) throw new Error('changed-prototype Promise result: ' + value);
        print('then brand ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "then brand ok\n"
    );
}

#[test]
fn then_observes_intrinsic_species_and_falls_back_for_nullish_species() {
    let source = r#"
      var original = Object.getOwnPropertyDescriptor(Promise, Symbol.species);
      var reads = 0;
      Object.defineProperty(Promise, Symbol.species, {configurable:true, get:function () {
        reads++;
        return reads === 1 ? null : undefined;
      }});
      var first = Promise.resolve(1).then();
      var second = Promise.resolve(2).then();
      if (!(first instanceof Promise) || !(second instanceof Promise) || reads !== 2)
        throw new Error('intrinsic species lookup was skipped');
      Object.defineProperty(Promise, Symbol.species, {configurable:true, get:function () {
        throw marker;
      }});
      var marker = {}, got;
      try { Promise.resolve(3).then(); } catch (e) { got = e; }
      Object.defineProperty(Promise, Symbol.species, original);
      if (got !== marker) throw new Error('species getter abrupt completion');
      Promise.resolve().then(function () { print('then intrinsic species ok'); });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "then intrinsic species ok\n"
    );
}

#[test]
fn then_reaction_storage_bypasses_array_prototype_setters() {
    let source = r#"
      var writes = 0, original = Object.getOwnPropertyDescriptor(Array.prototype, '0');
      Object.defineProperty(Array.prototype, '0', {configurable:true, set:function () { writes++; }});
      var resolve, p = new Promise(function (fulfill) { resolve = fulfill; });
      var child = p.then(function (value) { return value; });
      if (writes !== 0) throw new Error('reaction array invoked inherited setter');
      if (original) Object.defineProperty(Array.prototype, '0', original);
      else delete Array.prototype[0];
      resolve(9);
      child.then(function (value) {
        if (value !== 9 || writes !== 0) throw new Error('reaction after prototype mutation');
        print('then array setter ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "then array setter ok\n"
    );
}

#[test]
fn then_settlement_bypasses_array_prototype_setter_for_reaction_promise() {
    let source = r#"
      var writes = 0, original = Object.getOwnPropertyDescriptor(Array.prototype, '4');
      Object.defineProperty(Array.prototype, '4', {configurable:true, set:function () { writes++; }});
      var resolve, p = new Promise(function (fulfill) { resolve = fulfill; });
      var child = p.then(function (value) { return value + 1; });
      resolve(8);
      if (writes !== 0) throw new Error('reaction promise write invoked inherited setter');
      if (original) Object.defineProperty(Array.prototype, '4', original);
      else delete Array.prototype[4];
      child.then(function (value) {
        if (value !== 9 || writes !== 0) throw new Error('reaction promise after settlement');
        print('then settlement setter ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "then settlement setter ok\n"
    );
}

#[test]
fn then_capability_executor_duplicate_check_tracks_captured_values() {
    let source = r#"
      var p = Promise.resolve(1), seen;
      function Species(executor) {
        executor(undefined, undefined);
        executor(function (value) { seen = value; }, function (reason) { seen = reason; });
      }
      p.constructor = {[Symbol.species]: Species};
      var result = p.then();
      function duplicate(resolve, reject) {
        return function (executor) {
          executor(resolve, reject);
          executor(function () {}, function () {});
        };
      }
      var got, q = Promise.resolve(2);
      q.constructor = {[Symbol.species]: duplicate(function () {}, undefined)};
      try { q.then(); } catch (e) { got = e; }
      if (!(got instanceof TypeError)) throw new Error('duplicate resolve capture accepted');
      got = undefined;
      q.constructor = {[Symbol.species]: duplicate(undefined, function () {})};
      try { q.then(); } catch (e) { got = e; }
      if (!(got instanceof TypeError)) throw new Error('duplicate reject capture accepted');
      Promise.resolve().then(function () {
        if (seen !== 1 || !result) throw new Error('undefined-first executor call');
        print('then capability guard ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "then capability guard ok\n"
    );
}

#[test]
fn then_observes_mutated_promise_prototype_constructor() {
    let source = r#"
      var descriptor = Object.getOwnPropertyDescriptor(Promise.prototype, 'constructor');
      var reads = 0;
      Object.defineProperty(Promise.prototype, 'constructor', {configurable:true, get:function () {
        reads++;
        return undefined;
      }});
      var result = Promise.resolve(1).then();
      if (descriptor) Object.defineProperty(Promise.prototype, 'constructor', descriptor);
      else delete Promise.prototype.constructor;
      if (reads !== 1 || !(result instanceof Promise)) throw new Error('mutated prototype constructor lookup');
      Promise.resolve().then(function () { print('then prototype constructor ok'); });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "then prototype constructor ok\n"
    );
}

#[test]
fn promise_species_getter_has_builtin_metadata_and_property_order() {
    let source = r#"
      var descriptor = Object.getOwnPropertyDescriptor(Promise, Symbol.species);
      var getter = descriptor.get;
      var names = Object.getOwnPropertyNames(getter);
      var length = Object.getOwnPropertyDescriptor(getter, 'length');
      var name = Object.getOwnPropertyDescriptor(getter, 'name');
      if (descriptor.enumerable || !descriptor.configurable || descriptor.set !== undefined)
        throw new Error('species accessor descriptor');
      if (getter.name !== 'get [Symbol.species]' || getter.length !== 0 || names.join(',') !== 'length,name')
        throw new Error('species getter metadata/order: ' + names.join(','));
      if (length.value !== 0 || length.writable || length.enumerable || !length.configurable ||
          name.value !== 'get [Symbol.species]' || name.writable || name.enumerable || !name.configurable)
        throw new Error('species getter metadata descriptors');
      if (Promise[Symbol.species] !== Promise) throw new Error('species getter receiver');
      if (getter.call(null) !== null || getter.call(undefined) !== undefined || getter.call(4) !== 4)
        throw new Error('species getter coerced receiver');
      print('species getter metadata ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "species getter metadata ok\n"
    );
}

#[test]
fn promise_then_has_builtin_metadata_and_method_descriptor() {
    let source = r#"
      var method = Promise.prototype.then;
      var descriptor = Object.getOwnPropertyDescriptor(Promise.prototype, 'then');
      var names = Object.getOwnPropertyNames(method);
      var length = Object.getOwnPropertyDescriptor(method, 'length');
      var name = Object.getOwnPropertyDescriptor(method, 'name');
      if (descriptor.value !== method || !descriptor.writable || descriptor.enumerable || !descriptor.configurable)
        throw new Error('then method descriptor');
      if (method.name !== 'then' || method.length !== 2 || names.join(',') !== 'length,name')
        throw new Error('then metadata/order: ' + names.join(','));
      if (length.value !== 2 || length.writable || length.enumerable || !length.configurable ||
          name.value !== 'then' || name.writable || name.enumerable || !name.configurable)
        throw new Error('then metadata descriptors');
      var got;
      try { new method(); } catch (e) { got = e; }
      if (!(got instanceof TypeError)) throw new Error('then is constructible');
      print('then metadata ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "then metadata ok\n"
    );
}
