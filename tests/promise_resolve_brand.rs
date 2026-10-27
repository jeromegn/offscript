use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn resolve_uses_promise_brand_and_constructor_identity() {
    let source = r#"
      var p = Promise.resolve(1), reads = 0;
      Object.defineProperty(p, 'constructor', {get:function () { reads++; return Promise; }});
      if (Promise.resolve(p) !== p || reads !== 1) throw new Error('same constructor fast path');
      var previous = Object.getPrototypeOf(p);
      Object.setPrototypeOf(p, {});
      p.constructor = Promise;
      if (Promise.resolve(p) !== p) throw new Error('brand lost when prototype changed');
      Object.setPrototypeOf(p, previous);
      var forged = Object.create(Promise.prototype);
      forged.then = 0;
      forged.constructor = Promise;
      var result = Promise.resolve(forged);
      if (result === forged || !(result instanceof Promise)) throw new Error('prototype forgery accepted');
      print('resolve promise brand ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "resolve promise brand ok\n"
    );
}

#[test]
fn resolve_generic_receiver_creates_capability_and_calls_resolve() {
    let source = r#"
      var constructed = 0, resolved, resolveThis;
      function Custom(executor) {
        constructed++;
        if (arguments.length !== 1 || executor.length !== 2) throw new Error('capability shape');
        var self = this;
        executor(function (value) { 'use strict'; resolveThis = this; resolved = value; self.value = value; },
                 function (reason) { self.reason = reason; });
      }
      var value = {}, result = Promise.resolve.call(Custom, value);
      if (!(result instanceof Custom) || result.value !== value || resolved !== value ||
          resolveThis !== undefined || constructed !== 1) throw new Error('generic capability');
      var p = Promise.resolve(3), reads = 0;
      Object.defineProperty(p, 'constructor', {get:function () { reads++; return Custom; }});
      if (Promise.resolve.call(Custom, p) !== p || reads !== 1 || constructed !== 1)
        throw new Error('generic same-constructor return');
      var got;
      try { Promise.resolve.call({}, 5); } catch (e) { got = e; }
      if (!(got instanceof TypeError)) throw new Error('nonconstructor receiver');
      print('resolve generic receiver ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "resolve generic receiver ok\n"
    );
}

#[test]
fn resolve_reads_constructor_errors_only_for_branded_promises() {
    let source = r#"
      var marker = {}, p = Promise.resolve(1), got;
      Object.defineProperty(p, 'constructor', {get:function () { throw marker; }});
      try { Promise.resolve(p); } catch (e) { got = e; }
      if (got !== marker) throw new Error('constructor getter error was swallowed');
      var plain = {};
      Object.defineProperty(plain, 'constructor', {get:function () { throw new Error('unexpected constructor read'); }});
      if (Promise.resolve(plain) === plain) throw new Error('plain value returned unchanged');
      print('resolve constructor access ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "resolve constructor access ok\n"
    );
}

#[test]
fn resolve_has_builtin_metadata_and_static_method_descriptor() {
    let source = r#"
      var method = Promise.resolve;
      var descriptor = Object.getOwnPropertyDescriptor(Promise, 'resolve');
      var names = Object.getOwnPropertyNames(method);
      var length = Object.getOwnPropertyDescriptor(method, 'length');
      var name = Object.getOwnPropertyDescriptor(method, 'name');
      if (descriptor.value !== method || !descriptor.writable || descriptor.enumerable || !descriptor.configurable)
        throw new Error('resolve method descriptor');
      if (method.length !== 1 || method.name !== 'resolve' || names.join(',') !== 'length,name')
        throw new Error('resolve metadata/order: ' + names.join(','));
      if (length.value !== 1 || length.writable || length.enumerable || !length.configurable ||
          name.value !== 'resolve' || name.writable || name.enumerable || !name.configurable)
        throw new Error('resolve metadata descriptors');
      var got;
      try { new method(); } catch (e) { got = e; }
      if (!(got instanceof TypeError)) throw new Error('resolve is constructible');
      print('resolve metadata ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "resolve metadata ok\n"
    );
}

#[test]
fn resolve_validates_receiver_before_reading_input_constructor() {
    let source = r#"
      var marker = {}, reads = 0, p = Promise.resolve(1), got;
      Object.defineProperty(p, 'constructor', {configurable:true, get:function () { reads++; throw marker; }});
      try { Promise.resolve.call(null, p); } catch (e) { got = e; }
      if (!(got instanceof TypeError) || reads !== 0)
        throw new Error('primitive receiver ordering');
      var C = {};
      Object.defineProperty(p, 'constructor', {configurable:true, get:function () { reads++; return C; }});
      if (Promise.resolve.call(C, p) !== p || reads !== 1)
        throw new Error('nonconstructor same-value fast path');
      print('resolve receiver order ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "resolve receiver order ok\n"
    );
}
