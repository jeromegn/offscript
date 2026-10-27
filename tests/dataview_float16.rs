use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn float16_views_round_exactly_and_preserve_dataview_ordering() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('DataView Float16 ' + step); }
      function throwsType(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      function throwsRange(fn) { try { fn(); } catch (e) { return e instanceof RangeError; } return false; }
      var view = new DataView(new ArrayBuffer(16));
      check(DataView.prototype.getFloat16.name === 'getFloat16' && DataView.prototype.getFloat16.length === 1);
      check(DataView.prototype.setFloat16.name === 'setFloat16' && DataView.prototype.setFloat16.length === 2);
      var descriptor = Object.getOwnPropertyDescriptor(DataView.prototype, 'setFloat16');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable);
      check(view.setFloat16(0, 1) === undefined && view.getUint16(0) === 0x3c00 && view.getFloat16(0) === 1);
      view.setFloat16(0, -2, true);
      check(view.getUint16(0, true) === 0xc000 && view.getFloat16(0, true) === -2);
      view.setFloat16(0, 5.960464477539063e-8);
      check(view.getUint16(0) === 1 && view.getFloat16(0) === 5.960464477539063e-8);
      view.setFloat16(0, 2.9802322387695312e-8);
      check(view.getUint16(0) === 0); // half-way to the smallest subnormal rounds to even zero
      view.setFloat16(0, -0);
      check(Object.is(view.getFloat16(0), -0) && view.getUint16(0) === 0x8000);
      view.setFloat16(0, -(2 ** -25));
      check(Object.is(view.getFloat16(0), -0) && view.getUint16(0) === 0x8000);
      view.setFloat16(0, -(3 * 2 ** -25));
      check(view.getUint16(0) === 0x8002 && view.getFloat16(0) === -(2 ** -23));
      view.setFloat16(0, 2 ** -14 - 3 * 2 ** -26);
      check(view.getUint16(0) === 0x03ff); // below the subnormal/normal midpoint
      view.setFloat16(0, 2 ** -14 - 2 ** -26);
      check(view.getUint16(0) === 0x0400); // above the subnormal/normal midpoint
      view.setFloat16(0, 1 + 2 ** -11);
      check(view.getUint16(0) === 0x3c00); // ties to even
      view.setFloat16(0, 1 + 3 * 2 ** -11);
      check(view.getUint16(0) === 0x3c02);
      view.setFloat16(0, 65504);
      check(view.getUint16(0) === 0x7bff && view.getFloat16(0) === 65504);
      view.setFloat16(0, 65520);
      check(view.getUint16(0) === 0x7c00 && view.getFloat16(0) === Infinity);
      view.setFloat16(0, 65519.999);
      check(view.getUint16(0) === 0x7bff);
      view.setFloat16(0, 65520.001);
      check(view.getUint16(0) === 0x7c00);
      view.setFloat16(0, -Infinity, true);
      check(view.getUint16(0, true) === 0xfc00 && view.getFloat16(0, true) === -Infinity);
      view.setFloat16(0, NaN);
      check(view.getFloat16(0) !== view.getFloat16(0));
      view.setUint16(0, 0x0001); check(view.getFloat16(0) === 5.960464477539063e-8);
      view.setUint16(0, 0x7c01); check(view.getFloat16(0) !== view.getFloat16(0));

      var order = '';
      var offset = { valueOf: function() { order += 'i'; return 15; } };
      var value = { valueOf: function() { order += 'v'; return 42; } };
      var little = { valueOf: function() { order += 'l'; return true; } };
      check(throwsRange(function() { view.setFloat16(offset, value, little); }) && order === 'iv');
      order = '';
      offset = { valueOf: function() { order += 'i'; return -1; } };
      check(throwsRange(function() { view.setFloat16(offset, value, little); }) && order === 'i');
      order = '';
      check(throwsType(function() { DataView.prototype.getFloat16.call({}, { valueOf: function() { order += 'i'; return 0; } }); }) && order === '');
      check(throwsType(function() { DataView.prototype.setFloat16.call({}, 0, { valueOf: function() { order += 'v'; return 1; } }); }) && order === '');
      check(throwsType(function() { new DataView.prototype.getFloat16(0); }));
      var resizable = new ArrayBuffer(4, { maxByteLength: 8 }), tracking = new DataView(resizable, 0);
      var shrink = { valueOf: function() { resizable.resize(1); return 0; } };
      check(throwsRange(function() { tracking.setFloat16(shrink, 1); }));
      var resizableValue = new ArrayBuffer(4, { maxByteLength: 8 }), valueTracking = new DataView(resizableValue, 0);
      var shrinkDuringValue = { valueOf: function() { resizableValue.resize(1); return 1; } };
      check(throwsRange(function() { valueTracking.setFloat16(0, shrinkDuringValue); }));
      print('dataview float16 ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "dataview float16 ok\n"
        );
    }
}
