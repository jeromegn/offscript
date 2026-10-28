use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn date_symbol_to_primitive_is_generic_and_uses_ordinary_conversion_order() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Date @@toPrimitive: ' + message); }
      var method = Date.prototype[Symbol.toPrimitive];
      check(typeof method === 'function' && method.name === '[Symbol.toPrimitive]' && method.length === 1 &&
        !Object.prototype.hasOwnProperty.call(method, 'prototype'), 'metadata and nonconstructibility');
      var descriptor = Object.getOwnPropertyDescriptor(Date.prototype, Symbol.toPrimitive);
      var nameDescriptor = Object.getOwnPropertyDescriptor(method, 'name');
      var lengthDescriptor = Object.getOwnPropertyDescriptor(method, 'length');
      check(descriptor.value === method && !descriptor.writable && !descriptor.enumerable && descriptor.configurable,
        'prototype symbol descriptor');
      check(nameDescriptor.value === '[Symbol.toPrimitive]' && !nameDescriptor.writable && !nameDescriptor.enumerable && nameDescriptor.configurable &&
        lengthDescriptor.value === 1 && !lengthDescriptor.writable && !lengthDescriptor.enumerable && lengthDescriptor.configurable,
        'name and length descriptors');
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      check(throwsTypeError(function () { method.call(null, 'string'); }) &&
        throwsTypeError(function () { method.call(1, 'number'); }), 'requires an object receiver');
      var trace = '', object = {
        get toString() { trace += 'T'; return function () { trace += 't'; return {}; }; },
        get valueOf() { trace += 'V'; return function () { trace += 'v'; return 42; }; }
      };
      check(method.call(object, 'string') === 42 && trace === 'TtVv', 'string hint tries toString then valueOf');
      trace = '';
      check(method.call(object, 'number') === 42 && trace === 'Vv', 'number hint tries valueOf first');
      trace = '';
      check(method.call(object, 'default') === 42 && trace === 'TtVv', 'default hint prefers string');
      var hintOrder = '', hint = { [Symbol.toPrimitive]: function () { hintOrder += 'p'; return 'string'; },
        toString: function () { hintOrder += 's'; return 'string'; } };
      var custom = { toString: function () { return 'ok'; }, valueOf: function () { throw new Error('wrong order'); } };
      check(throwsTypeError(function () { method.call(custom, hint); }) && hintOrder === '',
        'object hints are rejected without coercion');
      check(throwsTypeError(function () { method.call({}, 'invalid'); }) &&
        throwsTypeError(function () { method.call({}, Symbol('hint')); }), 'rejects invalid and symbol hints');
      check(throwsTypeError(function () { method.call({ toString: 1, valueOf: 2 }, 'string'); }),
        'throws if neither ordinary conversion method returns a primitive');
      var thrown = {}, got = false, later = false;
      var abrupt = { get toString() { throw thrown; }, get valueOf() { later = true; return function () { return 1; }; } };
      try { method.call(abrupt, 'string'); } catch (error) { got = error === thrown; }
      check(got && !later, 'abrupt method lookup propagates without later lookup');
      check(new Date(1234)[Symbol.toPrimitive]('number') === 1234, 'works generically on branded Dates');
      check(throwsTypeError(function () { new method({}, 'string'); }), 'method is not constructible');
      print('Date @@toPrimitive ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date @@toPrimitive ok\n");
}
