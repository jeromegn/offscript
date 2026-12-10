use offscript::{compile_javascript, execute_javascript};

#[test]
fn date_constructor_parses_strings_copies_dates_and_normalizes_fields() {
    let source = r#"
      // These checks assume local time is UTC: pin the zone (docs/date-local-time.md).
      if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) { JAWSM.hostLocalZonePush(85); JAWSM.hostLocalZonePush(84); JAWSM.hostLocalZonePush(67); JAWSM.hostLocalZoneSelect(); }
      function check(value, message) { if (!value) throw new Error('Date constructor: ' + message); }
      check(new Date().getTime() === new Date().getTime(), 'zero arguments use host time');
      check(new Date(1234.9).getTime() === 1234 && new Date(-1234.9).getTime() === -1234, 'single numeric argument clips');
      check(new Date('1970-01-01T00:00:00Z').getTime() === 0 && new Date('1970-01-01').getTime() === 0,
        'single string argument parses');
      check(new Date('not a date').getTime() !== new Date('not a date').getTime(), 'invalid string becomes invalid date');
      check(new Date(2020, 0).toISOString() === '2020-01-01T00:00:00.000Z', 'omitted calendar fields default');
      check(new Date(2020, 1, 29, 12, 34, 56, 7).toISOString() === '2020-02-29T12:34:56.007Z', 'calendar fields use UTC');
      check(new Date(99, 0, 1).toISOString() === '1999-01-01T00:00:00.000Z' &&
        new Date(0, 0, 1).toISOString() === '1900-01-01T00:00:00.000Z', 'years zero through 99 adjustment');
      check(new Date(2020, 12, 1).toISOString() === '2021-01-01T00:00:00.000Z' &&
        new Date(2020, 0, 0).toISOString() === '2019-12-31T00:00:00.000Z', 'calendar overflow normalization');
      check(new Date(2020, 0, undefined).getTime() !== new Date(2020, 0, undefined).getTime(),
        'explicit undefined is NaN');
      check(new Date(275760, 8, 13).getTime() === 8640000000000000 &&
        new Date(275760, 8, 14).getTime() !== new Date(275760, 8, 14).getTime(), 'TimeClip boundary');
      var copied = new Date(3210);
      copied.valueOf = copied.toString = function () { throw new Error('Date copy invoked a coercion hook'); };
      copied[Symbol.toPrimitive] = function () { throw new Error('Date copy invoked @@toPrimitive'); };
      check(new Date(copied).getTime() === 3210, 'Date object copies its internal time value directly');
      var trace = '', stringPrimitive = {
        [Symbol.toPrimitive]: function (hint) { trace += hint; return '1970-01-01'; }
      };
      check(new Date(stringPrimitive).getTime() === 0 && trace === 'default', 'uses default ToPrimitive before parsing strings');
      trace = '';
      var ordinary = { valueOf: function () { trace += 'v'; return {}; }, toString: function () { trace += 's'; return '1970-01-01'; } };
      check(new Date(ordinary).getTime() === 0 && trace === 'vs', 'ordinary ToPrimitive order');
      trace = '';
      var fields = [1970, 0, 1, 0];
      var fieldArgs = fields.map(function (value, index) { return { valueOf: function () { trace += index; return value; } }; });
      check(new Date(fieldArgs[0], fieldArgs[1], fieldArgs[2], fieldArgs[3]).getTime() === 0 && trace === '0123',
        'calendar arguments convert in order');
      var thrown = {}, caught = false, later = false;
      try { new Date(1970, 0, { valueOf: function () { throw thrown; } }, { valueOf: function () { later = true; return 1; } }); }
      catch (error) { caught = error === thrown; }
      check(caught && !later, 'abrupt field conversion prevents later conversion');
      var originalUTC = Date.UTC, independent;
      try { Date.UTC = function () { throw new Error('mutable Date.UTC used'); }; independent = new Date(1970, 0, 1).getTime(); }
      finally { Date.UTC = originalUTC; }
      check(independent === 0, 'constructor uses captured calendar operation');
      print('Date constructor ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date constructor ok\n");
}
