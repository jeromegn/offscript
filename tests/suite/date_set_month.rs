use offscript::{compile_javascript, execute_javascript};

#[test]
fn date_month_setters_preserve_arity_coercion_order_and_utc_fields() {
    let source = r#"
      // These checks assume local time is UTC: pin the zone (docs/date-local-time.md).
      if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) { JAWSM.hostLocalZonePush(85); JAWSM.hostLocalZonePush(84); JAWSM.hostLocalZonePush(67); JAWSM.hostLocalZoneSelect(); }
      function check(value, message) { if (!value) throw new Error('Date month setter: ' + message); }
      var local = Date.prototype.setMonth, utc = Date.prototype.setUTCMonth;
      check(local !== utc && local.name === 'setMonth' && utc.name === 'setUTCMonth' &&
        local.length === 2 && utc.length === 2 &&
        !Object.prototype.hasOwnProperty.call(local, 'prototype') &&
        !Object.prototype.hasOwnProperty.call(utc, 'prototype'), 'separate method metadata and nonconstructibility');
      var ld = Object.getOwnPropertyDescriptor(Date.prototype, 'setMonth');
      var ud = Object.getOwnPropertyDescriptor(Date.prototype, 'setUTCMonth');
      check(ld.writable && !ld.enumerable && ld.configurable && ud.writable && !ud.enumerable && ud.configurable,
        'standard method descriptors');
      var date = new Date(Date.UTC(2020, 0, 31, 12, 34, 56, 789));
      check(date.setUTCMonth(1) === date.getTime() && date.toISOString() === '2020-03-02T12:34:56.789Z',
        'normalizes day overflow and retains time');
      date.setTime(Date.UTC(2021, 0, 31, 1, 2, 3, 4));
      check(date.setMonth(1) === date.getTime() && date.toISOString() === '2021-03-03T01:02:03.004Z',
        'non-leap February overflow');
      check(date.setUTCMonth(12) === date.getTime() && date.toISOString() === '2022-01-03T01:02:03.004Z',
        'normalizes month overflow');
      check(date.setMonth(-1, 1) === date.getTime() && date.toISOString() === '2021-12-01T01:02:03.004Z',
        'normalizes negative month with explicit date');
      var saved = new Date(Date.UTC(2020, 4, 17, 6, 7, 8, 9));
      check(saved.setMonth(0) === saved.getTime() && saved.toISOString() === '2020-01-17T06:07:08.009Z',
        'omitted date uses current day');
      check(Number.isNaN(saved.setMonth(0, undefined)) && Number.isNaN(saved.getTime()),
        'explicit undefined date converts to NaN');
      check(Number.isNaN(new Date(0).setMonth()) && Number.isNaN(new Date(0).setUTCMonth(undefined)),
        'required month converts undefined to NaN');
      var invalid = new Date(NaN);
      check(Number.isNaN(invalid.setUTCMonth(0)) && Number.isNaN(invalid.getTime()), 'invalid Date is not recovered');
      var invalidSavedTime = new Date(NaN), invalidTrace = '';
      var invalidResult = invalidSavedTime.setUTCMonth(
        { [Symbol.toPrimitive]: function () { invalidSavedTime.setTime(0); invalidTrace += 'm'; return 1; } },
        { [Symbol.toPrimitive]: function () { invalidTrace += 'd'; return 2; } });
      check(Number.isNaN(invalidResult) && invalidSavedTime.getTime() === 0 && invalidTrace === 'md',
        'invalid saved time returns NaN after conversions without overwriting a reentrant repair');
      var boundary = new Date(8640000000000000);
      check(Number.isNaN(boundary.setUTCMonth(8, 14)) && Number.isNaN(boundary.getTime()), 'clips beyond TimeClip upper bound');
      var touched = 0;
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      check(throwsTypeError(function () { local.call({}, { valueOf: function () { touched++; return 0; } }); }) && touched === 0,
        'brand check precedes month coercion');
      var trace = '', ordered = new Date(Date.UTC(2020, 0, 15));
      ordered.setUTCMonth(
        { [Symbol.toPrimitive]: function (hint) { trace += 'm' + hint; return 1; } },
        { [Symbol.toPrimitive]: function (hint) { trace += 'd' + hint; return 2; } });
      check(trace === 'mnumberdnumber' && ordered.toISOString() === '2020-02-02T00:00:00.000Z',
        'converts supplied arguments in order using number hint');
      trace = '';
      var nanFirst = new Date(0);
      nanFirst.setMonth(NaN, { valueOf: function () { trace += 'd'; return 1; } });
      check(trace === 'd' && Number.isNaN(nanFirst.getTime()), 'converts date after NaN month');
      var thrown = {}, later = false, caught = false;
      try { new Date(0).setMonth({ valueOf: function () { throw thrown; } },
        { valueOf: function () { later = true; return 1; } }); }
      catch (error) { caught = error === thrown; }
      check(caught && !later, 'abrupt month conversion stops date conversion');
      var reentrant = new Date(Date.UTC(2020, 0, 31, 12, 34));
      reentrant.setUTCMonth({ [Symbol.toPrimitive]: function () { reentrant.setTime(0); return 1; } });
      check(reentrant.toISOString() === '2020-03-02T12:34:00.000Z', 'uses saved fields after reentrant mutation');
      var oldFloor = Math.floor, captured;
      try { Math.floor = function () { throw new Error('mutable floor used'); }; captured = new Date(-1).setUTCMonth(11); }
      finally { Math.floor = oldFloor; }
      check(captured === -1, 'uses captured floor with negative timestamps');
      print('Date month setters ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date month setters ok\n");
}
