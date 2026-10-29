use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_includes_matches_same_value_zero_and_reads_generic_arraylikes_observably() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      function throwsTypeError(callback, label) {
        let threw = false;
        try { callback(); } catch (error) { threw = error instanceof TypeError; }
        check(threw, label);
      }

      const method = Array.prototype.includes;
      const descriptor = Object.getOwnPropertyDescriptor(Array.prototype, 'includes');
      check(typeof method === 'function', 'includes callable');
      check(method.name === 'includes', 'Array includes name is ' + method.name +
        '; String includes name is ' + String.prototype.includes.name);
      check(method.length === 1, 'includes length is ' + method.length);
      const functionNameDescriptor = Object.getOwnPropertyDescriptor(method, 'name');
      check(functionNameDescriptor.value === 'includes' && !functionNameDescriptor.writable &&
        !functionNameDescriptor.enumerable && functionNameDescriptor.configurable,
        'includes own name descriptor');
      check(String.prototype.includes.name === 'includes', 'pre-existing String.includes name remains correct');
      check(descriptor.value === method && descriptor.writable && !descriptor.enumerable &&
        descriptor.configurable, 'includes property descriptor');
      throwsTypeError(function() { new method(); }, 'includes is not a constructor');
      throwsTypeError(function() { method.call(null, 1); }, 'null receiver rejected');
      throwsTypeError(function() { method.call(undefined, 1); }, 'undefined receiver rejected');

      check([NaN].includes(NaN), 'NaN compares equal');
      check([-0].includes(+0) && [+0].includes(-0), 'signed zeros compare equal');
      check([1, 2, 3].includes(2), 'ordinary dense search');
      check(![1, 2, 3].includes(4), 'ordinary miss');
      check(Array(1).includes(undefined), 'a hole reads as undefined');
      check(!Array(1).includes('missing'), 'a hole does not match another value');

      const inherited = Object.create(Array.prototype);
      inherited[0] = 'inherited';
      const sparse = Array(1);
      Object.setPrototypeOf(sparse, inherited);
      check(sparse.includes('inherited'), 'holes see inherited indexed values');
      check(!sparse.includes(undefined), 'inherited value replaces hole undefined');

      const originalArrayPrototypeParent = Object.getPrototypeOf(Array.prototype);
      let deepPrototypeGets = 0;
      const indexedPrototypeProxy = new Proxy({ 0: 'deep-inherited' }, {
        get(target, key, receiver) {
          if (key === '0') deepPrototypeGets++;
          return Reflect.get(target, key, receiver);
        }
      });
      Object.setPrototypeOf(Array.prototype, indexedPrototypeProxy);
      const sparseAfterPrototypeMutation = Array(1);
      const deepInheritedFound = sparseAfterPrototypeMutation.includes('deep-inherited');
      Object.setPrototypeOf(Array.prototype, originalArrayPrototypeParent);
      check(deepInheritedFound && deepPrototypeGets === 1,
        'prototype mutation invalidates sparse-hole shortcut and observes inherited Proxy Get');

      check([0, 1, 2, 3].includes(3, -1.8), 'negative fractional fromIndex truncates toward zero');
      check(![0, 1, 2].includes(2, Infinity), 'positive infinity starts past the end');
      check([0, 1, 2].includes(0, -Infinity), 'negative infinity starts at zero');
      let zeroLengthFromIndexCalls = 0;
      check(![].includes(1, { valueOf() { zeroLengthFromIndexCalls++; return 0; } }) &&
        zeroLengthFromIndexCalls === 0, 'empty input returns before converting fromIndex');
      check(![].includes(1, { valueOf() { throw new Error('must not convert'); } }),
        'empty input ignores abrupt fromIndex coercion');
      throwsTypeError(function() { [1].includes(1, Symbol('fromIndex')); }, 'Symbol fromIndex throws');

      const order = [];
      let lengthGets = 0;
      const lengthValue = {
        [Symbol.toPrimitive](hint) { order.push('length:' + hint); return 3; }
      };
      const proxy = new Proxy({ length: lengthValue, 0: 'zero', 1: 'one', 2: 'two' }, {
        get(target, key, receiver) {
          order.push('get:' + String(key));
          if (key === 'length') lengthGets++;
          return Reflect.get(target, key, receiver);
        },
        has() { throw new Error('includes must use Get, not HasProperty'); }
      });
      const fromIndex = { valueOf() { order.push('fromIndex'); return 0.9; } };
      check(method.call(proxy, 'zero', fromIndex), 'proxy arraylike search');
      check(lengthGets === 1 && order.join(',') === 'get:length,length:number,fromIndex,get:0',
        'length is read and converted before fromIndex, then indexed Get is used');

      const largeIndex = 4294967296;
      const largeArrayLike = { length: largeIndex + 1 };
      largeArrayLike[largeIndex] = 'last';
      check(method.call(largeArrayLike, 'last', largeIndex), 'generic lengths and indices exceed uint32');

      const typed = new Uint8Array([3, 9]);
      check(method.call(typed, 9), 'generic typed-array receiver');

      const shrinkingBuffer = new ArrayBuffer(4, { maxByteLength: 8 });
      const fixedView = new Uint8Array(shrinkingBuffer, 0, 4);
      const shrinkDuringFromIndex = { valueOf() { shrinkingBuffer.resize(2); return 0; } };
      check(method.call(fixedView, undefined, shrinkDuringFromIndex),
        'typed-array indexed Get sees an out-of-bounds fixed view after fromIndex coercion');

      const growingBuffer = new ArrayBuffer(2, { maxByteLength: 4 });
      const trackingView = new Uint8Array(growingBuffer);
      const growDuringFromIndex = { valueOf() {
        growingBuffer.resize(4);
        trackingView[2] = 9;
        return 0;
      } };
      check(!method.call(trackingView, 9, growDuringFromIndex),
        'length-tracking typed array uses the length captured before fromIndex coercion');

      const lengthError = new Error('length conversion');
      let lengthCaught;
      try {
        method.call({ length: { valueOf() { throw lengthError; } } }, 'x');
      } catch (error) { lengthCaught = error; }
      check(lengthCaught === lengthError, 'length coercion abrupt completion propagates');
      const indexError = new Error('indexed get');
      let indexCaught;
      try {
        method.call(new Proxy({ length: 1 }, { get(target, key) {
          if (key === '0') throw indexError;
          return Reflect.get(target, key);
        } }), 'x');
      } catch (error) { indexCaught = error; }
      check(indexCaught === indexError, 'indexed Get abrupt completion propagates');

      print('Array.prototype.includes ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Array.prototype.includes ok\n");
}
