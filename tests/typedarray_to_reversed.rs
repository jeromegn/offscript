use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn typedarray_to_reversed_copies_same_type_without_aliasing() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('TypedArray.toReversed: ' + message); }
      function throwsTypeError(f) { try { f(); } catch (error) { return error instanceof TypeError; } return false; }

      var method = Uint8Array.prototype.toReversed;
      var descriptor = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), 'toReversed');
      check(method.name === 'toReversed' && method.length === 0, 'builtin metadata');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'builtin descriptor');
      check(throwsTypeError(function () { method.call({}); }), 'receiver brand check');
      check(throwsTypeError(function () { new method(); }), 'not constructible');

      var input = new Uint8Array([1, 2, 3]);
      var output = input.toReversed();
      check(output instanceof Uint8Array && output !== input && output.buffer !== input.buffer &&
        output[0] === 3 && output[1] === 2 && output[2] === 1 &&
        input[0] === 1 && input[1] === 2 && input[2] === 3, 'copy, reverse and source independence');
      output[0] = 9;
      check(input[2] === 3, 'result storage does not alias the source');
      check(new Uint8Array(0).toReversed().length === 0, 'empty input');

      var cases = [
        [new Int8Array([-1, 2]), Int8Array],
        [new Uint8ClampedArray([3, 4]), Uint8ClampedArray],
        [new Int16Array([-5, 6]), Int16Array],
        [new Uint16Array([7, 8]), Uint16Array],
        [new Int32Array([-9, 10]), Int32Array],
        [new Uint32Array([11, 12]), Uint32Array],
        [new Float32Array([1.5, 2.5]), Float32Array],
        [new Float64Array([3.5, 4.5]), Float64Array],
        [new BigInt64Array([-1n, 2n]), BigInt64Array],
        [new BigUint64Array([3n, 4n]), BigUint64Array]
      ];
      for (var i = 0; i < cases.length; i++) {
        var original = cases[i][0];
        var reversed = original.toReversed();
        check(reversed instanceof cases[i][1] && reversed.length === 2 &&
          reversed[0] === original[1] && reversed[1] === original[0], 'preserves element type and order');
      }

      var rawBuffer = new ArrayBuffer(8);
      var rawWords = new Uint32Array(rawBuffer);
      rawWords[0] = 0x7fc12345;
      rawWords[1] = 0x3f800000;
      var rawReversed = new Float32Array(rawBuffer).toReversed();
      var reversedWords = new Uint32Array(rawReversed.buffer);
      check(reversedWords[0] === 0x3f800000 && reversedWords[1] === 0x7fc12345,
        'bulk representation copy preserves float NaN payloads');

      var resizable = new ArrayBuffer(4, { maxByteLength: 8 });
      var tracking = new Uint8Array(resizable);
      tracking.set([5, 6, 7, 8]);
      resizable.resize(2);
      var shorter = tracking.toReversed();
      check(shorter.length === 2 && shorter[0] === 6 && shorter[1] === 5,
        'uses current length for a length-tracking view');
      var fixedBuffer = new ArrayBuffer(4, { maxByteLength: 8 });
      var fixed = new Uint8Array(fixedBuffer, 0, 4);
      fixedBuffer.resize(2);
      check(throwsTypeError(function () { fixed.toReversed(); }), 'rejects an out-of-bounds fixed view');

      print('TypedArray.toReversed ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "TypedArray.toReversed ok\n"
    );
}
