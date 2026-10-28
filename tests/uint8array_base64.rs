use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn uint8array_set_from_base64_vectors_options_errors_and_write_order() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('base64: ' + message); }
      function same(actual, expected, message) {
        check(actual.length === expected.length, message + ' length');
        for (var i = 0; i < expected.length; i++) check(actual[i] === expected[i], message + ' at ' + i);
      }
      var vectors = [
        ['', []], ['Zg==', [102]], ['Zm8=', [102, 111]], ['Zm9v', [102, 111, 111]],
        ['Zm9vYg==', [102, 111, 111, 98]], ['Zm9vYmE=', [102, 111, 111, 98, 97]],
        ['Zm9vYmFy', [102, 111, 111, 98, 97, 114]]
      ];
      for (var v = 0; v < vectors.length; v++) {
        var target = new Uint8Array([255, 255, 255, 255, 255, 255, 255, 255]);
        var result = target.setFromBase64(vectors[v][0]);
        check(result.read === vectors[v][0].length, 'vector read ' + v);
        check(result.written === vectors[v][1].length, 'vector written ' + v);
        same(target.slice(0, result.written), vectors[v][1], 'vector bytes ' + v);
      }

      var target = new Uint8Array([255, 255, 255, 255]);
      var result = target.setFromBase64('x-_y', { alphabet: 'base64url' });
      check(result.read === 4 && result.written === 3, 'base64url counts');
      same(target, [199, 239, 242, 255], 'base64url bytes');
      result = new Uint8Array(0).setFromBase64('not base64!');
      check(result.read === 0 && result.written === 0, 'zero-capacity target does not inspect input');
      var whitespace = new Uint8Array(3);
      result = whitespace.setFromBase64(' Zm\n9v \t');
      check(result.read === 6 && result.written === 3, 'ASCII whitespace before full target chunk is counted');
      same(whitespace, [102, 111, 111], 'whitespace bytes');

      target = new Uint8Array([255, 255, 255, 255, 255]);
      result = target.setFromBase64('Zm9vYmFy');
      check(result.read === 4 && result.written === 3, 'target limit stops on full chunks');
      same(target, [102, 111, 111, 255, 255], 'target limit bytes');
      target = new Uint8Array([255, 255, 255, 255, 255]);
      result = target.setFromBase64('Zm9vYmE', { lastChunkHandling: 'stop-before-partial' });
      check(result.read === 4 && result.written === 3, 'stop-before-partial counts');
      same(target, [102, 111, 111, 255, 255], 'stop-before-partial bytes');
      target = new Uint8Array([255, 255, 255]);
      result = target.setFromBase64('Zg==', { lastChunkHandling: 'strict' });
      check(result.read === 4 && result.written === 1 && target[0] === 102, 'strict padded input');

      target = new Uint8Array([255, 255, 255, 255, 255]);
      var syntaxError = false;
      try { target.setFromBase64('MjYyZm.9v'); } catch (error) { syntaxError = error instanceof SyntaxError; }
      check(syntaxError, 'bad character throws SyntaxError');
      same(target, [50, 54, 50, 255, 255], 'valid prefix is committed before SyntaxError');
      target = new Uint8Array([255]);
      syntaxError = false;
      try { target.setFromBase64('Zm.'); } catch (error) { syntaxError = error instanceof SyntaxError; }
      check(syntaxError && target[0] === 255, 'invalid character wins over target truncation');
      target = new Uint8Array([255, 255, 255, 255]);
      syntaxError = false;
      try { target.setFromBase64('Zg', { lastChunkHandling: 'strict' }); }
      catch (error) { syntaxError = error instanceof SyntaxError; }
      check(syntaxError && target[0] === 255, 'strict missing padding errors without final write');

      var order = '';
      var options = {};
      Object.defineProperty(options, 'alphabet', { get: function () { order += 'a'; return 'base64'; } });
      Object.defineProperty(options, 'lastChunkHandling', { get: function () { order += 'l'; return 'loose'; } });
      new Uint8Array(1).setFromBase64('Zg==', options);
      check(order === 'al', 'options getters run once in order');

      var inputToString = 0, optionsRead = 0;
      var nonString = { toString: function () { inputToString++; return 'Zg=='; } };
      options = {};
      Object.defineProperty(options, 'alphabet', { get: function () { optionsRead++; return 'base64'; } });
      var typeError = false;
      try { new Uint8Array(1).setFromBase64(nonString, options); }
      catch (error) { typeError = error instanceof TypeError; }
      check(typeError && inputToString === 0 && optionsRead === 0, 'primitive string validation precedes options');
      typeError = false;
      try { new Uint8Array(1).setFromBase64('Zg==', null); }
      catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'null options are rejected');
      typeError = false;
      try { new Uint8Array(1).setFromBase64('Zg==', { alphabet: Object('base64') }); }
      catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'boxed option values are rejected without coercion');
      typeError = false;
      try { new Uint16Array(1).setFromBase64('Zg=='); }
      catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'method requires Uint8Array receiver');
      var detached = new Uint8Array([1, 2]);
      detached.buffer.transfer();
      typeError = false;
      try { detached.setFromBase64('Zg=='); }
      catch (error) { typeError = error instanceof TypeError; }
      check(typeError, 'detached receiver is rejected');
      var detachGetterCalls = 0;
      var detachOptions = {};
      Object.defineProperty(detachOptions, 'alphabet', { get: function () {
        detachGetterCalls++;
        detached.buffer.transfer();
        return 'base64';
      } });
      detached = new Uint8Array([1, 2]);
      typeError = false;
      try { detached.setFromBase64('Zg==', detachOptions); }
      catch (error) { typeError = error instanceof TypeError; }
      check(typeError && detachGetterCalls === 1, 'detachment in option getter is caught after option access');
      var resizable = new ArrayBuffer(4, { maxByteLength: 8 });
      var outOfBounds = new Uint8Array(resizable, 2, 2);
      resizable.resize(1);
      var boundsGetterCalls = 0;
      var boundsOptions = {};
      Object.defineProperty(boundsOptions, 'alphabet', { get: function () { boundsGetterCalls++; return 'base64'; } });
      typeError = false;
      try { outOfBounds.setFromBase64('Zg==', boundsOptions); }
      catch (error) { typeError = error instanceof TypeError; }
      check(typeError && boundsGetterCalls === 1, 'out-of-bounds view is checked after options');

      var descriptor = Object.getOwnPropertyDescriptor(Uint8Array.prototype, 'setFromBase64');
      check(typeof descriptor.value === 'function' && descriptor.value.name === 'setFromBase64' && descriptor.value.length === 1,
        'method metadata');
      check(!descriptor.enumerable && descriptor.writable && descriptor.configurable, 'method descriptor');
      console.log('Uint8Array.setFromBase64 ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Uint8Array.setFromBase64 ok\n"
    );
}
