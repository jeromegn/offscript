use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn date_get_timezone_offset_uses_utc_and_requires_a_date_brand() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Date.getTimezoneOffset: ' + message); }
      var method = Date.prototype.getTimezoneOffset;
      check(method.name === 'getTimezoneOffset' && method.length === 0, 'metadata');
      var descriptor = Object.getOwnPropertyDescriptor(Date.prototype, 'getTimezoneOffset');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'descriptor');
      check(new Date(0).getTimezoneOffset() === 0 && new Date(-1).getTimezoneOffset() === 0 &&
        new Date(8640000000000000).getTimezoneOffset() === 0, 'UTC offset for valid time values');
      check(Number.isNaN(new Date(NaN).getTimezoneOffset()), 'invalid date returns NaN');
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      check(throwsTypeError(function () { method.call({}); }) &&
        throwsTypeError(function () { method.call(Object.create(Date.prototype)); }), 'rejects unbranded receivers');
      print('Date.getTimezoneOffset ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date.getTimezoneOffset ok\n");
}
