use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn date_to_iso_string_formats_clipped_utc_dates_with_branding() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Date.toISOString: ' + message); }
      var method = Date.prototype.toISOString;
      check(method.name === 'toISOString' && method.length === 0, 'metadata');
      var descriptor = Object.getOwnPropertyDescriptor(Date.prototype, 'toISOString');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'descriptor');
      check(new Date(0).toISOString() === '1970-01-01T00:00:00.000Z', 'epoch');
      check(new Date(-1).toISOString() === '1969-12-31T23:59:59.999Z', 'negative boundary');
      check(new Date(Date.UTC(2000, 1, 29, 12, 34, 56, 7)).toISOString() === '2000-02-29T12:34:56.007Z', 'leap day and padding');
      check(new Date(-62167219200000).toISOString() === '0000-01-01T00:00:00.000Z', 'year zero');
      check(new Date(-62198755200000).toISOString() === '-000001-01-01T00:00:00.000Z', 'negative expanded year');
      check(new Date(253402300800000).toISOString() === '+010000-01-01T00:00:00.000Z', 'positive expanded year');
      check(new Date(8640000000000000).toISOString() === '+275760-09-13T00:00:00.000Z' &&
        new Date(-8640000000000000).toISOString() === '-271821-04-20T00:00:00.000Z', 'TimeClip boundaries');
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      function throwsRangeError(fn) { try { fn(); } catch (error) { return error instanceof RangeError; } return false; }
      check(throwsTypeError(function () { method.call(Object.create(Date.prototype)); }), 'rejects unbranded receiver');
      check(throwsRangeError(function () { method.call(new Date(NaN)); }), 'rejects invalid date');
      var oldFloor = Math.floor, result;
      try { Math.floor = function () { throw new Error('mutable floor used'); }; result = new Date(0).toISOString(); }
      finally { Math.floor = oldFloor; }
      check(result === '1970-01-01T00:00:00.000Z', 'captures floor intrinsic');
      print('Date.toISOString ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Date.toISOString ok\n");
}
