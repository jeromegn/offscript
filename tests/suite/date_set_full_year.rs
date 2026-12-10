use offscript::{compile_javascript, execute_javascript};

#[test]
fn date_full_year_setters_normalize_clip_recover_and_preserve_coercion_order() {
    let source = r#"
      // These checks assume local time is UTC: pin the zone (docs/date-local-time.md).
      if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) { JAWSM.hostLocalZonePush(85); JAWSM.hostLocalZonePush(84); JAWSM.hostLocalZonePush(67); JAWSM.hostLocalZoneSelect(); }
      function check(value, message) { if (!value) throw new Error('Date full-year setter: ' + message); }
      var local = Date.prototype.setFullYear, utc = Date.prototype.setUTCFullYear;
      check(local !== utc && local.name === 'setFullYear' && utc.name === 'setUTCFullYear' &&
        local.length === 3 && utc.length === 3 &&
        !Object.prototype.hasOwnProperty.call(local, 'prototype') &&
        !Object.prototype.hasOwnProperty.call(utc, 'prototype'), 'separate method metadata and nonconstructibility');
      var localDescriptor = Object.getOwnPropertyDescriptor(Date.prototype, 'setFullYear');
      var utcDescriptor = Object.getOwnPropertyDescriptor(Date.prototype, 'setUTCFullYear');
      check(localDescriptor.writable && !localDescriptor.enumerable && localDescriptor.configurable &&
        utcDescriptor.writable && !utcDescriptor.enumerable && utcDescriptor.configurable, 'method descriptors');
      var date = new Date(Date.UTC(2020, 1, 29, 12, 34, 56, 789));
      check(date.setUTCFullYear(2021) === date.getTime() &&
        date.toISOString() === '2021-03-01T12:34:56.789Z', 'preserves month/date/time and normalizes leap overflow');
      date = new Date(Date.UTC(2000, 5, 15, 23, 4, 5, 6));
      check(date.setFullYear(2001) === date.getTime() &&
        date.toISOString() === '2001-06-15T23:04:05.006Z', 'omitted month and date use current fields');
      check(date.setFullYear(2002, 5) === date.getTime() && date.toISOString() === '2002-06-15T23:04:05.006Z',
        'omitted date uses the current date');
      check(Number.isNaN(date.setFullYear(2002, undefined)) && Number.isNaN(date.getTime()),
        'explicit undefined month converts to NaN');
      check(Number.isNaN(date.setUTCFullYear(2002, 5, undefined)) && Number.isNaN(date.getTime()),
        'explicit undefined date converts to NaN');
      date.setTime(Date.UTC(2002, 5, 15, 23, 4, 5, 6));
      check(date.setUTCFullYear(2020, 12, 0) === date.getTime() &&
        date.toISOString() === '2020-12-31T23:04:05.006Z', 'normalizes month and date overflow');
      check(date.setUTCFullYear(99, 0, 1) === date.getTime() && date.toISOString() === '0099-01-01T23:04:05.006Z',
        'does not apply the Date constructor 0–99 adjustment');
      var invalid = new Date(NaN);
      check(invalid.setUTCFullYear(2020) === invalid.getTime() &&
        invalid.toISOString() === '2020-01-01T00:00:00.000Z', 'recovers invalid Date from epoch defaults');
      check(Number.isNaN(invalid.setFullYear(NaN)) && Number.isNaN(invalid.getTime()), 'NaN year clips to invalid');
      check(Number.isNaN(invalid.setFullYear(275760, 8, 14)) && Number.isNaN(invalid.getTime()), 'clips beyond upper boundary');
      check(invalid.setUTCFullYear(275760, 8, 13) === 8640000000000000, 'accepts exact upper boundary');
      var cancelled = new Date(0);
      check(cancelled.setUTCFullYear(1000000, -12000000, 1) === -62167219200000 &&
        cancelled.toISOString() === '0000-01-01T00:00:00.000Z', 'normalizes large finite year/month cancellation');
      check(cancelled.setFullYear(1000000000000000, -12000000000000000, 1) === -62167219200000,
        'preserves exact large finite cancellation');
      check(Number.isNaN(cancelled.setFullYear(1e308)) && Number.isNaN(cancelled.getTime()),
        'large uncancelled year overflows TimeClip to invalid');
      var negative = new Date(-1);
      check(negative.setFullYear(-1) === negative.getTime() && negative.toISOString() === '-000001-12-31T23:59:59.999Z',
        'supports negative years and negative timestamps');
      var trace = '', ordered = new Date(0);
      var result = ordered.setUTCFullYear(
        { [Symbol.toPrimitive]: function (hint) { trace += 'y' + hint; return 2000; } },
        { [Symbol.toPrimitive]: function (hint) { trace += 'm' + hint; return 1; } },
        { [Symbol.toPrimitive]: function (hint) { trace += 'd' + hint; return 2; } });
      check(result === ordered.getTime() && trace === 'ynumbermnumberdnumber' &&
        ordered.toISOString() === '2000-02-02T00:00:00.000Z', 'converts arguments in order with number hint');
      var touched = 0;
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      check(throwsTypeError(function () { local.call({}, { valueOf: function () { touched++; return 2020; } }); }) && touched === 0,
        'checks brand before coercing year');
      trace = '';
      var earlierNaN = new Date(0);
      earlierNaN.setFullYear(NaN,
        { valueOf: function () { trace += 'm'; return 0; } },
        { valueOf: function () { trace += 'd'; return 1; } });
      check(trace === 'md' && Number.isNaN(earlierNaN.getTime()), 'converts later supplied fields after NaN year');
      var thrown = {}, later = false, caught = false;
      try { new Date(0).setUTCFullYear({ valueOf: function () { throw thrown; } },
        { valueOf: function () { later = true; return 0; } }); }
      catch (error) { caught = error === thrown; }
      check(caught && !later, 'abrupt year conversion prevents later fields');
      var reentrant = new Date(Date.UTC(2000, 1, 29, 12, 34));
      reentrant.setUTCFullYear({ [Symbol.toPrimitive]: function () { reentrant.setTime(0); return 2021; } });
      check(reentrant.toISOString() === '2021-03-01T12:34:00.000Z', 'outer write uses saved fields after reentrant mutation');
      var oldFloor = Math.floor, captured;
      try { Math.floor = function () { throw new Error('mutable floor used'); }; captured = new Date(-1).setUTCFullYear(1970); }
      finally { Math.floor = oldFloor; }
      check(captured === 31535999999, 'uses captured floor while preserving December 31 and time of day');
      print('Date full-year setters ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date full-year setters ok\n");
}
