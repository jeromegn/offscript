use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn multi_byte_integer_views_preserve_endianness_bounds_and_coercion_order() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('DataView integer ' + step); }
      function throwsType(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      function throwsRange(fn) { try { fn(); } catch (e) { return e instanceof RangeError; } return false; }
      var buffer = new ArrayBuffer(12), a = new DataView(buffer), b = new DataView(buffer, 2, 8);
      check(a.setUint32(0, 0x12345678) === undefined);
      check(a.getUint8(0) === 0x12 && a.getUint8(1) === 0x34 && a.getUint8(2) === 0x56 && a.getUint8(3) === 0x78);
      check(a.getUint32(0) === 0x12345678 && a.getUint32(0, true) === 0x78563412);
      check(b.getUint16(0) === 0x5678 && b.getUint16(0, true) === 0x7856);
      b.setInt16(1, -2, true);
      check(a.getUint8(3) === 254 && a.getUint8(4) === 255 && b.getInt16(1, true) === -2 && b.getUint16(1, true) === 65534);
      b.setUint32(2, 4294967295, true);
      check(b.getUint32(2, true) === 4294967295 && b.getInt32(2, true) === -1);
      b.setInt32(3, -2147483648);
      check(b.getInt32(3) === -2147483648 && b.getUint32(3) === 2147483648);
      b.setUint16(0, -1);
      check(b.getUint16(0) === 65535 && b.getInt16(0) === -1);
      check(throwsRange(function() { b.getUint32(5); }));
      check(throwsRange(function() { b.setInt16(8, 0); }));
      var order = '', index = { valueOf: function() { order += 'i'; return 7; } };
      var value = { valueOf: function() { order += 'v'; return 42; } };
      check(throwsRange(function() { b.setUint32(index, value); }) && order === 'iv');
      order = '';
      index = { valueOf: function() { order += 'i'; return -1; } };
      check(throwsRange(function() { b.setUint32(index, value); }) && order === 'i');
      order = '';
      check(throwsType(function() { DataView.prototype.getInt16.call({}, { valueOf: function() { order += 'i'; return 0; } }); }) && order === '');
      var resizable = new ArrayBuffer(8, { maxByteLength: 16 }), view = new DataView(resizable, 0, 8);
      var shrink = { valueOf: function() { resizable.resize(2); return 0; } };
      check(throwsType(function() { view.getInt32(shrink); }));
      resizable.resize(8);
      check(throwsType(function() { view.setInt16(0, shrink); }));
      var large = new DataView(new ArrayBuffer(65536));
      large.setUint32(65532, 0x89abcdef, true);
      check(large.getUint32(65532, true) === 0x89abcdef && large.getInt32(65532, true) === -1985229329);
      check(DataView.prototype.setUint32.name === 'setUint32' && DataView.prototype.setUint32.length === 2);
      check(throwsType(function() { new DataView.prototype.getInt32(0); }));
      print('dataview multi ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        ).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "dataview multi ok\n");
    }
}
