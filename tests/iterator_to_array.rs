use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn iterator_to_array_follows_direct_iterator_semantics() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      function throwsTypeError(callback, label) {
        var error;
        try { callback(); } catch (caught) { error = caught; }
        check(error instanceof TypeError, label);
      }

      var method = Iterator.prototype.toArray;
      var descriptor = Object.getOwnPropertyDescriptor(Iterator.prototype, 'toArray');
      check(typeof method === 'function' && method.name === 'toArray' && method.length === 0,
        'method metadata');
      check(descriptor.value === method && descriptor.writable && !descriptor.enumerable && descriptor.configurable,
        'method descriptor');
      check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), 'method is non-constructible');
      throwsTypeError(function() { new method(); }, 'constructing the method throws');
      throwsTypeError(function() { method.call(null); }, 'null receiver throws');
      var numberNextGets = 0;
      Object.defineProperty(Number.prototype, 'next', { configurable:true, get:function() { numberNextGets++; throw new Error('must not read'); } });
      throwsTypeError(function() { method.call(0); }, 'number receiver throws');
      check(numberNextGets === 0, 'non-object validation precedes next lookup');
      delete Number.prototype.next;

      var nextGets = 0, nextCalls = 0, valueGets = 0;
      var iterator = {
        get next() {
          nextGets++;
          return function() {
            nextCalls++;
            if (nextCalls <= 3) return { value:nextCalls, done:0 };
            return { get value() { valueGets++; throw new Error('done value must not be read'); }, done:'done' };
          };
        }
      };
      var values = method.call(iterator);
      check(values instanceof Array && Object.getPrototypeOf(values) === Array.prototype,
        'result is an Array');
      check(values.length === 3 && values[0] === 1 && values[1] === 2 && values[2] === 3,
        'all yielded values are collected');
      check(nextGets === 1 && nextCalls === 4 && valueGets === 0,
        'next is cached once and done precedes value');

      throwsTypeError(function() { Iterator.prototype.toArray.call({ next:function() { return 1; } }); }, 'primitive result throws');

      var fromNextGets = 0, fromNextCalls = 0;
      var fromIterator = {
        get next() {
          fromNextGets++;
          var current = 0;
          return function() {
            fromNextCalls++;
            return current < 4 ? { value:++current, done:false } : { done:true };
          };
        }
      };
      var fromValues = Iterator.from(fromIterator).toArray();
      check(fromNextGets === 1 && fromNextCalls === 5 && fromValues.join(',') === '1,2,3,4',
        'Iterator.from caches underlying next once during toArray consumption');

      var inheritedSetCalls = 0;
      Object.defineProperty(Array.prototype, '0', { configurable:true, set:function() { inheritedSetCalls++; } });
      var withInheritedSetter = Iterator.prototype.toArray.call({
        next:function() {
          if (this.finished) return { done:true };
          this.finished = true;
          return { done:false, value:17 };
        }
      });
      delete Array.prototype[0];
      check(inheritedSetCalls === 0 && withInheritedSetter[0] === 17,
        'result elements use CreateDataProperty semantics');

      var largeIndex = 0;
      var grown = Iterator.prototype.toArray.call({
        next:function() { return largeIndex < 128 ? { done:false, value:largeIndex++ } : { done:true }; }
      });
      check(grown.length === 128 && grown[0] === 0 && grown[127] === 127,
        'result grows across backing-array capacity boundaries');
    "#;

    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(&source, options).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "");
    }
}

#[test]
fn iterator_to_array_propagates_abrupt_steps_without_iterator_close() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var closeCalls = 0;
      var close = function() { closeCalls++; throw new Error('close must not run'); };
      var expected = new Error('next getter');
      var getterIterator = { get next() { throw expected; }, return:close };
      try { Iterator.prototype.toArray.call(getterIterator); throw new Error('next getter should throw'); }
      catch (error) { check(error === expected, 'next getter completion preserved'); }
      check(closeCalls === 0, 'next getter abrupt completion does not close');

      expected = new Error('next call');
      var callIterator = { next:function() { throw expected; }, return:close };
      try { Iterator.prototype.toArray.call(callIterator); throw new Error('next call should throw'); }
      catch (error) { check(error === expected, 'next call completion preserved'); }
      check(closeCalls === 0, 'next call abrupt completion does not close');

      var invalidIterator = { next:1, return:close };
      try { Iterator.prototype.toArray.call(invalidIterator); throw new Error('non-callable next should throw'); }
      catch (error) { check(error instanceof TypeError, 'non-callable next TypeError'); }
      check(closeCalls === 0, 'non-callable next does not close');

      var badResult = { next:function() { return null; }, return:close };
      try { Iterator.prototype.toArray.call(badResult); throw new Error('non-object result should throw'); }
      catch (error) { check(error instanceof TypeError, 'non-object result TypeError'); }
      check(closeCalls === 0, 'non-object result does not close');

      expected = new Error('done getter');
      var doneIterator = { next:function() { return { get done() { throw expected; } }; }, return:close };
      try { Iterator.prototype.toArray.call(doneIterator); throw new Error('done getter should throw'); }
      catch (error) { check(error === expected, 'done getter completion preserved'); }
      check(closeCalls === 0, 'done getter abrupt completion does not close');

      expected = new Error('value getter');
      var valueIterator = { next:function() { return { done:false, get value() { throw expected; } }; }, return:close };
      try { Iterator.prototype.toArray.call(valueIterator); throw new Error('value getter should throw'); }
      catch (error) { check(error === expected, 'value getter completion preserved'); }
      check(closeCalls === 0, 'value getter abrupt completion does not close');

      var completed = 0;
      var inherited = Object.create({ next:function() { return completed++ < 2 ? { done:false, value:completed } : { done:true }; } });
      check(Iterator.prototype.toArray.call(inherited).join(',') === '1,2', 'plain and inherited iterator protocol');
      print('iterator toArray abrupt semantics ok');
    "#;

    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "iterator toArray abrupt semantics ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
