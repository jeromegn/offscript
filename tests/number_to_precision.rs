use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn number_to_precision_has_builtin_brand_order_and_coercion_semantics() {
    let source = r#"
      function check(value, message) {
        if (!value) throw new Error('Number.toPrecision: ' + message);
      }
      function throwsTypeError(fn) {
        try { fn(); } catch (error) { return error instanceof TypeError; }
        return false;
      }
      function throwsRangeError(fn) {
        try { fn(); } catch (error) { return error instanceof RangeError; }
        return false;
      }

      var method = Number.prototype.toPrecision;
      var fixed = Number.prototype.toFixed;
      check(method.name === 'toPrecision' && method.length === 1 &&
        !Object.prototype.hasOwnProperty.call(method, 'prototype'), 'metadata and nonconstructibility');
      var descriptor = Object.getOwnPropertyDescriptor(Number.prototype, 'toPrecision');
      check(descriptor.value === method && descriptor.writable && !descriptor.enumerable && descriptor.configurable,
        'prototype descriptor: ' + [descriptor.value === method, descriptor.writable, descriptor.enumerable, descriptor.configurable, method.name, method.length].join(','));
      var fixedDescriptor = Object.getOwnPropertyDescriptor(Number.prototype, 'toFixed');
      check(fixed.name === 'toFixed' && fixed.length === 1 &&
        !Object.prototype.hasOwnProperty.call(fixed, 'prototype') && fixedDescriptor.value === fixed &&
        fixedDescriptor.writable && !fixedDescriptor.enumerable && fixedDescriptor.configurable,
        'toFixed metadata, descriptor, and nonconstructibility');
      check(throwsTypeError(function () { new method(); }), 'not a constructor');
      check(throwsTypeError(function () { new fixed(); }), 'toFixed is not a constructor');

      var coercions = 0, unbranded = false;
      var badPrecision = { valueOf: function () { coercions++; return NaN; } };
      try { method.call('1', badPrecision); } catch (error) { unbranded = error instanceof TypeError; }
      check(unbranded && coercions === 0, 'receiver brand checked before precision coercion');
      check(method.call(new Number(12.34), 3) === '12.3', 'accepts a branded Number object');
      check(fixed.call(new Number(12.34), 1) === '12.3', 'toFixed accepts a branded Number object');
      var fixedCoercions = 0, invalidFixedReceiver = false;
      try { fixed.call('1', { valueOf: function () { fixedCoercions++; return 1; } }); }
      catch (error) { invalidFixedReceiver = error instanceof TypeError; }
      check(invalidFixedReceiver && fixedCoercions === 0, 'toFixed checks receiver before precision coercion');
      check(method.call(12.34, undefined) === '12.34', 'undefined precision returns ToString(number)');

      var calls = 0, precision = { valueOf: function () { calls++; return 3.9; } };
      check(method.call(12.34, precision) === '12.3' && calls === 1, 'ToInteger precision once');
      calls = 0;
      check(method.call(NaN, { valueOf: function () { calls++; return Infinity; } }) === 'NaN' && calls === 1,
        'coerce precision before returning NaN');
      calls = 0;
      check(method.call(Infinity, { valueOf: function () { calls++; return 1000; } }) === 'Infinity' && calls === 1,
        'return infinity after precision coercion but before range check');
      check(throwsRangeError(function () { method.call(1, badPrecision); }), 'NaN precision becomes zero and is out of range');
      check(throwsRangeError(function () { method.call(1, 101); }), 'precision upper bound');
      check(throwsTypeError(function () { method.call(1, 1n); }), 'ToNumber rejects BigInt');

      var oldValueOf = Number.prototype.valueOf, oldTrunc = Math.trunc;
      try {
        Number.prototype.valueOf = function () { throw new Error('mutable valueOf used'); };
        Math.trunc = function () { throw new Error('mutable trunc used'); };
        check(method.call(12.34, 3.9) === '12.3', 'uses captured intrinsics');
      } finally {
        Number.prototype.valueOf = oldValueOf;
        Math.trunc = oldTrunc;
      }
      print('Number.toPrecision ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Number.toPrecision ok\n"
    );
}
