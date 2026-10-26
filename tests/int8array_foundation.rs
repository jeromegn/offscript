use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn int8array_shares_bytes_but_interprets_elements_as_signed() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('Int8Array ' + step); }
      function throwsType(fn) { try { fn(); } catch (e) { return e instanceof TypeError; } return false; }
      function throwsRange(fn) { try { fn(); } catch (e) { return e instanceof RangeError; } return false; }
      var a = new Int8Array([0, 127, 128, 255, -129, 256]);
      check(a.length === 6 && a.byteLength === 6 && a.byteOffset === 0 && ArrayBuffer.isView(a));
      check(a[0] === 0 && a[1] === 127 && a[2] === -128 && a[3] === -1 && a[4] === 127 && a[5] === 0);
      check(a instanceof Int8Array && !(a instanceof Uint8Array));
      check(Object.prototype.toString.call(a) === '[object Int8Array]');
      check(Object.prototype.toString.call(new Uint8Array(0)) === '[object Uint8Array]');
      check(Int8Array.name === 'Int8Array' && Int8Array.length === 3 && Int8Array.BYTES_PER_ELEMENT === 1);
      check(Object.getPrototypeOf(Int8Array.prototype) === Object.getPrototypeOf(Uint8Array.prototype));
      check(Int8Array.prototype.values === Uint8Array.prototype.values);
      var descriptor = Object.getOwnPropertyDescriptor(a, '2');
      check(descriptor.value === -128 && descriptor.writable && descriptor.enumerable && descriptor.configurable);
      check(Reflect.defineProperty(a, '2', {value: 255}) && a[2] === -1);
      check(Reflect.set(a, '1', -129) && a[1] === 127 && Reflect.set(a, '9', 1));
      check('2' in a && !('6' in a) && !('-0' in a) && !delete a[0] && delete a[6]);
      if (typeof Object.hasOwn === 'function') {
        check(a.hasOwnProperty('0') && !a.hasOwnProperty('6') && !a.hasOwnProperty('-0'));
        check(Object.hasOwn(a, '0') && !Object.hasOwn(a, '6') && !Object.hasOwn(a, '-0'));
      }
      if (typeof Reflect.get === 'function') {
        var receiver = {};
        check(Reflect.get(a, '2', receiver) === -1 && Reflect.get(a, '6', receiver) === undefined && Reflect.get(a, '-0', receiver) === undefined);
      }
      var signed = new Int8Array([-128, -1, 0, 127]);
      var unsignedCopy = new Uint8Array(signed);
      check(unsignedCopy.length === 4 && unsignedCopy[0] === 128 && unsignedCopy[1] === 255 && unsignedCopy[2] === 0 && unsignedCopy[3] === 127);
      check(unsignedCopy.buffer !== signed.buffer);
      var signedCopy = new Int8Array(unsignedCopy);
      check(signedCopy.length === 4 && signedCopy[0] === -128 && signedCopy[1] === -1 && signedCopy[3] === 127 && signedCopy.buffer !== unsignedCopy.buffer);
      var buffer = new ArrayBuffer(4), u = new Uint8Array(buffer), s = new Int8Array(buffer), d = new DataView(buffer);
      u[0] = 255; check(s[0] === -1 && d.getInt8(0) === -1);
      s[1] = -128; check(u[1] === 128 && d.getUint8(1) === 128);
      d.setUint8(2, 200); check(s[2] === -56 && u[2] === 200);
      var values = s.values(), entries = s.entries();
      check(values.next().value === -1 && values.next().value === -128 && values.next().value === -56);
      var pair = entries.next().value; check(pair[0] === 0 && pair[1] === -1);
      var sum = 0; for (var item of s) { sum += item; } check(sum === -185);
      var resizable = new ArrayBuffer(6, { maxByteLength: 10 });
      var tracking = new Int8Array(resizable, 1), fixed = new Int8Array(resizable, 1, 3);
      fixed[0] = -1; fixed[1] = -128; resizable.resize(5);
      check(fixed.length === 3 && tracking.length === 4 && fixed[0] === -1 && fixed[1] === -128);
      resizable.resize(2); check(fixed.length === 0 && fixed.byteOffset === 0 && tracking.length === 1 && fixed[0] === undefined);
      if (typeof Object.hasOwn === 'function') { check(!fixed.hasOwnProperty('0') && !Object.hasOwn(fixed, '0')); }
      if (typeof Reflect.get === 'function') { check(Reflect.get(fixed, '0') === undefined); }
      resizable.resize(6);
      check(fixed.length === 3 && fixed.byteOffset === 1 && tracking.length === 5 && fixed[0] === -1 && fixed[1] === 0);
      if (typeof Object.hasOwn === 'function') { check(fixed.hasOwnProperty('0') && Object.hasOwn(fixed, '0')); }
      if (typeof Reflect.get === 'function') { check(Reflect.get(fixed, '0') === -1); }
      var conversion = 0;
      fixed[0] = {valueOf: function() { conversion++; resizable.resize(0); return -5; }};
      check(conversion === 1 && fixed[0] === undefined);
      resizable.resize(6); check(fixed[0] === 0);
      check(throwsType(function() { Int8Array(1); }) && throwsRange(function() { new Int8Array(-1); }));
      check(throwsType(function() { a[0] = 1n; }));
      var large = new Int8Array(65536); large[65535] = -1;
      var largeCopy = new Uint8Array(large); check(largeCopy[65535] === 255 && largeCopy.buffer !== large.buffer);
      print('int8array foundation ok');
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
            "int8array foundation ok\n"
        );
    }
}
