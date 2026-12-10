use offscript::{compile_javascript, execute_javascript};

#[test]
fn date_get_year_preserves_annex_b_time_and_brand_semantics() {
    let source = r#"
      // These checks assume local time is UTC: pin the zone (docs/date-local-time.md).
      if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) { JAWSM.hostLocalZonePush(85); JAWSM.hostLocalZonePush(84); JAWSM.hostLocalZonePush(67); JAWSM.hostLocalZoneSelect(); }
      function check(value, message) { if (!value) throw new Error('Date.getYear: ' + message); }
      var method = Date.prototype.getYear;
      var descriptor = Object.getOwnPropertyDescriptor(Date.prototype, 'getYear');
      check(typeof method === 'function' && method.name === 'getYear' && method.length === 0,
        'method metadata');
      check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), 'method is not constructible');
      check(descriptor.value === method && descriptor.writable && !descriptor.enumerable && descriptor.configurable,
        'method descriptor');
      check(new Date(0).getYear() === 70, 'epoch year');
      check(new Date(-1).getYear() === 69, 'year before epoch');
      check(new Date({}).getYear() !== new Date({}).getYear(), 'invalid date returns NaN');
      var oldGetFullYear = Date.prototype.getFullYear;
      try {
        Date.prototype.getFullYear = function () { throw new Error('getYear consulted mutable getFullYear'); };
        check(method.call(new Date(0)) === 70, 'uses the internal time value directly');
      } finally {
        Date.prototype.getFullYear = oldGetFullYear;
      }
      var threw = false;
      try { method.call({}); } catch (error) { threw = error instanceof TypeError; }
      check(threw, 'rejects unbranded receivers');
      print('Date.getYear ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Date.getYear ok\n"
    );
}
