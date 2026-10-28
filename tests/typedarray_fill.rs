use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn typedarray_fill_coercion_storage_and_resizable_views() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('TypedArray.fill: ' + message); }
      function throwsTypeError(f) { try { f(); } catch (e) { return e instanceof TypeError; } return false; }
      var method = Uint8Array.prototype.fill;
      var descriptor = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), 'fill');
      check(method.name === 'fill' && method.length === 1, 'function metadata');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'property descriptor');
      check(throwsTypeError(function(){method.call({});}), 'incompatible receiver');
      check(throwsTypeError(function(){new method();}), 'not a constructor');

      var bytes = new Uint8Array([0,1,2,3,4]);
      check(bytes.fill(7, 1, 4) === bytes && bytes[0] === 0 && bytes[1] === 7 && bytes[2] === 7 && bytes[3] === 7 && bytes[4] === 4,
            'range and receiver return');
      bytes.fill(8, -2);
      check(bytes[0] === 0 && bytes[1] === 7 && bytes[2] === 7 && bytes[3] === 8 && bytes[4] === 8, 'negative start');
      bytes.fill(9, 0, null);
      check(bytes[0] === 0, 'explicit null end converts to zero');
      bytes.fill(6, 1, undefined);
      check(bytes[1] === 6 && bytes[4] === 6, 'undefined end defaults to captured length');
      check(new Int8Array([0,0]).fill(258)[0] === 2, 'integer modulo conversion');
      check(new Uint8ClampedArray([0,0,0,0]).fill(2.5)[0] === 2 &&
            new Uint8ClampedArray([0,0,0,0]).fill(3.5)[0] === 4, 'clamped ties-to-even');
      var floats = new Float64Array([1,2,3]); floats.fill(-0, 1, 2);
      check(Object.is(floats[1], -0), 'floating point negative zero');
      var float32 = new Float32Array([1,2,3]); float32.fill(-0, 1, 2);
      check(Object.is(float32[1], -0), 'Float32 negative zero');
      float32.fill(NaN, 0, 1);
      check(float32[0] !== float32[0], 'Float32 NaN');
      var bigints = new BigInt64Array([0n,0n,0n]);
      check(bigints.fill('-3', 1) === bigints && bigints[1] === -3n && bigints[2] === -3n, 'BigInt string conversion');
      bigints.fill(true, 0, 1);
      check(bigints[0] === 1n, 'BigInt boolean conversion');

      var order = '', calls = 0;
      bytes = new Uint8Array([0,0,0]);
      bytes.fill({valueOf:function(){order += 'v'; calls++; return 5.8;}},
                 {valueOf:function(){order += 's'; return 1;}},
                 {valueOf:function(){order += 'e'; return 3;}});
      check(order === 'vse' && calls === 1 && bytes[0] === 0 && bytes[1] === 5 && bytes[2] === 5,
            'value conversion precedes indexes and occurs once');
      order = '';
      check(throwsTypeError(function(){new BigInt64Array(2).fill({valueOf:function(){order += 'v'; return 1;}},
            {valueOf:function(){order += 's'; return 0;}});}) && order === 'v',
            'content type conversion throws before start coercion');

      var buffer = new ArrayBuffer(4, {maxByteLength: 8});
      var tracking = new Uint8Array(buffer); tracking.set([0,1,2,3]);
      tracking.fill({valueOf:function(){buffer.resize(6); tracking[4]=4; tracking[5]=5; order='v'; return 9;}},
                    {valueOf:function(){order += 's'; return 1;}});
      check(order === 'vs' && tracking[0] === 0 && tracking[1] === 9 && tracking[2] === 9 &&
            tracking[3] === 9 && tracking[4] === 4 && tracking[5] === 5,
            'growth during value conversion uses captured end');

      buffer = new ArrayBuffer(4, {maxByteLength: 8}); tracking = new Uint8Array(buffer); tracking.set([1,2,3,4]);
      tracking.fill({valueOf:function(){buffer.resize(2); return 7;}}, 0);
      check(tracking.length === 2 && tracking[0] === 7 && tracking[1] === 7, 'tracking view shrink caps end to live length');

      buffer = new ArrayBuffer(4, {maxByteLength: 8});
      var fixed = new Uint8Array(buffer, 0, 4); order = '';
      check(throwsTypeError(function(){fixed.fill({valueOf:function(){order += 'v'; buffer.resize(2); return 1;}},
            {valueOf:function(){order += 's'; return 0;}}, {valueOf:function(){order += 'e'; return 4;}});}) && order === 'vse',
            'fixed view revalidated after all coercions');
      order = '';
      check(throwsTypeError(function(){fixed.fill({valueOf:function(){order += 'v'; return 1;}});}) && order === '',
            'initially out-of-bounds view rejects before value conversion');
      buffer = new ArrayBuffer(4, {maxByteLength: 8}); fixed = new Uint8Array(buffer, 0, 4); order = '';
      check(throwsTypeError(function(){fixed.fill(1,
            {valueOf:function(){order += 's'; buffer.resize(2); return 0;}},
            {valueOf:function(){order += 'e'; return 0;}});}) && order === 'se',
            'zero count still revalidates a view made out of bounds by coercion');
      print('TypedArray.fill ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "TypedArray.fill ok\n"
    );
}
