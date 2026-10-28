use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_to_reversed_is_generic_dense_and_observes_live_indexed_reads() {
    let source = r#"
      function check(value, message) {
        if (!value) throw new Error('Array.toReversed: ' + message);
      }
      var method = Array.prototype.toReversed;
      check(method.name === 'toReversed' && method.length === 0, 'builtin metadata');
      var descriptor = Object.getOwnPropertyDescriptor(Array.prototype, 'toReversed');
      check(descriptor.value === method && descriptor.writable && !descriptor.enumerable && descriptor.configurable,
        'method descriptor');
      check(Object.getOwnPropertyNames(method).join(',') === 'length,name', 'nonconstructible builtin metadata');
      var lengthDescriptor = Object.getOwnPropertyDescriptor(method, 'length');
      var nameDescriptor = Object.getOwnPropertyDescriptor(method, 'name');
      check(lengthDescriptor.value === 0 && !lengthDescriptor.writable && !lengthDescriptor.enumerable &&
        lengthDescriptor.configurable, 'length descriptor');
      check(nameDescriptor.value === 'toReversed' && !nameDescriptor.writable && !nameDescriptor.enumerable &&
        nameDescriptor.configurable, 'name descriptor');
      check([1, 2, 3].toSpliced(1, 1, 9).join(',') === '1,9,3', 'toSpliced prelude remains installed');
      check([1, 2, 3].with(1, 9).join(',') === '1,9,3', 'with prelude remains installed');
      var constructError = false;
      try { new method(); } catch (error) { constructError = error instanceof TypeError; }
      check(constructError, 'method is not a constructor');

      var input = [1, 2, 3], reversed = input.toReversed();
      check(reversed.join(',') === '3,2,1' && input.join(',') === '1,2,3', 'fresh reversed result');
      check(reversed !== input && Object.getPrototypeOf(reversed) === Array.prototype, 'fresh intrinsic array');
      var sparse = Array(3); sparse[0] = 'first'; sparse[2] = 'last';
      var dense = sparse.toReversed();
      check(dense.length === 3 && dense[0] === 'last' && dense[1] === undefined && dense[2] === 'first',
        'holes become undefined values');
      check(Object.hasOwn(dense, '0') && Object.hasOwn(dense, '1') && Object.hasOwn(dense, '2'),
        'result indices are own dense data properties');

      var order = '';
      var receiver = {
        get length() { order += 'l'; return 3; },
        get 2() { order += '2'; this.length = 1; return 'c'; },
        get 1() { order += '1'; return 'b'; },
        get 0() { order += '0'; return 'a'; }
      };
      var copied = method.call(receiver);
      check(order === 'l210', 'length snapshots before descending indexed Gets');
      check(copied.join(',') === 'c,b,a', 'later reads use captured length');

      var inherited = Object.create({1:'middle', 0:'first'});
      inherited.length = 2;
      var fromPrototype = method.call(inherited);
      check(fromPrototype.join(',') === 'middle,first', 'generic inherited indexed reads');

      var setterCalls = 0, previous = Object.getOwnPropertyDescriptor(Array.prototype, '0');
      Object.defineProperty(Array.prototype, '0', { configurable:true, set:function(){ setterCalls++; } });
      try {
        var protectedResult = method.call({length:1, 0:'own'});
        check(setterCalls === 0 && Object.hasOwn(protectedResult, '0') && protectedResult[0] === 'own',
          'creation bypasses inherited indexed setters');
      } finally {
        if (previous) Object.defineProperty(Array.prototype, '0', previous);
        else delete Array.prototype[0];
      }

      var nullError = false;
      try { method.call(null); } catch (error) { nullError = error instanceof TypeError; }
      check(nullError, 'null receiver rejects');
      var hugeLengthError = false;
      try { method.call({length:2147483648}); } catch (error) { hugeLengthError = error instanceof RangeError; }
      check(hugeLengthError, 'runtime size limit rejects before indexed reads');
      hugeLengthError = false;
      try { method.call({length:2147483647}); } catch (error) { hugeLengthError = error instanceof RangeError; }
      check(hugeLengthError, 'maximum i32 length rejects before an impractical backing allocation');

      var unscopables = Array.prototype[Symbol.unscopables];
      check(Object.getPrototypeOf(unscopables) === null && unscopables.toReversed === true,
        'Array unscopables entry');
      var unscopablesDescriptor = Object.getOwnPropertyDescriptor(Array.prototype, Symbol.unscopables);
      check(unscopablesDescriptor.value === unscopables && !unscopablesDescriptor.writable &&
        !unscopablesDescriptor.enumerable && unscopablesDescriptor.configurable,
        'unscopables descriptor');
      var entryDescriptor = Object.getOwnPropertyDescriptor(unscopables, 'toReversed');
      check(entryDescriptor.value === true && entryDescriptor.writable && entryDescriptor.enumerable &&
        entryDescriptor.configurable, 'unscopables entry descriptor');
      print('Array.toReversed ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Array.toReversed ok\n"
    );
}
