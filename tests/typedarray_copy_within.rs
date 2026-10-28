use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn typedarray_copy_within_copies_raw_elements_with_overlap_and_ordered_coercion() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('TypedArray.copyWithin: ' + message); }
      function throwsTypeError(f) { try { f(); } catch (e) { return e instanceof TypeError; } return false; }
      var method = Uint8Array.prototype.copyWithin;
      var descriptor = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), 'copyWithin');
      check(method.name === 'copyWithin' && method.length === 2, 'function metadata');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'property descriptor');
      check(throwsTypeError(function() { method.call({}); }), 'incompatible receiver');
      check(throwsTypeError(function() { new method(); }), 'not a constructor');
      var a = new Uint8Array([0,1,2,3,4,5]);
      check(a.copyWithin(1, 3) === a && a[0] === 0 && a[1] === 3 && a[2] === 4 && a[3] === 5 && a[4] === 4 && a[5] === 5, 'backward overlapping copy');
      a = new Uint8Array([0,1,2,3,4,5]); a.copyWithin(3, 0, 3);
      check(a[0] === 0 && a[1] === 1 && a[2] === 2 && a[3] === 0 && a[4] === 1 && a[5] === 2, 'forward overlapping copy');
      a = new Uint8Array([1,2,3]); a.copyWithin(0, 1, undefined);
      check(a[0] === 2 && a[1] === 3 && a[2] === 3, 'explicit undefined end defaults to length');
      a = new Uint8Array([1,2,3]); a.copyWithin(1, 0, null);
      check(a[0] === 1 && a[1] === 2 && a[2] === 3, 'explicit null end converts to zero');
      var sub = new Uint16Array([0x1234, 0xabcd, 0x9876]);
      check(sub.copyWithin(1, 0, 2) === sub && sub[1] === 0x1234 && sub[2] === 0xabcd, 'multibyte values');
      var floats = new Float64Array([-0, NaN, Infinity]); floats.copyWithin(1, 0, 1);
      check(Object.is(floats[1], -0), 'preserves negative zero');
      var order = '';
      a = new Uint8Array([1,2,3]);
      a.copyWithin({valueOf:function(){order += 't';return 1;}},
                   {valueOf:function(){order += 's';return 0;}},
                   {valueOf:function(){order += 'e';return 2;}});
      check(order === 'tse' && a[0] === 1 && a[1] === 1 && a[2] === 2, 'coercion order');
      check(new Uint8Array(0).copyWithin(0, 0) instanceof Uint8Array, 'empty array');
      check(new BigInt64Array([1n,2n,3n]).copyWithin(1,0)[1] === 1n, 'BigInt elements');
      var buffer = new ArrayBuffer(5, {maxByteLength: 8});
      var tracking = new Uint8Array(buffer); tracking.set([1,2,3,4,5]);
      tracking.copyWithin({valueOf:function(){buffer.resize(2);return 1;}}, 0, 5);
      check(tracking.length === 2 && tracking[0] === 1 && tracking[1] === 2,
            'backward overlapping copy stops at the shrunken byte limit');
      buffer = new ArrayBuffer(5, {maxByteLength: 8}); tracking = new Uint8Array(buffer); tracking.set([1,2,3,4,5]);
      tracking.copyWithin({valueOf:function(){buffer.resize(2);return 0;}}, 1, 5);
      check(tracking.length === 2 && tracking[0] === 2 && tracking[1] === 2,
            'forward copy stops when source reaches the shrunken byte limit');
      buffer = new ArrayBuffer(2, {maxByteLength: 8}); tracking = new Uint8Array(buffer); tracking.set([7,8]);
      tracking.copyWithin({valueOf:function(){buffer.resize(4);return 1;}}, 0);
      check(tracking.length === 4 && tracking[1] === 7, 'growth during coercion retains captured length');
      buffer = new ArrayBuffer(4, {maxByteLength: 8});
      var fixed = new Uint8Array(buffer, 0, 4), raw = new Uint8Array(buffer); fixed.set([9,10,11,12]);
      check(throwsTypeError(function(){fixed.copyWithin({valueOf:function(){buffer.resize(2);return 0;}}, 1, 4);}),
            'fixed view becoming out of bounds is rejected after coercion');
      check(fixed.length === 0 && raw[0] === 9 && raw[1] === 10, 'out of bounds rejection does not copy');
      buffer = new ArrayBuffer(4, {maxByteLength: 8});
      fixed = new Uint8Array(buffer, 0, 4);
      check(fixed.copyWithin({valueOf:function(){buffer.resize(2);return 0;}}, 0, 0) === fixed,
            'zero count returns before post-coercion validation');
      print('TypedArray.copyWithin ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "TypedArray.copyWithin ok\n"
    );
}
