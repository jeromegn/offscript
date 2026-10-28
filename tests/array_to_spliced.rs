use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_to_spliced_uses_spec_argument_and_copy_order() {
    let source = r#"
      var checks = 0;
      function check(value, message) {
        checks++;
        if (!value) throw new Error('Array.toSpliced check ' + checks + ': ' + message);
      }

      var method = Array.prototype.toSpliced;
      check(method.name === 'toSpliced' && method.length === 2, 'builtin metadata');
      var unscopables = Array.prototype[Symbol.unscopables];
      check(Object.getPrototypeOf(unscopables) === null, 'unscopables has null prototype');
      check(unscopables.at === true && unscopables.copyWithin === true && unscopables.entries === true &&
        unscopables.fill === true && unscopables.find === true && unscopables.findIndex === true &&
        unscopables.findLast === true && unscopables.findLastIndex === true && unscopables.flat === true &&
        unscopables.flatMap === true && unscopables.includes === true && unscopables.keys === true &&
        unscopables.toReversed === true && unscopables.toSorted === true &&
        unscopables.toSpliced === true && unscopables.values === true, 'all standard Array methods are unscopable');
      var unscopablesDescriptor = Object.getOwnPropertyDescriptor(Array.prototype, Symbol.unscopables);
      check(unscopablesDescriptor.configurable === true && unscopablesDescriptor.enumerable === false &&
        unscopablesDescriptor.writable === false && unscopablesDescriptor.value === unscopables,
        'unscopables intrinsic descriptor');
      var toSplicedDescriptor = Object.getOwnPropertyDescriptor(unscopables, 'toSpliced');
      check(toSplicedDescriptor.value === true && toSplicedDescriptor.writable === true &&
        toSplicedDescriptor.enumerable === true && toSplicedDescriptor.configurable === true,
        'toSpliced unscopables descriptor');
      check([1, 2, 3].toSpliced().join(',') === '1,2,3', 'no arguments');
      check([1, 2, 3].toSpliced(1).join(',') === '1', 'one argument deletes to the end');
      check([1, 2, 3].toSpliced(1, undefined).join(',') === '1,2,3', 'explicit undefined deletes nothing');
      check([1, 2, 3].toSpliced(-2, 1, 'x', 'y').join(',') === '1,x,y,3', 'negative start and inserts');
      check([1, 2, 3].toSpliced(Infinity, 0, 4).join(',') === '1,2,3,4', 'positive infinity clamps to length');
      check([1, 2, 3].toSpliced(-Infinity, 1).join(',') === '2,3', 'negative infinity clamps to zero');

      var nullReceiverThrew = false;
      try { method.call(null); } catch (error) { nullReceiverThrew = error instanceof TypeError; }
      check(nullReceiverThrew, 'null receiver throws TypeError');
      nullReceiverThrew = false;
      try { method.call(undefined); } catch (error) { nullReceiverThrew = error instanceof TypeError; }
      check(nullReceiverThrew, 'undefined receiver throws TypeError');
      var savedObject = Object;
      try {
        Object = function() { throw new Error('mutable Object was consulted'); };
        check(method.call([9])[0] === 9, 'definition uses captured Object intrinsic');
      } finally { Object = savedObject; }

      var order = '';
      var receiver = {
        get length() { order += 'l'; return 4; },
        get 0() { order += '0'; return 'a'; },
        get 2() { order += '2'; return 'c'; },
        get 3() { order += '3'; return 'd'; }
      };
      var result = method.call(receiver,
        {valueOf:function(){order += 's'; return 1;}},
        {valueOf:function(){order += 'd'; return 1;}}, 'x');
      check(order === 'lsd023', 'length and coercions precede indexed reads');
      check(result.join(',') === 'a,x,c,d', 'generic receiver copied in index order');

      order = '';
      try {
        method.call(null, {valueOf:function(){order += 's'; return 0;}});
        check(false, 'null receiver throws');
      } catch (error) { check(error instanceof TypeError, 'null receiver TypeError'); }
      check(order === '', 'receiver conversion precedes argument conversion');

      var inherited = Object.create({0:'inherited', 2:'tail'});
      inherited.length = 3;
      var dense = method.call(inherited, 1, 1);
      check(dense.length === 2 && dense[0] === 'inherited' && dense[1] === 'tail', 'inherited indexed reads');
      check(Object.hasOwn(dense, '0') && Object.hasOwn(dense, '1'), 'result indices are own dense data properties');

      var sourceArray = [1, 2];
      var splice = Array.prototype.splice;
      Array.prototype.splice = function(){ throw new Error('mutable splice was called'); };
      try { check(sourceArray.toSpliced(1, 1, 3).join(',') === '1,3', 'does not call mutable splice'); }
      finally { Array.prototype.splice = splice; }

      var setterCalls = 0;
      var previous = Object.getOwnPropertyDescriptor(Array.prototype, '0');
      Object.defineProperty(Array.prototype, '0', {configurable:true, set:function(){setterCalls++;}});
      try {
        var copied = sourceArray.toSpliced(1, 1, 7);
        check(setterCalls === 0 && Object.hasOwn(copied, '0') && copied[0] === 1,
          'result creation bypasses inherited indexed setters');
      } finally {
        if (previous) Object.defineProperty(Array.prototype, '0', previous);
        else delete Array.prototype[0];
      }

      print('Array.toSpliced ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Array.toSpliced ok\n"
    );
}
