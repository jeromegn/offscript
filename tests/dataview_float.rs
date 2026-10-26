use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn floating_views_preserve_ieee_bits_endianness_and_conversion_order() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('DataView float ' + step); }
      function throwsType(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      function throwsRange(fn) { try { fn(); } catch (e) { return e instanceof RangeError; } return false; }
      var buffer = new ArrayBuffer(24), a = new DataView(buffer), b = new DataView(buffer, 2, 20);
      check(a.setFloat32(0, 1) === undefined && a.getUint32(0) === 0x3f800000);
      check(a.getFloat32(0) === 1);
      a.setFloat32(0, -0, true);
      check(a.getUint32(0, true) === 0x80000000 && 1 / a.getFloat32(0, true) === -Infinity);
      a.setFloat32(0, 1.0000000596046448);
      check(a.getFloat32(0) === 1);
      a.setFloat32(0, Infinity);
      check(a.getFloat32(0) === Infinity && a.getUint32(0) === 0x7f800000);
      a.setFloat32(0, NaN);
      check(a.getFloat32(0) !== a.getFloat32(0));
      a.setUint32(0, 1);
      check(a.getFloat32(0) === 1.401298464324817e-45);
      check(b.setFloat64(0, 1, true) === undefined && b.getFloat64(0, true) === 1);
      check(a.getUint32(2, true) === 0 && a.getUint32(6, true) === 0x3ff00000);
      b.setFloat64(0, -0);
      check(b.getUint32(0) === 0x80000000 && b.getUint32(4) === 0 && 1 / b.getFloat64(0) === -Infinity);
      b.setFloat64(0, -Infinity, true);
      check(b.getFloat64(0, true) === -Infinity);
      b.setFloat64(0, NaN);
      check(b.getFloat64(0) !== b.getFloat64(0));
      b.setUint32(0, 0); b.setUint32(4, 1);
      check(b.getFloat64(0) === 5e-324);
      check(throwsRange(function() { b.getFloat64(13); }));
      check(throwsRange(function() { b.setFloat32(18, 1); }));
      var order = '', index = { valueOf: function() { order += 'i'; return 19; } };
      var value = { valueOf: function() { order += 'v'; return 42; } };
      check(throwsRange(function() { b.setFloat64(index, value); }) && order === 'iv');
      order = '';
      index = { valueOf: function() { order += 'i'; return -1; } };
      check(throwsRange(function() { b.setFloat32(index, value); }) && order === 'i');
      order = '';
      check(throwsType(function() { DataView.prototype.getFloat64.call({}, { valueOf: function() { order += 'i'; return 0; } }); }) && order === '');
      var resizable = new ArrayBuffer(8, { maxByteLength: 16 }), view = new DataView(resizable, 0, 8);
      var shrink = { valueOf: function() { resizable.resize(2); return 0; } };
      check(throwsType(function() { view.getFloat64(shrink); }));
      resizable.resize(8);
      check(throwsType(function() { view.setFloat32(0, shrink); }));
      var large = new DataView(new ArrayBuffer(65536));
      large.setFloat64(65528, 42.125, true);
      check(large.getFloat64(65528, true) === 42.125);
      check(DataView.prototype.getFloat64.name === 'getFloat64' && DataView.prototype.getFloat64.length === 1);
      check(throwsType(function() { new DataView.prototype.setFloat32(0, 1); }));
      print('dataview float ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        ).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "dataview float ok\n");
    }
}
