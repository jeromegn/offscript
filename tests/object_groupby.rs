use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn object_groupby_groups_iterables_with_property_key_semantics() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Object.groupBy: ' + message); }
      var calls = [];
      var groups = Object.groupBy([1, 2, 3, 4, 5], function (value, index) {
        calls.push([value, index, this]);
        return value % 2 ? 'odd' : 'even';
      });
      check(Object.getPrototypeOf(groups) === null, 'result has null prototype');
      check(groups.odd.length === 3 && groups.odd[0] === 1 && groups.odd[2] === 5 &&
        groups.even.length === 2 && groups.even[1] === 4, 'values are grouped in source order');
      check(calls.length === 5 && calls[4][0] === 5 && calls[4][1] === 4 && calls[0][2] === globalThis,
        'callback arguments and sloppy undefined this');

      var keys = Object.groupBy(['z', '__proto__', 'constructor', 'z'], function (value) { return value; });
      check(Object.getPrototypeOf(keys) === null && keys.__proto__[0] === '__proto__' &&
        keys.constructor[0] === 'constructor' && keys.z.length === 2, 'special string keys are safe own groups');
      check(Object.keys(keys).join(',') === 'z,__proto__,constructor', 'group insertion order');
      var numeric = Object.groupBy(['a', 'b', 'c'], function (_, index) { return 2 - index; });
      check(Object.keys(numeric).join(',') === '0,1,2', 'integer keys use ordinary own-key ordering');
      var emptyCallbackCount = 0;
      var emptyGroups = Object.groupBy([], function () { emptyCallbackCount += 1; return 'x'; });
      check(Object.getPrototypeOf(emptyGroups) === null && Object.keys(emptyGroups).length === 0 && emptyCallbackCount === 0,
        'empty input skips callback');
      var stringGroups = Object.groupBy('a💩b', function (value) { return value === '💩' ? 'pair' : 'unit'; });
      check(stringGroups.pair.length === 1 && stringGroups.pair[0] === '💩' &&
        stringGroups.unit.join('') === 'ab', 'string iteration yields code points');

      var keySymbol = Symbol('group');
      var symbols = Object.groupBy([10, 11], function () { return keySymbol; });
      check(Object.getOwnPropertySymbols(symbols).length === 1 && symbols[keySymbol].join(',') === '10,11',
        'symbol keys are preserved');
      var coercions = '';
      var coerced = Object.groupBy([7], function () {
        return { [Symbol.toPrimitive]: function (hint) { coercions += hint; return 'seven'; } };
      });
      check(coercions === 'string' && coerced.seven[0] === 7, 'callback key uses ToPropertyKey string hint');

      var iteratorRead = false;
      var invalidCallbackFirst = false;
      var iterable = {};
      Object.defineProperty(iterable, Symbol.iterator, { get: function () { iteratorRead = true; return function () {}; } });
      try { Object.groupBy(iterable, null); } catch (error) { invalidCallbackFirst = error instanceof TypeError; }
      check(invalidCallbackFirst && !iteratorRead, 'callback validation precedes iterator access');
      var nullItemsRejected = false;
      try { Object.groupBy(null, null); } catch (error) { nullItemsRejected = error instanceof TypeError; }
      check(nullItemsRejected, 'null items rejected before callback validation');

      var closed = false, sentinel = {};
      var closeable = {};
      closeable[Symbol.iterator] = function () {
        var yielded = false;
        return {
          next: function () { if (yielded) return { done: true }; yielded = true; return { done: false, value: 1 }; },
          return: function () { closed = true; throw new Error('close error'); }
        };
      };
      var abruptPreserved = false;
      try { Object.groupBy(closeable, function () { throw sentinel; }); } catch (error) { abruptPreserved = error === sentinel; }
      check(closed && abruptPreserved, 'callback abrupt completion closes iterator and preserves error');

      var nextCloseCalled = false, nextSentinel = {};
      var throwingNext = {};
      throwingNext[Symbol.iterator] = function () {
        return { next: function () { throw nextSentinel; }, return: function () { nextCloseCalled = true; return {}; } };
      };
      var nextAbruptPreserved = false;
      try { Object.groupBy(throwingNext, function () { return 'unused'; }); }
      catch (error) { nextAbruptPreserved = error === nextSentinel; }
      check(nextAbruptPreserved && !nextCloseCalled, 'iterator next abrupt completion propagates without close');

      var keyClose = false;
      var keyIterable = {};
      keyIterable[Symbol.iterator] = function () {
        var yielded = false;
        return {
          next: function () { if (yielded) return { done: true }; yielded = true; return { done: false, value: 2 }; },
          return: function () { keyClose = true; throw new Error('close error'); }
        };
      };
      var keyAbruptPreserved = false;
      try { Object.groupBy(keyIterable, function () { return { toString: function () { throw sentinel; }, valueOf: function () { return 1; } }; }); }
      catch (error) { keyAbruptPreserved = error === sentinel; }
      check(keyClose && keyAbruptPreserved, 'key coercion abrupt completion closes iterator');

      check(Object.groupBy.name === 'groupBy' && Object.groupBy.length === 2, 'builtin metadata');
      check(!Object.prototype.hasOwnProperty.call(Object.groupBy, 'prototype'), 'not constructible');
      var constructorRejected = false;
      try { new Object.groupBy([], function () {}); } catch (error) { constructorRejected = error instanceof TypeError; }
      check(constructorRejected, 'constructor call rejected');
      print('Object.groupBy ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Object.groupBy ok\n"
    );
}
