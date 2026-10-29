use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn iterator_take_and_drop_are_lazy_and_preserve_step_order() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('Iterator take/drop: ' + label); }
      function same(actual, expected, label) { check(actual === expected, label); }
      var take = Iterator.prototype.take, drop = Iterator.prototype.drop;
      check(take.name === 'take' && take.length === 1 && drop.name === 'drop' && drop.length === 1,
        'method metadata');
      check(!Object.prototype.hasOwnProperty.call(take, 'prototype') &&
        !Object.prototype.hasOwnProperty.call(drop, 'prototype'), 'methods are non-constructible');
      var descriptor = Object.getOwnPropertyDescriptor(Iterator.prototype, 'take');
      check(descriptor.value === take && descriptor.writable && !descriptor.enumerable && descriptor.configurable,
        'prototype descriptor');

      var nextGets = 0, nextCalls = 0, returnCalls = 0, value = 0;
      var sourceIterator = {
        get next() {
          nextGets++;
          return function() {
            nextCalls++;
            return value < 5 ? { value: ++value, done: false } : { done: true };
          };
        },
        return: function() { returnCalls++; return {}; }
      };
      var limited = take.call(sourceIterator, 2.9);
      check(nextGets === 1 && nextCalls === 0, 'take converts then reads next once without stepping');
      same(limited.next().value, 1, 'take first value');
      same(limited.next().value, 2, 'take second value');
      check(nextCalls === 2 && returnCalls === 0, 'take remains lazy through its final yield');
      check(limited.next().done && nextCalls === 2 && returnCalls === 1, 'take closes only on the next demand');
      check(limited.next().done && returnCalls === 1, 'take completion is sticky');

      var skippedGets = 0, skippedCalls = 0, readValues = 0;
      var skipSource = {
        get next() {
          skippedGets++;
          return function() {
            skippedCalls++;
            var current = skippedCalls;
            return {
              get done() { return current > 4; },
              get value() { readValues++; return current; }
            };
          };
        }
      };
      var dropped = drop.call(skipSource, 2);
      check(skippedGets === 1 && skippedCalls === 0, 'drop does not advance during creation');
      same(dropped.next().value, 3, 'drop yields the first non-dropped value');
      check(skippedCalls === 3 && readValues === 1, 'drop uses IteratorStep without reading skipped values');
      same(dropped.next().value, 4, 'drop continues from its cached next method');
      check(skippedGets === 1 && skippedCalls === 4, 'drop caches next exactly once');

      var effectOrder = [];
      var orderedSource = { get next() { effectOrder.push('next'); return function() { return {done:true}; }; } };
      take.call(orderedSource, { valueOf: function() { effectOrder.push('limit'); return 1; } });
      check(effectOrder.join(',') === 'limit,next', 'limit conversion precedes GetIteratorDirect');

      var order = '', abruptValue = new Error('dropped value must not be read');
      var ordered = drop.call({
        next: (function() {
          var index = 0;
          return function() {
            index++;
            if (index === 1) return { get done() { order += 'd'; return false; }, get value() { throw abruptValue; } };
            return { get done() { order += 'd'; return index > 2; }, get value() { order += 'v'; return 9; } };
          };
        })()
      }, 1);
      same(ordered.next().value, 9, 'drop ignores the skipped value getter');
      same(order, 'ddv', 'drop reads done before the yielded value');

      var effects = [], closed = 0, nextGetterCalls = 0, closeMarker = new Error('close should be suppressed');
      var invalidLimitSource = {
        get next() { nextGetterCalls++; throw new Error('next must not be read'); },
        return: function() { closed++; throw closeMarker; }
      };
      var invalidLimit = { valueOf: function() { effects.push('coerce'); return NaN; } };
      try { take.call(invalidLimitSource, invalidLimit); throw new Error('NaN should throw'); }
      catch (error) { check(error instanceof RangeError, 'NaN RangeError beats close error'); }
      check(effects.join(',') === 'coerce' && closed === 1 && nextGetterCalls === 0,
        'invalid limit converts then closes without reading next');

      closed = 0;
      var conversionMarker = new Error('conversion');
      try {
        drop.call({ get next() { nextGetterCalls++; return function() {}; }, return: function() { closed++; throw closeMarker; } },
          { valueOf: function() { throw conversionMarker; } });
        throw new Error('conversion should throw');
      } catch (error) { check(error === conversionMarker, 'abrupt limit completion wins over close error'); }
      check(closed === 1 && nextGetterCalls === 0, 'abrupt conversion closes before GetIteratorDirect');

      var receiverCoercion = 0;
      try { take.call(null, { valueOf: function() { receiverCoercion++; return 1; } }); }
      catch (error) { check(error instanceof TypeError, 'non-object receiver throws'); }
      check(receiverCoercion === 0, 'receiver check precedes ToNumber');

      var maxClosed = 0, maxNextGets = 0;
      check(Number.MAX_SAFE_INTEGER === 9007199254740991 &&
        Number.MAX_SAFE_INTEGER + 1 > Number.MAX_SAFE_INTEGER, 'MAX_SAFE_INTEGER numeric baseline');
      try {
        drop.call({ get next() { maxNextGets++; return function() {}; }, return: function() { maxClosed++; return {}; } },
          Number.MAX_SAFE_INTEGER + 1);
        throw new Error('limit above maximum safe integer should throw');
      } catch (error) { check(error instanceof RangeError,
        'finite limit above MAX_SAFE_INTEGER is rejected; got ' + error.name + ' for ' + (Number.MAX_SAFE_INTEGER + 1)); }
      check(maxClosed === 1 && maxNextGets === 0, 'range failure closes before reading next');

      var getterCloseCalls = 0, getterMarker = new Error('next getter'), getterCaught;
      try {
        take.call({ get next() { throw getterMarker; }, return: function() { getterCloseCalls++; return {}; } }, 1);
      } catch (error) { getterCaught = error; }
      check(getterCaught === getterMarker && getterCloseCalls === 0,
        'GetIteratorDirect next getter error does not close');

      var shortReturnCalls = 0, short = take.call({
        next: (function() { var called = false; return function() { if (called) return {done:true}; called = true; return {done:false,value:7}; }; })(),
        return: function() { shortReturnCalls++; return {}; }
      }, 5);
      same(short.next().value, 7, 'short source value');
      check(short.next().done && shortReturnCalls === 0, 'natural exhaustion of take does not call return');

      var infiniteSourceCalls = 0;
      var infiniteDrop = drop.call({ next: function() { infiniteSourceCalls++; return {done:true}; } }, Infinity);
      check(infiniteDrop.next().done && infiniteSourceCalls === 1, 'drop Infinity skips until natural exhaustion');
      var infiniteTakeCalls = 0;
      var infiniteTake = take.call({ next: function() { infiniteTakeCalls++; return {done:false,value:infiniteTakeCalls}; } }, Infinity);
      same(infiniteTake.next().value, 1, 'take Infinity yields values');
      check(infiniteTakeCalls === 1, 'take Infinity does not close or preconsume');

      print('Iterator take/drop ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Iterator take/drop ok\n");
}

#[test]
fn iterator_take_and_drop_close_and_reject_reentrancy_correctly() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('Iterator take/drop: ' + label); }
      var returnCalls = 0, reentrantTypeError = false, helper;
      helper = Iterator.from({
        next: function() { return { done: false, value: 1 }; },
        return: function() {
          returnCalls++;
          try { helper.next(); } catch (error) { reentrantTypeError = error instanceof TypeError; }
          return {};
        }
      }).take(1);
      check(helper.next().value === 1, 'take yields before closing');
      check(helper.next().done && returnCalls === 1 && reentrantTypeError,
        'take closes under the reentrancy guard after the limit');
      check(helper.next().done && returnCalls === 1, 'take does not forward return after completion');

      var closes = 0, stepError = new Error('next'), source = {
        next: function() { throw stepError; },
        return: function() { closes++; return {}; }
      };
      var dropped = Iterator.prototype.drop.call(source, 1), caught;
      try { dropped.next(); } catch (error) { caught = error; }
      check(caught === stepError && closes === 0 && dropped.next().done,
        'drop step abrupt completion propagates without closing');

      var closeMarker = new Error('close'), closeCalls = 0;
      var zero = Iterator.prototype.take.call({
        next: function() { throw new Error('take(0) must not step'); },
        return: function() { closeCalls++; throw closeMarker; }
      }, 0);
      var caughtClose;
      try { zero.next(); } catch (error) { caughtClose = error; }
      check(caughtClose === closeMarker && closeCalls === 1 && zero.next().done,
        'take(0) closes before stepping and completes after a close error');

      var unopenedClose = 0;
      var unopened = Iterator.prototype.drop.call({
        next: function() { throw new Error('drop should be lazy'); },
        return: function() { unopenedClose++; return {}; }
      }, 1);
      check(unopened.return().done && unopenedClose === 1 && unopened.next().done,
        'explicit return closes an unstarted drop helper');
      print('Iterator take/drop abrupt semantics ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Iterator take/drop abrupt semantics ok\n");
}
