use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn uint8array_from_and_to_base64_semantics() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('base64 methods: ' + message); }
      function same(actual, expected, message) {
        check(actual.length === expected.length, message + ' length');
        for (var i = 0; i < expected.length; i++) check(actual[i] === expected[i], message + ' at ' + i);
      }
      var vectors = [
        ['', []], ['Zg==', [102]], ['Zm8=', [102, 111]], ['Zm9v', [102, 111, 111]],
        ['Zm9vYmFy', [102, 111, 111, 98, 97, 114]],
        [' Zm\n9v \t', [102, 111, 111]], ['Zg', [102]], ['Zm8', [102, 111]]
      ];
      for (var i = 0; i < vectors.length; i++) same(Uint8Array.fromBase64(vectors[i][0]), vectors[i][1], 'decode ' + i);
      same(Uint8Array.fromBase64('x-_y', { alphabet: 'base64url' }), [199, 239, 242], 'URL alphabet');
      same(Uint8Array.fromBase64('Zm9vYg=', { lastChunkHandling: 'stop-before-partial' }), [102, 111, 111], 'partial stop');
      same(Uint8Array.fromBase64('Zh==', { lastChunkHandling: 'loose' }), [102], 'loose padding bits');
      var syntax = false;
      try { Uint8Array.fromBase64('AAAA!'); } catch (error) { syntax = error instanceof SyntaxError; }
      check(syntax, 'malformed suffix after full output still throws');
      syntax = false;
      try { Uint8Array.fromBase64('!', { lastChunkHandling: 'loose' }); } catch (error) { syntax = error instanceof SyntaxError; }
      check(syntax, 'zero-capacity malformed input still throws');
      syntax = false;
      try { Uint8Array.fromBase64('Zg', { lastChunkHandling: 'strict' }); } catch (error) { syntax = error instanceof SyntaxError; }
      check(syntax, 'strict partial chunk');

      var trace = '';
      var options = {};
      Object.defineProperty(options, 'alphabet', { get: function () { trace += 'a'; return 'base64'; } });
      Object.defineProperty(options, 'lastChunkHandling', { get: function () { trace += 'l'; return 'loose'; } });
      same(Uint8Array.fromBase64('Zg==', options), [102], 'option getters');
      check(trace === 'al', 'fromBase64 getter order');
      var coercions = 0;
      var stringLike = { toString: function () { coercions++; return 'Zg=='; } };
      var optionReads = 0;
      options = { get alphabet() { optionReads++; return 'base64'; } };
      var typeError = false;
      try { Uint8Array.fromBase64(stringLike, options); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError && coercions === 0 && optionReads === 0, 'input type checked before options without coercion');
      typeError = false;
      try { Uint8Array.fromBase64('Zg==', null); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'null fromBase64 options rejected');
      typeError = false;
      try { Uint8Array.fromBase64('Zg==', 1); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'primitive numeric fromBase64 options rejected');
      typeError = false;
      try { Uint8Array.fromBase64('Zg==', ''); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'primitive string fromBase64 options rejected');
      typeError = false;
      try { Uint8Array.fromBase64('Zg==', { alphabet: Object('base64') }); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'boxed alphabet rejected without coercion');
      typeError = false;
      try { Uint8Array.fromBase64('Zg==', { alphabet: null }); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'null alphabet rejected');
      typeError = false;
      try { Uint8Array.fromBase64('Zg==', { lastChunkHandling: null }); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'null lastChunkHandling rejected');
      check(Uint8Array.fromBase64.call({}, 'Zg==') instanceof Uint8Array, 'static receiver ignored');
      var Sub = function () {};
      Sub.prototype = Object.create(Uint8Array.prototype);
      check(Object.getPrototypeOf(Uint8Array.fromBase64.call(Sub, 'Zg==')) === Uint8Array.prototype, 'static result uses intrinsic prototype');

      var bytes = new Uint8Array([0, 102, 111, 111, 255]).subarray(1, 4);
      check(bytes.toBase64() === 'Zm9v', 'base64 encoding and view offset');
      check(new Uint8Array([199, 239, 242]).toBase64({ alphabet: 'base64url' }) === 'x-_y', 'base64url encoding');
      check(new Uint8Array([102]).toBase64({ omitPadding: true }) === 'Zg', 'omit one-byte padding');
      check(new Uint8Array([102, 111]).toBase64({ omitPadding: true }) === 'Zm8', 'omit two-byte padding');
      check(new Uint8Array([102]).toBase64({ omitPadding: false }) === 'Zg==', 'retain padding');
      trace = '';
      options = {};
      Object.defineProperty(options, 'alphabet', { get: function () { trace += 'a'; return 'base64'; } });
      Object.defineProperty(options, 'omitPadding', { get: function () { trace += 'p'; return 0; } });
      check(new Uint8Array([102]).toBase64(options) === 'Zg==', 'toBase64 option getters');
      check(trace === 'ap', 'toBase64 getter order');
      typeError = false;
      try { new Uint8Array(1).toBase64(null); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'null toBase64 options rejected');
      typeError = false;
      try { new Uint8Array(1).toBase64(1); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'primitive numeric toBase64 options rejected');
      typeError = false;
      try { new Uint8Array(1).toBase64(''); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'primitive string toBase64 options rejected');
      typeError = false;
      try { new Uint8Array(1).toBase64({ alphabet: Object('base64') }); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'boxed toBase64 alphabet rejected');
      typeError = false;
      try { new Uint8Array(1).toBase64({ alphabet: null }); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'null toBase64 alphabet rejected');
      var mutable = new Uint8Array([0]);
      check(mutable.toBase64({ get alphabet() { mutable[0] = 255; return 'base64'; } }) === '/w==', 'read receiver after getter effects');
      var detached = new Uint8Array([1]);
      optionReads = 0;
      options = { get alphabet() { optionReads++; detached.buffer.transfer(); return 'base64'; } };
      typeError = false;
      try { detached.toBase64(options); } catch (error) { typeError = error instanceof TypeError; }
      check(typeError && optionReads === 1, 'detachment after getter is detected');
      detached = new Uint8Array([1]);
      detached.buffer.transfer();
      optionReads = 0;
      typeError = false;
      try { detached.toBase64({ get alphabet() { optionReads++; return 'base64'; } }); }
      catch (error) { typeError = error instanceof TypeError; }
      check(typeError && optionReads === 1, 'already detached receiver still runs options getter');
      optionReads = 0;
      typeError = false;
      try { Uint8Array.prototype.toBase64.call({}, { get alphabet() { optionReads++; return 'base64'; } }); }
      catch (error) { typeError = error instanceof TypeError; }
      check(typeError && optionReads === 0, 'receiver checked before options');

      var fromDescriptor = Object.getOwnPropertyDescriptor(Uint8Array, 'fromBase64');
      var toDescriptor = Object.getOwnPropertyDescriptor(Uint8Array.prototype, 'toBase64');
      check(fromDescriptor.value.name === 'fromBase64' && fromDescriptor.value.length === 1, 'fromBase64 metadata');
      check(toDescriptor.value.name === 'toBase64' && toDescriptor.value.length === 0, 'toBase64 metadata');
      check(!fromDescriptor.enumerable && fromDescriptor.writable && fromDescriptor.configurable, 'fromBase64 descriptor');
      check(!toDescriptor.enumerable && toDescriptor.writable && toDescriptor.configurable, 'toBase64 descriptor');
      check(!Object.prototype.hasOwnProperty.call(fromDescriptor.value, 'prototype'), 'fromBase64 nonconstructible');
      check(!Object.prototype.hasOwnProperty.call(toDescriptor.value, 'prototype'), 'toBase64 nonconstructible');
      console.log('Uint8Array.fromBase64/toBase64 ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Uint8Array.fromBase64/toBase64 ok\n"
    );
}
