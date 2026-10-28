use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn map_group_by_preserves_key_identity_order_and_iterator_close() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Map.groupBy: ' + message); }
      var method = Map.groupBy;
      var descriptor = Object.getOwnPropertyDescriptor(Map, 'groupBy');
      check(method.name === 'groupBy' && method.length === 2, 'builtin metadata');
      check(descriptor.writable && descriptor.configurable && !descriptor.enumerable,
        'static method descriptor');
      check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), 'no own prototype');
      var constructRejected = false;
      try { new method([], function () {}); } catch (error) { constructRejected = error instanceof TypeError; }
      check(constructRejected, 'not constructible');

      var callbacks = [];
      function classify(value, index) {
        callbacks.push([value, index, this === globalThis]);
        return value % 2 ? 'odd' : 'even';
      }
      var groups = method([1, 2, 3, 4], classify);
      check(groups instanceof Map && groups.size === 2, 'returns a Map');
      check(groups.get('odd').join(',') === '1,3' && groups.get('even').join(',') === '2,4',
        'groups preserve item order');
      check(callbacks.length === 4 && callbacks[0][1] === 0 && callbacks[3][1] === 3 &&
        callbacks.every(function (entry) { return entry[2]; }), 'index arguments and undefined callback this');
      var keyIterator = groups.keys();
      check(keyIterator.next().value === 'odd' && keyIterator.next().value === 'even', 'group key insertion order');

      var nanGroups = method([NaN, NaN, 0, -0], function (value) { return value; });
      check(nanGroups.size === 2 && nanGroups.get(NaN).length === 2 && nanGroups.get(0).length === 2,
        'SameValueZero keys and negative-zero normalization');
      var objectKey = {}, symbolKey = Symbol('key');
      var identityGroups = method([objectKey, symbolKey, objectKey], function (value) { return value; });
      check(identityGroups.get(objectKey).length === 2 && identityGroups.get(symbolKey)[0] === symbolKey,
        'object and symbol keys preserve identity');
      var innerGroups;
      var outerGroups = method(['outer', 'again'], function (value) {
        if (value === 'outer') innerGroups = method([1, 2, 1], function () { return 'inner'; });
        return value;
      });
      check(outerGroups.get('outer')[0] === 'outer' && outerGroups.get('again')[0] === 'again' &&
        innerGroups.get('inner').join(',') === '1,2,1', 'recursive calls keep per-invocation descriptors and state');

      var getterCalls = 0, invalidCallbackFirst = false;
      var lazyIterable = {};
      Object.defineProperty(lazyIterable, Symbol.iterator, {get:function(){getterCalls++; return function(){};}});
      try { method(lazyIterable, null); } catch (error) { invalidCallbackFirst = error instanceof TypeError; }
      check(invalidCallbackFirst && getterCalls === 0, 'callback validation precedes iterator lookup');

      var closeCalls = 0, sentinel = {}, closeError = {};
      var closeable = {};
      closeable[Symbol.iterator] = function () {
        return {
          next: function () { return {value: 1, done: false}; },
          return: function () { closeCalls++; throw closeError; }
        };
      };
      var originalThrowPreserved = false;
      try { method(closeable, function () { throw sentinel; }); }
      catch (error) { originalThrowPreserved = error === sentinel; }
      check(originalThrowPreserved && closeCalls === 1, 'callback throw closes iterator and wins over close throw');

      var savedHash = __fsCollectionHash, savedFind = __fsCollectionFind, savedPut = __fsCollectionPut;
      var captureMutationResult;
      try {
        captureMutationResult = method([1, 1, 2], function (value, index) {
          if (index === 0) {
            __fsCollectionHash = __fsCollectionFind = __fsCollectionPut = function () {
              throw new Error('groupBy consulted mutable collection helpers');
            };
          }
          return value;
        });
      } finally {
        __fsCollectionHash = savedHash;
        __fsCollectionFind = savedFind;
        __fsCollectionPut = savedPut;
      }
      check(captureMutationResult.get(1).join(',') === '1,1' && captureMutationResult.get(2)[0] === 2,
        'uses captured hashing and internal insertion despite helper global mutation');

      var savedBind = __fsCollectionBind, bindCalls = 0, lateConstruction;
      try {
        __fsCollectionBind = function (object, state) { bindCalls++; return savedBind(object, state); };
        lateConstruction = method([1, 2], function (value) {
          check(bindCalls === 0, 'result Map has not been constructed during callbacks');
          return value;
        });
      } finally { __fsCollectionBind = savedBind; }
      check(bindCalls > 0 && lateConstruction.get(2)[0] === 2,
        'constructs the result Map after iterator consumption');

      var candidate = 0;
      while ((JAWSM.collectionHash(candidate) & 15) !== 0) candidate++;
      var manyKeys = [];
      for (var i = 0; i < 24; i++) manyKeys[i] = candidate + i;
      var priorZero = Object.getOwnPropertyDescriptor(Array.prototype, '0');
      var inheritedBucketRead = false;
      try {
        Object.defineProperty(Array.prototype, '0', {
          configurable: true,
          get: function () { inheritedBucketRead = true; throw new Error('read inherited bucket'); },
          set: function () { inheritedBucketRead = true; throw new Error('write inherited bucket'); }
        });
        var bucketSafe = method(manyKeys, function (value) { return value; });
        check(bucketSafe.size === 24 && bucketSafe.get(candidate)[0] === candidate,
          'hash bucket reads and rehash ignore inherited numeric accessors');
        var groupBuckets = __fsCollectionState(bucketSafe).buckets;
        check(Array.isArray(groupBuckets) && Object.getPrototypeOf(groupBuckets) === null,
          'groupBy uses indexed arrays without inherited bucket slots');
        var indexedGroup = method([10, 11, 12], function () { return 'same'; });
        check(indexedGroup.get('same').length === 3 &&
          indexedGroup.get('same')[0] === 10 && indexedGroup.get('same')[2] === 12,
          'fresh group writes bypass inherited numeric setters');
      } finally {
        if (priorZero) Object.defineProperty(Array.prototype, '0', priorZero);
        else delete Array.prototype[0];
      }
      check(!inheritedBucketRead, 'bucket storage never reads or writes Array.prototype slots');

      var oldSet = Map.prototype.set;
      try {
        Map.prototype.set = function () { throw new Error('groupBy consulted mutable Map.prototype.set'); };
        var unaffected = method([1, 2], function (value) { return value % 2; });
        check(unaffected instanceof Map && unaffected.get(1)[0] === 1,
          'uses internal Map data instead of public set');
      } finally { Map.prototype.set = oldSet; }
      print('Map.groupBy ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Map.groupBy ok\n"
    );
}
