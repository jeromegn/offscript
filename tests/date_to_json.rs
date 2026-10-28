use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn date_to_json_is_generic_and_dynamically_calls_to_iso_string() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Date.toJSON: ' + message); }
      var method = Date.prototype.toJSON;
      check(method.name === 'toJSON' && method.length === 1 &&
        !Object.prototype.hasOwnProperty.call(method, 'prototype'), 'metadata and nonconstructibility');
      var descriptor = Object.getOwnPropertyDescriptor(Date.prototype, 'toJSON');
      check(descriptor.value === method && descriptor.writable && !descriptor.enumerable && descriptor.configurable,
        'standard prototype descriptor');
      check(new Date(0).toJSON() === '1970-01-01T00:00:00.000Z' && new Date(NaN).toJSON() === null,
        'valid Dates serialize and invalid Dates return null');
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      check(throwsTypeError(function () { method.call(null); }) && throwsTypeError(function () { method.call(undefined); }),
        'nullish receivers fail ToObject');
      var trace = '', generic = {
        [Symbol.toPrimitive]: function (hint) { trace += 'p:' + hint; return 5; },
        get toISOString() { trace += ':g'; return function () { trace += ':c:' + (this === generic) + ':' + arguments.length; return 'custom'; }; }
      };
      check(method.call(generic, 'key') === 'custom' && trace === 'p:number:g:c:true:0',
        'uses ordered ToPrimitive(number), then dynamically gets and calls toISOString');
      var reads = 0;
      var nonfinite = { valueOf: function () { return Infinity; }, get toISOString() { reads++; return function () { return 'wrong'; }; } };
      check(method.call(nonfinite) === null && reads === 0, 'nonfinite numeric primitive returns null before ISO lookup');
      var nanString = { valueOf: function () { return {}; }, toString: function () { return 'NaN'; },
        toISOString: function () { return 'string primitive is not a number'; } };
      check(method.call(nanString) === 'string primitive is not a number', 'non-number primitive proceeds to ISO call');
      var bigint = { [Symbol.toPrimitive]: function (hint) { check(hint === 'number', 'BigInt hint'); return 1n; },
        toISOString: function () { return 'bigint primitive proceeds'; } };
      check(method.call(bigint) === 'bigint primitive proceeds', 'BigInt primitive is not treated as nonfinite');
      var constructorHint;
      check(new Date({ [Symbol.toPrimitive]: function (hint) { constructorHint = hint; return 0; } }).getTime() === 0 &&
        constructorHint === 'default', 'Date construction still uses the default primitive hint');
      var order = '', ordinary = {
        get valueOf() { order += 'v'; return function () { order += 'V'; return {}; }; },
        get toString() { order += 's'; return function () { order += 'S'; return 0; }; },
        toISOString: function () { return 'ordered'; }
      };
      check(method.call(ordinary) === 'ordered' && order === 'vVsS', 'ordinary fallback uses number-hint method order');
      var overridden = new Date(1); overridden.toISOString = function () { return 'overridden'; };
      check(method.call(overridden) === 'overridden', 'Date method lookup is dynamic');
      var thrown = {}, propagated = false;
      var abrupt = { [Symbol.toPrimitive]: function () { throw thrown; } };
      try { method.call(abrupt); } catch (error) { propagated = error === thrown; }
      check(propagated, 'propagates ToPrimitive abrupt completion');
      print('Date.toJSON ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date.toJSON ok\n");
}
