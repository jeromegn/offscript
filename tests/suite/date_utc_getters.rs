use offscript::{compile_javascript, execute_javascript};

#[test]
fn date_utc_and_local_getters_share_utc_fields_and_branding() {
    let source = r#"
      // These checks assume local time is UTC: pin the zone (docs/date-local-time.md).
      if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) { JAWSM.hostLocalZonePush(85); JAWSM.hostLocalZonePush(84); JAWSM.hostLocalZonePush(67); JAWSM.hostLocalZoneSelect(); }
      function check(value, message) { if (!value) throw new Error('Date getters: ' + message); }
      var names = ['getUTCFullYear','getUTCMonth','getUTCDate','getUTCDay','getUTCHours','getUTCMinutes','getUTCSeconds','getUTCMilliseconds',
        'getFullYear','getMonth','getDate','getDay','getHours','getMinutes','getSeconds','getMilliseconds'];
      var i = 0;
      while (i < names.length) {
        var name = names[i], method = Date.prototype[name], descriptor = Object.getOwnPropertyDescriptor(Date.prototype, name);
        check(method.name === name && method.length === 0 &&
          !Object.prototype.hasOwnProperty.call(method, 'prototype'), name + ' metadata/nonconstructible');
        check(descriptor.value === method && descriptor.writable && !descriptor.enumerable && descriptor.configurable,
          name + ' descriptor');
        i++;
      }
      function fields(date) {
        return [date.getFullYear(), date.getMonth(), date.getDate(), date.getDay(), date.getHours(), date.getMinutes(), date.getSeconds(), date.getMilliseconds()].join(',');
      }
      function utcFields(date) {
        return [date.getUTCFullYear(), date.getUTCMonth(), date.getUTCDate(), date.getUTCDay(), date.getUTCHours(), date.getUTCMinutes(), date.getUTCSeconds(), date.getUTCMilliseconds()].join(',');
      }
      var epoch = new Date(0);
      check(fields(epoch) === '1970,0,1,4,0,0,0,0' && utcFields(epoch) === fields(epoch), 'epoch fields and UTC local equivalence');
      var beforeEpoch = new Date(-1);
      check(fields(beforeEpoch) === '1969,11,31,3,23,59,59,999' && utcFields(beforeEpoch) === fields(beforeEpoch),
        'negative timestamp floor and field boundaries');
      var leap = new Date(Date.UTC(2000, 1, 29, 12, 34, 56, 789));
      check(fields(leap) === '2000,1,29,2,12,34,56,789' && utcFields(leap) === fields(leap), 'leap day and all time fields');
      var min = new Date(-8640000000000000), max = new Date(8640000000000000);
      check(min.getUTCFullYear() === -271821 && min.getUTCMonth() === 3 && min.getUTCDate() === 20 &&
        max.getUTCFullYear() === 275760 && max.getUTCMonth() === 8 && max.getUTCDate() === 13,
        'TimeClip boundary dates with expanded years');
      var invalid = new Date(NaN);
      i = 0;
      while (i < names.length) {
        check(Number.isNaN(invalid[names[i]]()), names[i] + ' returns NaN for invalid Date');
        i++;
      }
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      check(throwsTypeError(function () { Date.prototype.getUTCFullYear.call({}); }) &&
        throwsTypeError(function () { Date.prototype.getMilliseconds.call(Object.create(Date.prototype)); }),
        'unbranded objects reject access');
      var oldFloor = Math.floor, captured;
      try { Math.floor = function () { throw new Error('mutable floor used'); }; captured = new Date(-1).getUTCDate(); }
      finally { Math.floor = oldFloor; }
      check(captured === 31, 'calendar math uses captured floor');
      print('Date getters ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date getters ok\n");
}
