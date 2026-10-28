use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn date_set_time_brands_before_coercion_and_time_clips_afterward() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Date.setTime: ' + message); }
      var method = Date.prototype.setTime;
      check(method.name === 'setTime' && method.length === 1 &&
        !Object.prototype.hasOwnProperty.call(method, 'prototype'), 'metadata and nonconstructibility');
      var descriptor = Object.getOwnPropertyDescriptor(Date.prototype, 'setTime');
      check(descriptor.value === method && descriptor.writable && !descriptor.enumerable && descriptor.configurable,
        'prototype descriptor');
      var date = new Date(10);
      check(date.setTime(1234.9) === 1234 && date.getTime() === 1234, 'returns and stores clipped value');
      check(date.setTime(-1234.9) === -1234 && date.getTime() === -1234, 'truncates negative fraction toward zero');
      check(date.setTime(-0.5) === 0 && 1 / date.getTime() === Infinity, 'normalizes clipped zero to positive zero');
      check(date.setTime(8640000000000000) === 8640000000000000 &&
        date.setTime(-8640000000000000) === -8640000000000000, 'accepts both TimeClip endpoints');
      check(Number.isNaN(date.setTime(8640000000000001)) && Number.isNaN(date.getTime()), 'clips outside range to invalid Date');
      check(Number.isNaN(date.setTime(undefined)) && Number.isNaN(date.getTime()), 'undefined converts to NaN');
      check(date.setTime(5) === 5 && date.getTime() === 5, 'an invalid branded Date can be reset');
      var touched = 0, unbranded = {};
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      check(throwsTypeError(function () { method.call(unbranded, { valueOf: function () { touched++; return 5; } }); }) && touched === 0,
        'brand check precedes argument coercion');
      var hint = '', coercing = { [Symbol.toPrimitive]: function (kind) { hint = kind; return 8.9; } };
      check(date.setTime(coercing) === 8 && date.getTime() === 8 && hint === 'number', 'uses ordered ToNumber coercion');
      var trace = '', nested = { [Symbol.toPrimitive]: function (kind) { trace += kind; date.setTime(50); return 20.8; } };
      check(date.setTime(nested) === 20 && date.getTime() === 20 && trace === 'number',
        'outer write follows and replaces reentrant Date mutation');
      var thrown = {}, propagated = false;
      try { date.setTime({ [Symbol.toPrimitive]: function () { throw thrown; } }); }
      catch (error) { propagated = error === thrown; }
      check(propagated && date.getTime() === 20, 'abrupt conversion leaves the receiver unchanged');
      check(throwsTypeError(function () { date.setTime(1n); }) && date.getTime() === 20,
        'ToNumber rejects BigInt before updating');
      var oldTrunc = Math.trunc, captured;
      try { Math.trunc = function () { throw new Error('mutable trunc used'); }; captured = date.setTime(30.9); }
      finally { Math.trunc = oldTrunc; }
      check(captured === 30 && date.getTime() === 30, 'uses captured truncation intrinsic');
      check(__es.date_record_update === undefined, 'record update helper is removed before guest code runs');
      print('Date.setTime ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date.setTime ok\n");
}
