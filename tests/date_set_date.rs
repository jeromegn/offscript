use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn date_day_setters_normalize_fields_and_preserve_saved_time_semantics() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Date day setter: ' + message); }
      var local = Date.prototype.setDate, utc = Date.prototype.setUTCDate;
      check(local !== utc && local.name === 'setDate' && utc.name === 'setUTCDate' &&
        local.length === 1 && utc.length === 1 &&
        !Object.prototype.hasOwnProperty.call(local, 'prototype') &&
        !Object.prototype.hasOwnProperty.call(utc, 'prototype'), 'separate method metadata and nonconstructibility');
      var ld = Object.getOwnPropertyDescriptor(Date.prototype, 'setDate');
      var ud = Object.getOwnPropertyDescriptor(Date.prototype, 'setUTCDate');
      check(ld.writable && !ld.enumerable && ld.configurable && ud.writable && !ud.enumerable && ud.configurable,
        'standard method descriptors');
      var date = new Date(Date.UTC(2020, 0, 31, 12, 34, 56, 789));
      check(date.setUTCDate(32) === date.getTime() && date.toISOString() === '2020-02-01T12:34:56.789Z',
        'normalizes day overflow and preserves time');
      check(date.setDate(0) === date.getTime() && date.toISOString() === '2020-01-31T12:34:56.789Z',
        'normalizes day underflow');
      check(Number.isNaN(date.setUTCDate(undefined)) && Number.isNaN(date.getTime()), 'undefined converts to NaN');
      check(Number.isNaN(new Date(0).setDate()) && Number.isNaN(new Date(0).setUTCDate(undefined)),
        'required date argument converts undefined to NaN');
      var invalid = new Date(NaN);
      check(Number.isNaN(invalid.setUTCDate(1)) && Number.isNaN(invalid.getTime()), 'invalid Date is not recovered');
      var touched = 0;
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      check(throwsTypeError(function () { local.call({}, { valueOf: function () { touched++; return 1; } }); }) && touched === 0,
        'brand check precedes date coercion');
      var hint = '', ordered = new Date(Date.UTC(2020, 0, 1));
      check(ordered.setUTCDate({ [Symbol.toPrimitive]: function (kind) { hint = kind; return 2; } }) ===
        Date.UTC(2020, 0, 2) && hint === 'number', 'uses ToNumber and its number hint');
      var thrown = {}, caught = false;
      var unchanged = new Date(456);
      try { unchanged.setDate({ [Symbol.toPrimitive]: function () { throw thrown; } }); }
      catch (error) { caught = error === thrown; }
      check(caught && unchanged.getTime() === 456, 'abrupt conversion propagates without mutation');
      var reentrant = new Date(Date.UTC(2020, 0, 31, 12, 34));
      reentrant.setUTCDate({ [Symbol.toPrimitive]: function () { reentrant.setTime(0); return 1; } });
      check(reentrant.toISOString() === '2020-01-01T12:34:00.000Z', 'valid setter uses saved fields after reentrant mutation');
      var invalidSavedTime = new Date(NaN), invalidResult;
      invalidResult = invalidSavedTime.setUTCDate({ [Symbol.toPrimitive]: function () { invalidSavedTime.setTime(0); return 1; } });
      check(Number.isNaN(invalidResult) && invalidSavedTime.getTime() === 0,
        'invalid saved time returns NaN without overwriting a reentrant repair');
      var boundary = new Date(8640000000000000);
      check(Number.isNaN(boundary.setUTCDate(14)) && Number.isNaN(boundary.getTime()), 'clips beyond TimeClip boundary');
      var negative = new Date(-1);
      check(negative.setUTCDate(30) === negative.getTime() && negative.toISOString() === '1969-12-30T23:59:59.999Z',
        'normalizes dates before epoch');
      var oldFloor = Math.floor, captured;
      try { Math.floor = function () { throw new Error('mutable floor used'); }; captured = new Date(-1).setUTCDate(31); }
      finally { Math.floor = oldFloor; }
      check(captured === -1, 'uses captured floor with negative timestamps');
      print('Date day setters ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date day setters ok\n");
}
