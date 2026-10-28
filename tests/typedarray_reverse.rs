use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn typedarray_reverse_mutates_views_and_preserves_element_kinds() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('TypedArray.reverse: ' + message); }
      function throwsTypeError(f) { try { f(); } catch (e) { return e instanceof TypeError; } return false; }

      var method = Uint8Array.prototype.reverse;
      var descriptor = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), 'reverse');
      check(method.name === 'reverse' && method.length === 0, 'function metadata');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'property descriptor');
      check(throwsTypeError(function() { method.call({}); }), 'incompatible receiver');
      check(throwsTypeError(function() { new method(); }), 'not a constructor');

      var bytes = new Uint8Array([1, 2, 3, 4]);
      check(bytes.reverse() === bytes, 'returns receiver');
      check(bytes[0] === 4 && bytes[1] === 3 && bytes[2] === 2 && bytes[3] === 1, 'even length');
      var odd = new Uint8Array([7, 8, 9]); odd.reverse();
      check(odd[0] === 9 && odd[1] === 8 && odd[2] === 7, 'odd length');
      check(new Uint8Array(0).reverse().length === 0 && new Uint8Array([5]).reverse()[0] === 5, 'empty and singleton');

      var backing = new Uint8Array([10, 20, 30, 40, 50]);
      var sub = new Uint8Array(backing.buffer, 1, 3);
      check(sub.reverse() === sub, 'subview returns itself');
      check(backing[0] === 10 && backing[1] === 40 && backing[2] === 30 && backing[3] === 20 && backing[4] === 50,
            'reverses only the viewed byte range');

      var signed = new Int16Array([-2, 0x1234, 7]); signed.reverse();
      check(signed[0] === 7 && signed[1] === 0x1234 && signed[2] === -2, 'signed multibyte elements');
      var floats = new Float32Array([NaN, -0, Infinity]); floats.reverse();
      check(floats[0] === Infinity && Object.is(floats[1], -0) && floats[2] !== floats[2], 'floating point values');
      var nanBuffer = new ArrayBuffer(16), nanView = new DataView(nanBuffer);
      var nanBits1 = 0x7ff8123456789abcn, nanBits2 = 0xfff923456789abcdn;
      nanView.setBigUint64(0, nanBits1, true); nanView.setBigUint64(8, nanBits2, true);
      new Float64Array(nanBuffer).reverse();
      check(nanView.getBigUint64(0, true) === nanBits2 && nanView.getBigUint64(8, true) === nanBits1,
            'preserves exact NaN payloads while reversing');
      var bigints = new BigInt64Array([1n, -2n]); bigints.reverse();
      check(bigints[0] === -2n && bigints[1] === 1n, 'BigInt values');

      var resizable = new ArrayBuffer(4, {maxByteLength: 8});
      var fixed = new Uint16Array(resizable, 0, 2);
      var raw = new Uint8Array(resizable);
      fixed.set([11, 22]); resizable.resize(1);
      check(throwsTypeError(function() { fixed.reverse(); }), 'out of bounds view');
      check(raw[0] === 11, 'out of bounds rejection does not mutate surviving bytes');
      resizable.resize(4);
      check(fixed[0] === 11 && fixed[1] === 0, 'regrowth zero-fills bytes discarded by shrink');
      print('TypedArray.reverse ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "TypedArray.reverse ok\n"
    );
}
