use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn date_millisecond_setters_keep_saved_fields_clip_and_preserve_reentrancy() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Date millisecond setter: ' + message); }
      var local = Date.prototype.setMilliseconds, utc = Date.prototype.setUTCMilliseconds;
      check(local !== utc && local.name === 'setMilliseconds' && utc.name === 'setUTCMilliseconds' &&
        local.length === 1 && utc.length === 1 &&
        !Object.prototype.hasOwnProperty.call(local, 'prototype') &&
        !Object.prototype.hasOwnProperty.call(utc, 'prototype'), 'separate method metadata/nonconstructibility');
      var ld = Object.getOwnPropertyDescriptor(Date.prototype, 'setMilliseconds');
      var ud = Object.getOwnPropertyDescriptor(Date.prototype, 'setUTCMilliseconds');
      check(ld.writable && !ld.enumerable && ld.configurable && ud.writable && !ud.enumerable && ud.configurable,
        'standard method descriptors');
      var date = new Date(Date.UTC(2020, 0, 1, 12, 34, 56, 789));
      check(date.setUTCMilliseconds(5) === Date.UTC(2020, 0, 1, 12, 34, 56, 5) &&
        date.toISOString() === '2020-01-01T12:34:56.005Z', 'replaces only the millisecond field');
      check(date.setMilliseconds(1000) === Date.UTC(2020, 0, 1, 12, 34, 57) &&
        date.toISOString() === '2020-01-01T12:34:57.000Z', 'normalizes millisecond overflow');
      check(date.setUTCMilliseconds(-1) === Date.UTC(2020, 0, 1, 12, 34, 56, 999) &&
        date.toISOString() === '2020-01-01T12:34:56.999Z', 'normalizes negative milliseconds');
      check(Number.isNaN(date.setMilliseconds(undefined)) && Number.isNaN(date.getTime()), 'undefined converts to NaN');
      var valid = new Date(123), touched = 0;
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      check(throwsTypeError(function () { local.call({}, { valueOf: function () { touched++; return 1; } }); }) && touched === 0,
        'brand check precedes coercion');
      var thrown = {}, caught = false;
      try { valid.setMilliseconds({ [Symbol.toPrimitive]: function () { throw thrown; } }); }
      catch (error) { caught = error === thrown; }
      check(caught && valid.getTime() === 123, 'abrupt conversion leaves valid Date unchanged');
      var hint = '';
      check(valid.setMilliseconds({ [Symbol.toPrimitive]: function (kind) { hint = kind; return 4.9; } }) === 4 &&
        valid.getTime() === 4 && hint === 'number', 'uses ordered ToNumber coercion');
      check(Number.isNaN(valid.setUTCMilliseconds(Infinity)) && Number.isNaN(valid.getTime()),
        'valid Date becomes invalid for nonfinite milliseconds');
      var invalidSavedTime = new Date(NaN), invalidResult;
      invalidResult = invalidSavedTime.setUTCMilliseconds({
        [Symbol.toPrimitive]: function () { invalidSavedTime.setTime(0); return 5; }
      });
      check(Number.isNaN(invalidResult) && invalidSavedTime.getTime() === 0,
        'invalid saved time returns NaN without overwriting reentrant repair');
      var boundary = new Date(8640000000000000);
      check(Number.isNaN(boundary.setUTCMilliseconds(1)) && Number.isNaN(boundary.getTime()),
        'clips beyond upper TimeClip boundary');
      var negative = new Date(-1);
      check(negative.setUTCMilliseconds(0) === -1000 && negative.toISOString() === '1969-12-31T23:59:59.000Z',
        'handles negative timestamps');
      var oldFloor = Math.floor, captured;
      try { Math.floor = function () { throw new Error('mutable floor used'); }; captured = new Date(-1).setUTCMilliseconds(0); }
      finally { Math.floor = oldFloor; }
      check(captured === -1000, 'uses captured floor intrinsic');
      print('Date millisecond setters ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date millisecond setters ok\n");
}
