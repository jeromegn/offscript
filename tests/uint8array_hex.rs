use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn uint8array_hex_methods_match_byte_conversion_semantics() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Uint8Array hex: ' + message); }
      function throwsTypeError(callback, message) {
        var caught;
        try { callback(); } catch (error) { caught = error; }
        check(caught instanceof TypeError, message);
      }
      function throwsSyntaxError(callback, message) {
        var caught;
        try { callback(); } catch (error) { caught = error; }
        check(caught instanceof SyntaxError, message);
      }
      function same(actual, expected, message) {
        check(actual.length === expected.length, message + ' length');
        for (var i = 0; i < expected.length; i++) check(actual[i] === expected[i], message + ' byte ' + i);
      }

      var fromHex = Uint8Array.fromHex;
      var setFromHex = Uint8Array.prototype.setFromHex;
      var toHex = Uint8Array.prototype.toHex;
      check(typeof fromHex === 'function' && typeof setFromHex === 'function' && typeof toHex === 'function',
        'all three Uint8Array hex operations are installed');
      check(fromHex.name === 'fromHex' && fromHex.length === 1 &&
        setFromHex.name === 'setFromHex' && setFromHex.length === 1 &&
        toHex.name === 'toHex' && toHex.length === 0,
        'method names and arities: ' + fromHex.name + '/' + fromHex.length + ', ' +
          setFromHex.name + '/' + setFromHex.length + ', ' + toHex.name + '/' + toHex.length);
      var fromHexName = Object.getOwnPropertyDescriptor(fromHex, 'name');
      var fromHexLength = Object.getOwnPropertyDescriptor(fromHex, 'length');
      check(!fromHexName.writable && !fromHexName.enumerable && fromHexName.configurable &&
        !fromHexLength.writable && !fromHexLength.enumerable && fromHexLength.configurable,
        'function name and length descriptors');
      check(!Object.prototype.hasOwnProperty.call(fromHex, 'prototype') &&
        !Object.prototype.hasOwnProperty.call(setFromHex, 'prototype') &&
        !Object.prototype.hasOwnProperty.call(toHex, 'prototype'), 'methods are non-constructible');
      var staticDescriptor = Object.getOwnPropertyDescriptor(Uint8Array, 'fromHex');
      var setDescriptor = Object.getOwnPropertyDescriptor(Uint8Array.prototype, 'setFromHex');
      var toDescriptor = Object.getOwnPropertyDescriptor(Uint8Array.prototype, 'toHex');
      check(staticDescriptor.value === fromHex && staticDescriptor.writable && !staticDescriptor.enumerable &&
        staticDescriptor.configurable, 'fromHex descriptor');
      check(setDescriptor.value === setFromHex && setDescriptor.writable && !setDescriptor.enumerable &&
        setDescriptor.configurable, 'setFromHex descriptor');
      check(toDescriptor.value === toHex && toDescriptor.writable && !toDescriptor.enumerable &&
        toDescriptor.configurable, 'toHex descriptor');

      var originalSetFromBase64 = Uint8Array.prototype.setFromBase64;
      Uint8Array.prototype.setFromBase64 = function() { throw new Error('replacement called'); };
      check(new Uint8Array([171]).toHex() === 'ab', 'native validation does not look up setFromBase64');
      Uint8Array.prototype.setFromBase64 = originalSetFromBase64;

      var decoded = fromHex('666f6F626172');
      check(Object.getPrototypeOf(decoded) === Uint8Array.prototype && decoded.buffer.byteLength === 6,
        'fromHex returns a fresh Uint8Array of exact length');
      same(decoded, [102, 111, 111, 98, 97, 114], 'fromHex handles upper and lower case');
      same(fromHex(''), [], 'empty input');
      same(fromHex.call({}, '61'), [97], 'static fromHex ignores its receiver');
      var coercions = 0;
      var nonString = { toString:function() { coercions++; return '61'; } };
      throwsTypeError(function() { fromHex(nonString); }, 'fromHex rejects non-strings');
      check(coercions === 0, 'fromHex does not coerce its input');
      throwsSyntaxError(function() { fromHex('a'); }, 'odd-length input errors');
      throwsSyntaxError(function() { fromHex('a-'); }, 'invalid input errors');

      var base = new Uint8Array([255, 255, 255, 255, 255, 255]);
      var sub = base.subarray(2, 5);
      var result = sub.setFromHex('aAbBcCdd');
      check(result.read === 6 && result.written === 3, 'setFromHex returns read/written counts and truncates');
      same(base, [255, 255, 170, 187, 204, 255], 'setFromHex honors the view byte offset');
      same(sub, [170, 187, 204], 'subarray contents');
      result = sub.setFromHex('');
      check(result.read === 0 && result.written === 0, 'empty setFromHex input');

      var partial = new Uint8Array([255, 255, 255]);
      throwsSyntaxError(function() { partial.setFromHex('aaag'); }, 'invalid suffix throws');
      same(partial, [170, 255, 255], 'valid prefix writes before invalid suffix');
      var untouched = new Uint8Array([255]);
      throwsSyntaxError(function() { untouched.setFromHex('a'); }, 'odd input errors even when target is short');
      check(untouched[0] === 255, 'odd input writes nothing');
      throwsSyntaxError(function() { new Uint8Array(0).setFromHex('a'); }, 'odd input errors for an empty target');
      result = new Uint8Array(0).setFromHex('??');
      check(result.read === 0 && result.written === 0, 'empty target does not inspect an even input suffix');
      result = new Uint8Array([255]).setFromHex('aa??');
      check(result.read === 2 && result.written === 1, 'invalid suffix beyond target capacity is not read');
      throwsTypeError(function() { setFromHex.call(new Int8Array(1), 'aa'); }, 'setFromHex requires Uint8Array');
      throwsTypeError(function() { setFromHex.call({}, nonString); }, 'receiver validation precedes string coercion');
      check(coercions === 0, 'setFromHex does not coerce a rejected input');

      check(new Uint8Array([0, 1, 15, 16, 127, 128, 255]).toHex() === '00010f107f80ff',
        'toHex emits lowercase, zero-padded hex');
      check(new Uint8Array(0).toHex() === '', 'toHex handles empty view');
      throwsTypeError(function() { toHex.call(new Int8Array(1)); }, 'toHex requires Uint8Array');
      throwsTypeError(function() { toHex.call({}); }, 'toHex rejects ordinary objects');

      var longView = new Uint8Array(2050);
      for (var i = 0; i < longView.length; i++) longView[i] = i & 255;
      var longHex = longView.toHex();
      check(longHex.length === 4100 && longHex.slice(0, 8) === '00010203' &&
        longHex.slice(-8) === 'feff0001', 'toHex crosses bounded chunk boundaries');

      var setterCalls = 0;
      Object.defineProperty(Array.prototype, '0', { configurable:true, set:function() { setterCalls++; } });
      var setterProbe = new Uint8Array([171]).toHex();
      delete Array.prototype[0];
      check(setterProbe === 'ab' && setterCalls === 0, 'output chunk collection bypasses inherited setters');

      var detached = new Uint8Array([1]);
      detached.buffer.transfer();
      throwsTypeError(function() { detached.toHex(); }, 'toHex rejects detached view');
      throwsTypeError(function() { detached.setFromHex(''); }, 'setFromHex rejects detached view');
      throwsTypeError(function() { detached.setFromHex(nonString); }, 'detached receiver validation precedes input validation');
      check(coercions === 0, 'detached receiver does not coerce input');

      var resizable = new ArrayBuffer(4, {maxByteLength:4});
      var outOfBounds = new Uint8Array(resizable, 2, 2);
      resizable.resize(1);
      throwsTypeError(function() { outOfBounds.toHex(); }, 'toHex rejects an out-of-bounds view');
      throwsTypeError(function() { outOfBounds.setFromHex(''); }, 'setFromHex rejects an out-of-bounds view');
      print('Uint8Array hex ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Uint8Array hex ok\n"
    );
}
