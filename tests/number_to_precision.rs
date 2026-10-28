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

      // The decimal exponent estimate must be corrected both ways around a
      // power of ten. Exercise scientific and fixed notation at the format
      // thresholds, plus values whose first significant digit rounds across
      // an exponent boundary.
      check((1e-7).toPrecision(1) === '1e-7', 'small scientific exponent');
      check((1e-6).toPrecision(1) === '0.000001', 'small fixed threshold');
      check((1e20).toPrecision(1) === '1e+20', 'large scientific exponent');
      check((1e21).toPrecision(1) === '1e+21', 'large scientific boundary');
      check((9.99).toPrecision(2) === '10', 'rounding carries into next exponent');
      check((0).toPrecision(3) === '0.00' && (-0).toPrecision(3) === '0.00',
        'signed zero keeps precision formatting');
      check((5e-324).toPrecision(1) === '5e-324' &&
        (5e-324).toPrecision(16) === '4.940656458412465e-324' &&
        (5e-324).toPrecision(17) === '4.9406564584124654e-324' &&
        (-5e-324).toPrecision(2) === '-4.9e-324', 'signed subnormal extrema');
      check((1e-323).toPrecision(17) === '9.8813129168249309e-324',
        'adjacent subnormal at precision 17');
      check((1.7976931348623157e308).toPrecision(1) === '2e+308' &&
        (1.7976931348623157e308).toPrecision(17) === '1.7976931348623157e+308' &&
        (-1.7976931348623157e308).toPrecision(2) === '-1.8e+308',
        'maximum finite values round across exponent boundary');
      check((5e-324).toPrecision(100) ===
        '4.940656458412465441765687928682213723650598026143247644255856825006755072702087518652998363616359924e-324',
        'minimum subnormal at maximum precision');
      check((1.7976931348623157e308).toPrecision(100) ===
        '1.797693134862315708145274237317043567980705675258449965989174768031572607800285387605895586327668782e+308',
        'maximum finite value at maximum precision');
      check((9.999999999999997e-7).toPrecision(1) === '0.000001' &&
        (9.999999999999997e-7).toPrecision(16) === '9.999999999999997e-7' &&
        (9.999999999999997e-7).toPrecision(17) === '9.9999999999999974e-7' &&
        (9.999999999999997e-7).toPrecision(100) ===
          '9.999999999999997429898750123111739185333135537803173065185546875000000000000000000000000000000000000e-7',
        'values immediately below a decimal power');
      check((1e-6).toPrecision(17) === '9.9999999999999995e-7' &&
        (1.0000000000000002e-6).toPrecision(1) === '0.000001' &&
        (1.0000000000000002e-6).toPrecision(16) === '0.000001000000000000000' &&
        (1.0000000000000002e-6).toPrecision(17) === '0.0000010000000000000002' &&
        (1.0000000000000002e-6).toPrecision(100) ===
          '0.000001000000000000000166506348639461343452694563893601298332214355468750000000000000000000000000000000000',
        'values immediately above a decimal power');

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
