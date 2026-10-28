use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn typedarray_search_methods_use_typedarray_equality_and_relative_indices() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('TypedArray search: ' + message); }
      function throwsType(f) { try { f(); } catch (e) { return e instanceof TypeError; } return false; }

      var values = new Int16Array([4, 7, 4, 9]);
      check(values.indexOf(4) === 0 && values.indexOf(4, 1) === 2 && values.lastIndexOf(4) === 2,
        'forward and reverse search');
      check(values.indexOf(4, -2) === 2 && values.lastIndexOf(4, -3) === 0,
        'negative fromIndex is relative to the captured length');
      check(values.indexOf(9, Infinity) === -1 && values.includes(4, -Infinity) &&
        values.lastIndexOf(4, Infinity) === 2 && values.lastIndexOf(4, -Infinity) === -1,
        'infinite fromIndex values');

      var floats = new Float64Array([NaN, -0, 0, NaN]);
      check(floats.includes(NaN) && floats.indexOf(NaN) === -1,
        'includes uses SameValueZero while indexOf uses strict equality');
      check(floats.includes(0) && floats.indexOf(0) === 1 && floats.lastIndexOf(-0) === 2,
        'both zero signs compare equal');
      var infinities = new Float32Array([Infinity, -Infinity, 1]);
      check(infinities.includes(Infinity) && infinities.indexOf(-Infinity) === 1 &&
        infinities.lastIndexOf(Infinity) === 0, 'infinite numeric elements');
      check(new BigInt64Array([2n, 4n, 2n]).lastIndexOf(2n) === 2 &&
        new BigInt64Array([2n]).indexOf(2) === -1, 'BigInt search is type-sensitive');

      var order = '';
      check(values.indexOf(7, {valueOf:function(){order += 'i'; return 2;}}) === -1 && order === 'i',
        'fromIndex is converted once');
      check(new Uint8Array([1, 2, 1]).lastIndexOf(1) === 2 &&
        new Uint8Array([1, 2, 1]).lastIndexOf(1, undefined) === 0,
        'omitted lastIndexOf fromIndex differs from explicit undefined');

      var shrinkIncludesBuffer = new ArrayBuffer(3, {maxByteLength: 3});
      var shrinkIncludes = new Uint8Array(shrinkIncludesBuffer); shrinkIncludes.set([1, 2, 3]);
      check(shrinkIncludes.includes(undefined, {valueOf:function(){shrinkIncludesBuffer.resize(0); return 0;}}),
        'includes observes undefined at an index removed by coercion-time shrink');
      var shrinkIndexBuffer = new ArrayBuffer(3, {maxByteLength: 3});
      var shrinkIndex = new Uint8Array(shrinkIndexBuffer); shrinkIndex.set([1, 2, 3]);
      check(shrinkIndex.indexOf(undefined, {valueOf:function(){shrinkIndexBuffer.resize(0); return 0;}}) === -1,
        'indexOf skips an index removed by coercion-time shrink');
      var shrinkLastBuffer = new ArrayBuffer(3, {maxByteLength: 3});
      var shrinkLast = new Uint8Array(shrinkLastBuffer); shrinkLast.set([1, 2, 3]);
      check(shrinkLast.lastIndexOf(undefined, {valueOf:function(){shrinkLastBuffer.resize(0); return 2;}}) === -1,
        'lastIndexOf skips indices removed by coercion-time shrink');

      var numericShrinkBuffer = new ArrayBuffer(3, {maxByteLength: 5});
      var numericShrink = new Uint8Array(numericShrinkBuffer); numericShrink.set([4, 5, 6]);
      check(numericShrink.indexOf(5, {valueOf:function(){numericShrinkBuffer.resize(1); return 0;}}) === -1,
        'numeric fast scan uses the post-coercion live length');
      var numericGrowBuffer = new ArrayBuffer(3, {maxByteLength: 5});
      var numericGrow = new Uint8Array(numericGrowBuffer); numericGrow.set([4, 5, 6]);
      check(!numericGrow.includes(0, {valueOf:function(){numericGrowBuffer.resize(5); return 0;}}),
        'numeric fast scan keeps the original length witness after growth');

      var detachIncludesBuffer = new ArrayBuffer(2);
      var detachIncludes = new Uint8Array(detachIncludesBuffer); detachIncludes.set([1, 2]);
      check(detachIncludes.includes(undefined, {valueOf:function(){detachIncludesBuffer.transfer(); return 0;}}),
        'includes observes undefined at indices removed by coercion-time detachment');
      var detachIndexBuffer = new ArrayBuffer(2);
      var detachIndex = new Uint8Array(detachIndexBuffer); detachIndex.set([1, 2]);
      check(detachIndex.indexOf(undefined, {valueOf:function(){detachIndexBuffer.transfer(); return 0;}}) === -1,
        'indexOf skips indices removed by coercion-time detachment');
      var detachLastBuffer = new ArrayBuffer(2);
      var detachLast = new Uint8Array(detachLastBuffer); detachLast.set([1, 2]);
      check(detachLast.lastIndexOf(undefined, {valueOf:function(){detachLastBuffer.transfer(); return 1;}}) === -1,
        'lastIndexOf skips indices removed by coercion-time detachment');

      var empty = new Uint8Array(0);
      check(empty.indexOf(1, {valueOf:function(){throw new Error('converted empty fromIndex');}}) === -1 &&
        empty.includes(1, {valueOf:function(){throw new Error('converted empty fromIndex');}}) === false,
        'empty views return before converting fromIndex');
      check(throwsType(function(){Uint8Array.prototype.includes.call({}, 1);}) &&
        throwsType(function(){Uint8Array.prototype.indexOf.call({}, 1);}) &&
        throwsType(function(){Uint8Array.prototype.lastIndexOf.call({}, 1);}), 'brand checks');
      check(Uint8Array.prototype.includes.name === 'includes' && Uint8Array.prototype.includes.length === 1 &&
        Uint8Array.prototype.indexOf.length === 1 && Uint8Array.prototype.lastIndexOf.length === 1,
        'builtin metadata');
      print('TypedArray search ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "TypedArray search ok\n"
    );
}
