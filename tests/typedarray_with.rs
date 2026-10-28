use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn typedarray_with_coercion_copy_and_content_types() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('TypedArray.with: ' + message); }
      function throwsTypeError(f) { try { f(); } catch (e) { return e instanceof TypeError; } return false; }
      function throwsRangeError(f) { try { f(); } catch (e) { return e instanceof RangeError; } return false; }
      var method = Uint8Array.prototype.with;
      var descriptor = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), 'with');
      check(method.name === 'with' && method.length === 2, 'builtin metadata');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'descriptor');
      check(throwsTypeError(function(){ method.call({}, 0, 1); }), 'receiver brand check');
      check(throwsTypeError(function(){ new method(0, 1); }), 'not constructible');

      var input = new Uint8Array([1,2,3]);
      var output = input.with(-1, 258);
      check(output instanceof Uint8Array && output !== input && output.buffer !== input.buffer &&
            input[2] === 3 && output[0] === 1 && output[1] === 2 && output[2] === 2,
            'negative index, wrapping and independent same-type copy');
      check(throwsRangeError(function(){ input.with(3, 9); }), 'index equal to length');
      check(throwsRangeError(function(){ input.with(-4, 9); }), 'index below negative length');
      check(throwsRangeError(function(){ input.with(Infinity, 9); }), 'infinite index');
      check(input.with(1.9, 7)[1] === 7 && input.with(-1.9, 8)[2] === 8, 'ToIntegerOrInfinity truncation');

      var order = '';
      check(throwsRangeError(function(){ input.with({valueOf:function(){order += 'i'; return 99;}},
            {valueOf:function(){order += 'v'; return 6;}}); }) && order === 'iv',
            'replacement conversion precedes invalid-index check');
      order = '';
      var wrapped = input.with({valueOf:function(){order += 'i'; return 0;}},
        {valueOf:function(){order += 'v'; return 5.5;}});
      check(order === 'iv' && wrapped[0] === 5 && wrapped[1] === 2, 'replacement conversion occurs once');
      check(new Uint8ClampedArray([1,2]).with(0, 2.5)[0] === 2, 'clamped conversion');
      check(Object.is(new Float64Array([1,2]).with(0, -0)[0], -0), 'negative zero preserved');
      check(new Float32Array([1,2]).with(0, Infinity)[0] === Infinity, 'float conversion');
      check(new BigInt64Array([1n,2n]).with(-1, '9')[1] === 9n, 'BigInt content conversion');
      check(new BigInt64Array([1n]).with(0, true)[0] === 1n, 'BigInt boolean conversion');
      check(new BigInt64Array([1n]).with(0, {valueOf:function(){return true;}})[0] === 1n,
            'BigInt object conversion uses ToPrimitive');
      check(throwsTypeError(function(){ new BigInt64Array([1n]).with(0, 1); }), 'no Number for BigInt arrays');
      check(throwsTypeError(function(){ new Uint8Array([1]).with(0, 1n); }), 'no BigInt for Number arrays');
      var buffer = new ArrayBuffer(2, {maxByteLength: 8});
      var tracking = new Uint8Array(buffer); tracking.set([4,5]);
      output = tracking.with({valueOf:function(){buffer.resize(4); return 3;}}, 9);
      check(output.length === 2 && output[0] === 4 && output[1] === 5,
            'index validation uses current length after growth while result length stays captured');
      buffer.resize(2);
      output = tracking.with(0, {valueOf:function(){buffer.resize(1); return 9;}});
      check(output.length === 2 && output[0] === 9 && output[1] === 0,
            'post-coercion reads of a shrunk source yield undefined');
      var fixedBuffer = new ArrayBuffer(3, {maxByteLength: 3});
      var fixed = new Uint8Array(fixedBuffer, 0, 3); fixed.set([6,7,8]);
      check(throwsRangeError(function(){fixed.with(0, {valueOf:function(){fixedBuffer.resize(1); return 4;}});}),
            'fixed view becomes out of bounds after shrink');
      var bigintBuffer = new ArrayBuffer(16, {maxByteLength: 16});
      var bigintSource = new BigInt64Array(bigintBuffer); bigintSource.set([1n,2n]);
      check(throwsTypeError(function(){ bigintSource.with(0, {valueOf:function(){bigintBuffer.resize(8); return 1n;}}); }),
            'BigInt result cannot convert missing post-shrink source elements');
      bigintBuffer.resize(16);
      bigintSource.set([1n,2n]);
      check(throwsRangeError(function(){bigintSource.with(1, {valueOf:function(){bigintBuffer.resize(8); return 7n;}});}),
            'replacement index must remain valid after shrink');
      print('TypedArray.with ok');"#;
    assert_eq!(
        execute_javascript(&compile_javascript(&source).unwrap().wasm).unwrap(),
        "TypedArray.with ok\n"
    );
}
