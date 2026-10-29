use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn iterator_map_and_filter_are_lazy_helpers() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var map = Iterator.prototype.map, filter = Iterator.prototype.filter;
      check(map.name === 'map' && map.length === 1 && filter.name === 'filter' && filter.length === 1,
        'helper method metadata');
      check(!Object.prototype.hasOwnProperty.call(map, 'prototype') &&
        !Object.prototype.hasOwnProperty.call(filter, 'prototype'), 'helpers are non-constructible');
      var mapDescriptor = Object.getOwnPropertyDescriptor(Iterator.prototype, 'map');
      check(mapDescriptor.value === map && mapDescriptor.writable && !mapDescriptor.enumerable &&
        mapDescriptor.configurable, 'method descriptor');

      var gets = 0, calls = 0, mapped = [];
      var sourceIterator = {
        get next() {
          gets++;
          var value = 0;
          return function() {
            calls++;
            return value < 4 ? { value:++value, done:false } : { done:true };
          };
        }
      };
      var helper = map.call(sourceIterator, function(value, index) {
        mapped.push([value, index]);
        return value * 3;
      });
      check(Object.getPrototypeOf(Object.getPrototypeOf(helper)) === Iterator.prototype,
        'helper inherits from the existing Iterator.prototype');
      var helperPrototype = Object.getPrototypeOf(helper);
      var invalidReceivers = [null, undefined, 1, 'x', Symbol(), {}];
      for (var receiverIndex = 0; receiverIndex < invalidReceivers.length; receiverIndex++) {
        var invalidReceiver = invalidReceivers[receiverIndex];
        try { helperPrototype.next.call(invalidReceiver); throw new Error('next receiver should fail'); }
        catch (error) { check(error instanceof TypeError, 'next rejects invalid receiver ' + receiverIndex); }
        try { helperPrototype.return.call(invalidReceiver); throw new Error('return receiver should fail'); }
        catch (error) { check(error instanceof TypeError, 'return rejects invalid receiver ' + receiverIndex); }
      }
      check(gets === 1 && calls === 0, 'map caches next without consuming source');
      check(helper[Symbol.iterator]() === helper, 'helper is an iterator');
      check(helper.next().value === 3 && helper.next().value === 6, 'map values');
      check(mapped.length === 2 && mapped[0][0] === 1 && mapped[0][1] === 0 &&
        mapped[1][0] === 2 && mapped[1][1] === 1, 'map callback receives value and index');
      check(helper.toArray().join(',') === '9,12' && calls === 5, 'map completes lazily');
      check(helper.next().done === true, 'completed helper stays completed');
      var mapperThis = 1;
      Iterator.from([1]).map(function(value) { 'use strict'; mapperThis = this; return value; }).next();
      check(mapperThis === undefined, 'mapper is called with undefined this');

      var seen = [], filtered = [1, 2, 3, 4, 5].values().filter(function(value, index) {
        seen.push(index);
        return value % 2 === 1;
      }).toArray();
      check(filtered.join(',') === '1,3,5' && seen.join(',') === '0,1,2,3,4', 'filter values and indices');

      var closed = 0, callbackError = new Error('mapper');
      var closeable = Iterator.from({
        next:function() { return { value:10, done:false }; },
        return:function() { closed++; throw new Error('close'); }
      });
      var throwing = closeable.map(function() { throw callbackError; });
      var caught;
      try { throwing.next(); } catch (error) { caught = error; }
      check(caught === callbackError && closed === 1, 'mapper error wins and closes source once');
      check(throwing.next().done === true, 'throwing helper is completed');

      var closeOnReturn = 0;
      var returnHelper = Iterator.from({
        next:function() { return { value:1, done:false }; },
        return:function() { closeOnReturn++; return {}; }
      }).filter(function() { return true; });
      check(returnHelper.return().done === true && closeOnReturn === 1, 'explicit return closes source');

      var startReentryResult, startReturnCalls = 0, startHelper;
      startHelper = Iterator.from({
        next:function() { return { value:1, done:false }; },
        return:function() { startReturnCalls++; startReentryResult = startHelper.next(); return {}; }
      }).map(function(value) { return value; });
      check(startHelper.return().done === true && startReentryResult.done === true && startReturnCalls === 1,
        'return on a never-started helper completes before closing');

      var yieldReentryTypeError = false, yieldReturnCalls = 0;
      var yieldHelper = Iterator.from({
        next:function() { return { value:1, done:false }; },
        return:function() {
          yieldReturnCalls++;
          try { yieldHelper.next(); } catch (error) { yieldReentryTypeError = error instanceof TypeError; }
          return {};
        }
      }).map(function(value) { return value; });
      yieldHelper.next();
      check(yieldHelper.return().done === true && yieldReentryTypeError && yieldReturnCalls === 1,
        'return after yield rejects reentrant helper execution');

      var callbackReentryNext = false, callbackReentryReturn = false;
      var callbackMarker = new Error('callback'), callbackHelper;
      callbackHelper = Iterator.from({
        next:function() { return { value:1, done:false }; },
        return:function() {
          try { callbackHelper.next(); } catch (error) { callbackReentryNext = error instanceof TypeError; }
          try { callbackHelper.return(); } catch (error) { callbackReentryReturn = error instanceof TypeError; }
          return {};
        }
      }).map(function() { throw callbackMarker; });
      var callbackCaught;
      try { callbackHelper.next(); } catch (error) { callbackCaught = error; }
      check(callbackCaught === callbackMarker && callbackReentryNext && callbackReentryReturn,
        'callback abrupt close remains executing during reentrant source return');

      var throwingReturnCalls = 0, throwingReturnHelper = Iterator.from({
        next:function() { return { value:1, done:false }; },
        return:function() { throwingReturnCalls++; throw new Error('close'); }
      }).filter(function() { return true; });
      try { throwingReturnHelper.return(); } catch (error) { check(error.message === 'close', 'close error propagates'); }
      check(throwingReturnHelper.next().done === true && throwingReturnCalls === 1,
        'throwing close completes and releases helper state');

      var invalidClose = 0;
      var invalidNextGets = 0;
      var invalid = { get next() { return function() { return {done:true}; }; },
        return:function() { invalidClose++; return {}; } };
      Object.defineProperty(invalid, 'next', { configurable:true, get:function() { invalidNextGets++; throw new Error('next must not be read'); } });
      try { map.call(invalid, 1); } catch (error) { check(error instanceof TypeError, 'invalid mapper TypeError'); }
      check(invalidClose === 1 && invalidNextGets === 0, 'invalid mapper closes without reading next');
      print('Iterator map/filter ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Iterator map/filter ok\n");
}

#[test]
fn iterator_helper_rejects_reentrant_next_and_does_not_close_on_step_errors() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var helper, reentrantTypeError = false;
      helper = Iterator.from([1].values()).map(function(value) {
        try { helper.next(); } catch (error) { reentrantTypeError = error instanceof TypeError; }
        return value;
      });
      check(helper.next().value === 1 && reentrantTypeError, 'reentrant next throws');

      var closes = 0, expected = new Error('step');
      var sourceIterator = { next:function() { throw expected; },
        return:function() { closes++; return {}; } };
      var stepHelper = Iterator.from(sourceIterator).map(function(value) { return value; });
      var caught;
      try { stepHelper.next(); } catch (error) { caught = error; }
      check(caught === expected && closes === 0, 'step error propagates without closing');
      check(stepHelper.next().done === true, 'abrupt step completes helper');
      print('Iterator helper abrupt semantics ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Iterator helper abrupt semantics ok\n");
}
