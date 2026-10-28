use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn typedarray_at_captures_length_and_reads_live_elements() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('TypedArray.at: ' + message); }
      var bytes = new Uint8Array([10, 20, 30]);
      check(bytes.at(0) === 10 && bytes.at(-1) === 30 && bytes.at(-3) === 10, 'positive and negative indexes');
      check(bytes.at(1.9) === 20 && bytes.at(NaN) === 10, 'integer conversion');
      check(bytes.at(3) === undefined && bytes.at(-4) === undefined && bytes.at(Infinity) === undefined, 'out of range');
      check(new BigInt64Array([4n, 8n]).at(-1) === 8n, 'BigInt element result');

      var buffer = new ArrayBuffer(3, {maxByteLength: 6});
      var tracking = new Uint8Array(buffer);
      tracking.set([1, 2, 3]);
      check(tracking.at({valueOf: function() { buffer.resize(1); return 2; }}) === undefined,
            'coercion shrink makes the live indexed read undefined');
      check(tracking.at({valueOf: function() { buffer.resize(4); return 3; }}) === undefined,
            'out of range uses the captured length even when coercion grows the view');
      check(throwsTypeError(function() { Uint8Array.prototype.at.call({}, 0); }), 'rejects incompatible receiver');
      function throwsTypeError(f) { try { f(); } catch (e) { return e instanceof TypeError; } return false; }
      print('TypedArray.at ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "TypedArray.at ok\n"
    );
}
