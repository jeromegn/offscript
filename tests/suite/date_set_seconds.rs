use offscript::{compile_javascript, execute_javascript};

#[test]
fn date_second_setters_preserve_arity_coercion_order_and_saved_time() {
    let source = r#"
      // These checks assume local time is UTC: pin the zone (docs/date-local-time.md).
      if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) { JAWSM.hostLocalZonePush(85); JAWSM.hostLocalZonePush(84); JAWSM.hostLocalZonePush(67); JAWSM.hostLocalZoneSelect(); }
      function check(value, message) { if (!value) throw new Error('Date second setter: ' + message); }
      var local = Date.prototype.setSeconds, utc = Date.prototype.setUTCSeconds;
      check(local !== utc && local.name === 'setSeconds' && utc.name === 'setUTCSeconds' &&
        local.length === 2 && utc.length === 2 &&
        !Object.prototype.hasOwnProperty.call(local, 'prototype') &&
        !Object.prototype.hasOwnProperty.call(utc, 'prototype'), 'separate method metadata/nonconstructibility');
      var ld = Object.getOwnPropertyDescriptor(Date.prototype, 'setSeconds');
      var ud = Object.getOwnPropertyDescriptor(Date.prototype, 'setUTCSeconds');
      check(ld.writable && !ld.enumerable && ld.configurable && ud.writable && !ud.enumerable && ud.configurable,
        'standard method descriptors');
      var date = new Date(Date.UTC(2020, 0, 1, 12, 34, 56, 789));
      check(date.setUTCSeconds(61) === Date.UTC(2020, 0, 1, 12, 35, 1, 789) &&
        date.toISOString() === '2020-01-01T12:35:01.789Z', 'normalizes seconds and preserves omitted milliseconds');
      check(date.setSeconds(8, 5) === Date.UTC(2020, 0, 1, 12, 35, 8, 5) &&
        date.toISOString() === '2020-01-01T12:35:08.005Z', 'sets both supplied fields');
      check(Number.isNaN(date.setUTCSeconds(10, undefined)) && Number.isNaN(date.getTime()),
        'explicit undefined milliseconds converts to NaN');
      check(Number.isNaN(new Date(0).setSeconds()) && Number.isNaN(new Date(0).setUTCSeconds(undefined)),
        'required seconds argument converts undefined to NaN');
      var invalid = new Date(NaN);
      check(Number.isNaN(invalid.setUTCSeconds(1)) && Number.isNaN(invalid.getTime()), 'invalid Date is not recovered');
      var touched = 0;
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      check(throwsTypeError(function () { local.call({}, { valueOf: function () { touched++; return 1; } }); }) && touched === 0,
        'brand check precedes coercion');
      var trace = '', ordered = new Date(Date.UTC(2020, 0, 1, 12, 34));
      ordered.setUTCSeconds(
        { [Symbol.toPrimitive]: function (hint) { trace += 's' + hint; return 58; } },
        { [Symbol.toPrimitive]: function (hint) { trace += 'm' + hint; return 7; } });
      check(trace === 'snumbermnumber' && ordered.toISOString() === '2020-01-01T12:34:58.007Z',
        'converts supplied fields in order with number hint');
      trace = '';
      var nanFirst = new Date(0);
      nanFirst.setUTCSeconds(NaN, { valueOf: function () { trace += 'm'; return 1; } });
      check(trace === 'm' && Number.isNaN(nanFirst.getTime()), 'converts later milliseconds after NaN seconds');
      var thrown = {}, later = false, caught = false;
      try { new Date(0).setSeconds({ valueOf: function () { throw thrown; } },
        { valueOf: function () { later = true; return 1; } }); }
      catch (error) { caught = error === thrown; }
      check(caught && !later, 'abrupt seconds conversion prevents later milliseconds');
      var validReentrant = new Date(Date.UTC(2020, 0, 1, 12, 34, 56, 789));
      validReentrant.setUTCSeconds(
        { [Symbol.toPrimitive]: function () { validReentrant.setTime(0); return 58; } },
        { [Symbol.toPrimitive]: function () { return 5; } });
      check(validReentrant.toISOString() === '2020-01-01T12:34:58.005Z',
        'valid setter uses saved fields after reentrant mutation');
      var invalidSavedTime = new Date(NaN), invalidTrace = '', invalidResult;
      invalidResult = invalidSavedTime.setUTCSeconds(
        { [Symbol.toPrimitive]: function () { invalidSavedTime.setTime(0); invalidTrace += 's'; return 1; } },
        { [Symbol.toPrimitive]: function () { invalidTrace += 'm'; return 2; } });
      check(Number.isNaN(invalidResult) && invalidSavedTime.getTime() === 0 && invalidTrace === 'sm',
        'invalid saved time returns NaN after coercion without overwriting reentrant repair');
      var max = new Date(8640000000000000);
      check(max.setUTCSeconds(0, 0) === 8640000000000000, 'accepts exact positive TimeClip boundary');
      check(Number.isNaN(max.setUTCSeconds(0, 1)) && Number.isNaN(max.getTime()), 'clips just beyond positive boundary');
      var min = new Date(-8640000000000000);
      check(min.setSeconds(0, 0) === -8640000000000000, 'accepts exact negative TimeClip boundary');
      check(Number.isNaN(min.setSeconds(-1, 0)) && Number.isNaN(min.getTime()), 'clips just beyond negative boundary');
      var negative = new Date(-1);
      check(negative.setUTCSeconds(58, 0) === -2000 && negative.toISOString() === '1969-12-31T23:59:58.000Z',
        'handles negative timestamps');
      var oldFloor = Math.floor, captured;
      try { Math.floor = function () { throw new Error('mutable floor used'); }; captured = new Date(-1).setUTCSeconds(59); }
      finally { Math.floor = oldFloor; }
      check(captured === -1, 'uses captured floor intrinsic');
      print('Date second setters ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date second setters ok\n");
}
