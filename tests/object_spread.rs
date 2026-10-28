use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn object_spread_copies_live_enumerable_own_values_in_key_order() {
    let source = r#"
      function check(value, msg) { if (!value) throw new Error('object spread: ' + msg); }
      var sym = Symbol('s'), deleted = Symbol('deleted'), added = Symbol('added');
      var source = {}, log = '';
      Object.defineProperty(source, 'first', { enumerable: true, configurable: true, get: function () {
        log += 'a'; delete source.second; delete source[deleted]; source.later = 6; source[added] = 7; return 1;
      } });
      Object.defineProperty(source, 'second', { enumerable: true, configurable: true, get: function () { log += 'b'; return 2; } });
      Object.defineProperty(source, 'hidden', { enumerable: false, value: 3 });
      source[sym] = 4; source[deleted] = 5;
      var copied = { before: 0, ...source, after: 8 };
      check(log === 'a' && copied.first === 1 && !('second' in copied) && !('hidden' in copied), 'snapshotted keys and rechecked descriptors');
      check(copied[sym] === 4 && !(deleted in copied) && !(added in copied) && !('later' in copied), 'symbols are snapshotted before getters');
      check(Object.keys(copied).join(',') === 'before,first,after', 'own keys and source order');
      var descriptor = Object.getOwnPropertyDescriptor(copied, 'first');
      check(descriptor.value === 1 && descriptor.writable && descriptor.enumerable && descriptor.configurable && descriptor.get === undefined, 'copy creates data property');
      var object = { ...null, ...undefined, ...'ab', ...[9,,11] };
      check(object[0] === 9 && object[1] === 'b' && object[2] === 11, 'nullish, string and sparse array sources');
      var calls = 0;
      Object.defineProperty(Object.prototype, 'blocked', { configurable: true, set: function() { calls++; } });
      try { var direct = { ...{ blocked: 4 } }; check(direct.blocked === 4 && calls === 0, 'copy ignores inherited setters'); }
      finally { delete Object.prototype.blocked; }
      var protoKey = JSON.parse('{"__proto__":17}');
      var protoCopy = { ...protoKey };
      check(Object.getPrototypeOf(protoCopy) === Object.prototype && Object.prototype.hasOwnProperty.call(protoCopy, '__proto__') && protoCopy.__proto__ === 17, 'proto key is data');

      var setterCalls = 0;
      var accessorTarget = { get value() { return -1; }, set value(v) { setterCalls++; } };
      var accessorCopy = { ...accessorTarget, ...{ value: 12 } };
      var accessorDescriptor = Object.getOwnPropertyDescriptor(accessorCopy, 'value');
      check(accessorCopy.value === 12 && setterCalls === 0 && accessorDescriptor.get === undefined && accessorDescriptor.set === undefined && accessorDescriptor.writable,
        'spread defines data property over an earlier literal accessor');

      var inheritedSymbol = Symbol('inherited'), inheritedCalls = 0;
      var inherited = { inheritedName: 1 };
      inherited[inheritedSymbol] = 2;
      Object.defineProperty(inherited, 'inheritedGetter', { enumerable: true, get: function () { inheritedCalls++; return 3; } });
      var ownOnly = Object.create(inherited);
      ownOnly.own = 4;
      var ownOnlyCopy = { ...ownOnly };
      check(ownOnlyCopy.own === 4 && !('inheritedName' in ownOnlyCopy) && !(inheritedSymbol in ownOnlyCopy) && inheritedCalls === 0,
        'inherited enumerable string and symbol keys are omitted');

      var readded = Symbol('readded'), symbolSource = {};
      Object.defineProperty(symbolSource, 'mutate', { enumerable: true, configurable: true, get: function () {
        delete symbolSource[readded];
        Object.defineProperty(symbolSource, readded, { value: 22, enumerable: true, configurable: true, writable: true });
        return 1;
      } });
      symbolSource[readded] = 2;
      var readdedCopy = { ...symbolSource };
      check(readdedCopy.mutate === 1 && readdedCopy[readded] === 22,
        'a snapshotted symbol is rechecked after deletion and readdition');

      var changedEnumerable = { first: 1 };
      Object.defineProperty(changedEnumerable, 'later', { value: 2, enumerable: true, configurable: true });
      Object.defineProperty(changedEnumerable, 'first', { enumerable: true, configurable: true, get: function () {
        Object.defineProperty(changedEnumerable, 'later', { value: 2, enumerable: false, configurable: true });
        return 1;
      } });
      var changedEnumerableCopy = { ...changedEnumerable };
      check(changedEnumerableCopy.first === 1 && !('later' in changedEnumerableCopy),
        'enumerability is rechecked after an earlier getter');

      var ordered = {}, order = '', orderSymbol = Symbol('order');
      Object.defineProperty(ordered, 'b', { enumerable: true, get: function () { order += 'b'; return 1; } });
      Object.defineProperty(ordered, '10', { enumerable: true, get: function () { order += '10,'; return 2; } });
      Object.defineProperty(ordered, '2', { enumerable: true, get: function () { order += '2,'; return 3; } });
      Object.defineProperty(ordered, 'a', { enumerable: true, get: function () { order += 'a'; return 4; } });
      Object.defineProperty(ordered, orderSymbol, { enumerable: true, get: function () { order += 's'; return 5; } });
      var orderedCopy = { ...ordered };
      check(order === '2,10,bas' && orderedCopy[2] === 3 && orderedCopy[10] === 2 && orderedCopy.b === 1 && orderedCopy.a === 4 && orderedCopy[orderSymbol] === 5,
        'integer keys precede insertion-ordered strings, followed by symbols');

      var wrappers = { ...42, ...true, ...Symbol('primitive'), ...BigInt(3) };
      check(Object.keys(wrappers).length === 0 && Object.getOwnPropertySymbols(wrappers).length === 0,
        'number, boolean, symbol and BigInt wrappers contribute no enumerable own keys');

      var spreadSource = { resumed: 42 };
      function* spreadAfterYield() {
        var prefix = { before: 1 };
        yield 'pause';
        var resumedCopy = { ...prefix, ...spreadSource };
        return resumedCopy;
      }
      var spreadIterator = spreadAfterYield();
      check(spreadIterator.next().value === 'pause', 'generator pauses before object spread');
      var resumedResult = spreadIterator.next();
      check(resumedResult.done && resumedResult.value.before === 1 && resumedResult.value.resumed === 42,
        'object literal spread works after generator resumption');

      var error = {}, caught = false;
      try { var failure = { ...{ get bad() { throw error; } } }; }
      catch (e) { caught = e === error; }
      check(caught, 'getter exception is propagated');
      var finalizations = 0, nestedCaught = false, nestedMarker = {};
      try {
        try { var nestedFailure = { before: 1, ...{ get bad() { throw nestedMarker; } } }; }
        finally { finalizations++; }
      } catch (e) { nestedCaught = e === nestedMarker; }
      check(nestedCaught && finalizations === 1, 'spread cleanup preserves a thrown value through nested try/finally');

      function* partialSpreadAfterYield() {
        var partial = { before: 1, ...(yield 'spread source'), after: (yield 'later property') };
        return partial;
      }
      var partialIterator = partialSpreadAfterYield();
      check(partialIterator.next().value === 'spread source', 'generator suspends while evaluating spread source');
      check(partialIterator.next({ middle: 2 }).value === 'later property', 'generator resumes and keeps the partial spread target');
      var partialResult = partialIterator.next(3);
      check(partialResult.done && partialResult.value.before === 1 && partialResult.value.middle === 2 && partialResult.value.after === 3,
        'partial target survives a second generator suspension');
      print('object spread ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "object spread ok\n");
}

#[test]
fn object_spread_temporary_roots_survive_async_suspension() {
    let source = r#"
      async function copyAfterAwait() {
        var copied = { before: 1, ...{ middle: 2 }, after: await Promise.resolve(3) };
        return copied;
      }
      copyAfterAwait().then(function (result) {
        if (result.before !== 1 || result.middle !== 2 || result.after !== 3) throw new Error('async object spread lost its target');
        print('async object spread ok');
      });
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "async object spread ok\n");
}
