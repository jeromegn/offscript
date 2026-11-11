use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn date_string_methods_format_utc_roundtrip_and_callable_date_ignores_arguments() {
    let source = r#"
      if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) { JAWSM.hostLocalZonePush(85); JAWSM.hostLocalZonePush(84); JAWSM.hostLocalZonePush(67); JAWSM.hostLocalZoneSelect(); }
      function check(value, message) { if (!value) throw new Error('Date strings: ' + message); }
      var utc = Date.prototype.toUTCString, local = Date.prototype.toString;
      check(utc.name === 'toUTCString' && utc.length === 0 && local.name === 'toString' && local.length === 0,
        'method metadata');
      var utcDescriptor = Object.getOwnPropertyDescriptor(Date.prototype, 'toUTCString');
      var localDescriptor = Object.getOwnPropertyDescriptor(Date.prototype, 'toString');
      check(utcDescriptor.writable && !utcDescriptor.enumerable && utcDescriptor.configurable &&
        localDescriptor.writable && !localDescriptor.enumerable && localDescriptor.configurable, 'method descriptors');
      var epoch = new Date(0);
      check(epoch.toUTCString() === 'Thu, 01 Jan 1970 00:00:00 GMT', 'UTC string format');
      check(epoch.toString() === 'Thu Jan 01 1970 00:00:00 GMT+0000 (UTC)', 'UTC-only local string format');
      var leap = new Date(Date.UTC(2020, 1, 29, 12, 34, 56));
      check(Date.parse(leap.toUTCString()) === leap.getTime() && Date.parse(leap.toString()) === leap.getTime(),
        'Date.parse roundtrips zero-millisecond strings');
      var expanded = new Date(8640000000000000);
      check(expanded.toUTCString() === 'Sat, 13 Sep 275760 00:00:00 GMT' &&
        expanded.toString() === 'Sat Sep 13 275760 00:00:00 GMT+0000 (UTC)', 'positive boundary year has no plus sign');
      check(Date.parse(expanded.toUTCString()) === expanded.getTime() && Date.parse(expanded.toString()) === expanded.getTime(),
        'expanded output roundtrip');
      var negativeExpanded = new Date(-8640000000000000);
      check(Date.parse(negativeExpanded.toUTCString()) === negativeExpanded.getTime() &&
        Date.parse(negativeExpanded.toString()) === negativeExpanded.getTime() &&
        negativeExpanded.toUTCString().indexOf('-271821') !== -1, 'negative boundary output roundtrip');
      var negativeYear = new Date(-62198755200000), positiveFiveDigitYear = new Date(253402300800000);
      check(negativeYear.toUTCString().indexOf('-0001') !== -1 && negativeYear.toUTCString().indexOf('-000001') === -1 &&
        negativeYear.toString().indexOf('-0001') !== -1 && Date.parse(negativeYear.toUTCString()) === negativeYear.getTime() &&
        Date.parse(negativeYear.toString()) === negativeYear.getTime(), 'negative years use a four digit minimum');
      check(positiveFiveDigitYear.toUTCString().indexOf(' 10000 ') !== -1 &&
        positiveFiveDigitYear.toUTCString().indexOf('+10000') === -1 &&
        positiveFiveDigitYear.toString().indexOf(' 10000 ') !== -1 &&
        Date.parse(positiveFiveDigitYear.toUTCString()) === positiveFiveDigitYear.getTime() &&
        Date.parse(positiveFiveDigitYear.toString()) === positiveFiveDigitYear.getTime(), 'positive years have no plus sign');
      var invalid = new Date(NaN);
      check(invalid.toUTCString() === 'Invalid Date' && invalid.toString() === 'Invalid Date', 'invalid Date output');
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      check(throwsTypeError(function () { utc.call({}); }) && throwsTypeError(function () { local.call(Object.create(Date.prototype)); }),
        'methods reject unbranded receivers');
      var oldFloor = Math.floor, oldCharCodeAt = String.prototype.charCodeAt, captured;
      try {
        Math.floor = function () { throw new Error('mutable floor used'); };
        String.prototype.charCodeAt = function () { throw new Error('mutable charCodeAt used'); };
        captured = new Date(0).toString() + '|' + Date.parse('Thu, 01 Jan 1970 00:00:00 GMT');
      } finally { Math.floor = oldFloor; String.prototype.charCodeAt = oldCharCodeAt; }
      check(captured === 'Thu Jan 01 1970 00:00:00 GMT+0000 (UTC)|0', 'formatting and parser use captured intrinsics');
      var before = Date.now(), callable = Date(Symbol('ignored'), { valueOf: function () { throw new Error('argument touched'); } }), after = Date.now();
      var callableTime = Date.parse(callable);
      check(typeof callable === 'string' && callable.indexOf('GMT+0000 (UTC)') !== -1 &&
        callableTime >= before - 1000 && callableTime <= after + 1000, 'Date() ignores arguments and formats current time');
      check(typeof Date(Symbol('ignored')) === 'string', 'call form ignores all arguments');
      print('Date string methods ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date string methods ok\n");
}
