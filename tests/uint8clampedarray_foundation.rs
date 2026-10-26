use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn clamped_byte_views_round_ties_to_even_and_share_storage() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('Uint8ClampedArray ' + step); }
      function typeError(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      var a = new Uint8ClampedArray([NaN, -Infinity, -2, -0, 0.49, 0.5, 0.51, 1.5, 2.5, 3.5, 254.5, 254.51, 255, 300, Infinity]);
      check(a[0] === 0 && a[1] === 0 && a[2] === 0 && a[3] === 0 && a[4] === 0 && a[5] === 0 && a[6] === 1);
      check(a[7] === 2 && a[8] === 2 && a[9] === 4 && a[10] === 254 && a[11] === 255 && a[12] === 255 && a[13] === 255 && a[14] === 255);
      check(a instanceof Uint8ClampedArray && !(a instanceof Uint8Array) && !(a instanceof Int8Array));
      check(Object.prototype.toString.call(a) === '[object Uint8ClampedArray]' && ArrayBuffer.isView(a));
      check(Uint8ClampedArray.name === 'Uint8ClampedArray' && Uint8ClampedArray.length === 3 && Uint8ClampedArray.BYTES_PER_ELEMENT === 1);
      check(Object.getPrototypeOf(Uint8ClampedArray.prototype) === Object.getPrototypeOf(Uint8Array.prototype));
      check(a.values === Uint8Array.prototype.values && a.values().next().value === 0);
      a[0] = 127.5; check(a[0] === 128); Reflect.set(a, '0', 128.5); check(a[0] === 128);
      check(Reflect.defineProperty(a, '0', {value: 129.5}) && a[0] === 130);
      check(Object.getOwnPropertyDescriptor(a, '0').value === 130);
      var signed = new Int8Array([-128,-1,0,1,127]);
      var fromSigned = new Uint8ClampedArray(signed);
      check(fromSigned[0] === 0 && fromSigned[1] === 0 && fromSigned[2] === 0 && fromSigned[3] === 1 && fromSigned[4] === 127 && fromSigned.buffer !== signed.buffer);
      var u = new Uint8Array([0,128,255]), fromUnsigned = new Uint8ClampedArray(u);
      check(fromUnsigned[0] === 0 && fromUnsigned[1] === 128 && fromUnsigned[2] === 255 && fromUnsigned.buffer !== u.buffer);
      var toSigned = new Int8Array(fromUnsigned), toUnsigned = new Uint8Array(fromUnsigned);
      check(toSigned[1] === -128 && toSigned[2] === -1 && toUnsigned[1] === 128 && toUnsigned[2] === 255);
      var buffer = new ArrayBuffer(4), c = new Uint8ClampedArray(buffer), raw = new Uint8Array(buffer), d = new DataView(buffer);
      c[0] = 256; check(raw[0] === 255 && d.getUint8(0) === 255);
      d.setUint8(1, 128); check(c[1] === 128); raw[2] = 255; check(c[2] === 255);
      var resizable = new ArrayBuffer(6, {maxByteLength: 10});
      var tracking = new Uint8ClampedArray(resizable, 1), fixed = new Uint8ClampedArray(resizable, 1, 3);
      fixed[0] = 1.5; resizable.resize(5); check(fixed.length === 3 && tracking.length === 4 && fixed[0] === 2);
      resizable.resize(2); check(fixed.length === 0 && fixed[0] === undefined && tracking.length === 1);
      resizable.resize(6); check(fixed.length === 3 && fixed[0] === 2 && tracking.length === 5);
      var calls = 0; fixed[0] = { valueOf: function() { calls++; resizable.resize(0); return 2.5; } };
      check(calls === 1 && fixed[0] === undefined); resizable.resize(6); check(fixed[0] === 0);
      fixed[99] = { valueOf: function() { calls++; return 1; } }; check(calls === 2);
      check(typeError(function() { a[0] = 1n; }) && typeError(function() { new Uint8ClampedArray([1n]); }));
      var order = ''; var src = { length: 2, 0: {valueOf: function() {order += 'a'; return 2.5;}}, 1: {valueOf: function() {order += 'b'; return 3.5;}} };
      var result = new Uint8ClampedArray(src); check(order === 'ab' && result[0] === 2 && result[1] === 4);
      if (typeof Object.hasOwn === 'function') { check(Object.hasOwn(a, '0') && !Object.hasOwn(a, '-0') && a.hasOwnProperty('0') && !a.hasOwnProperty('99')); }
      if (typeof Reflect.get === 'function') { check(Reflect.get(a, '0', {}) === 130 && Reflect.get(a, '99', {}) === undefined); }
      print('clamped foundation ok');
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
            "clamped foundation ok\n"
        );
    }
}
