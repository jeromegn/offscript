use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn map_and_set_storage_ignores_mutable_array_prototype_slots_and_push() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('collections: ' + message); }
      function exercise(label) {
        var map = new Map(), set = new Set(), identity = {};
        for (var i = 0; i < 40; i++) {
          map.set(i, 'v' + i);
          set.add(i);
        }
        map.set(identity, 'identity');
        set.add(identity);
        var mapState = JAWSM.collectionState(map), setState = JAWSM.collectionState(set);
        check(Array.isArray(mapState.buckets) && Array.isArray(setState.buckets) &&
          Object.getPrototypeOf(mapState.buckets) === null && Object.getPrototypeOf(setState.buckets) === null,
          label + ': buckets retain indexed arrays without inherited slots');
        check(map.size === 41 && map.get(0) === 'v0' && map.get(39) === 'v39' &&
          map.get(identity) === 'identity', label + ': Map lookup and object key identity');
        check(set.size === 41 && set.has(0) && set.has(39) && set.has(identity),
          label + ': Set membership and object identity');

        var mapIterator = map.keys(), mapStep, mapCount = 0, firstMapKey, lastMapKey;
        while (!(mapStep = mapIterator.next()).done) {
          if (mapCount === 0) firstMapKey = mapStep.value;
          lastMapKey = mapStep.value;
          mapCount++;
        }
        var setIterator = set.values(), setStep, setCount = 0, firstSetValue, lastSetValue;
        while (!(setStep = setIterator.next()).done) {
          if (setCount === 0) firstSetValue = setStep.value;
          lastSetValue = setStep.value;
          setCount++;
        }
        check(mapCount === 41 && firstMapKey === 0 && lastMapKey === identity,
          label + ': Map insertion order survives rehash');
        check(setCount === 41 && firstSetValue === 0 && lastSetValue === identity,
          label + ': Set insertion order survives rehash');
      }

      var originalPush = Array.prototype.push;
      try {
        Array.prototype.push = function () { throw new Error('collection storage called mutable push'); };
        exercise('replaced push');
      } finally { Array.prototype.push = originalPush; }

      var priorZero = Object.getOwnPropertyDescriptor(Array.prototype, '0');
      var inheritedReads = 0, inheritedWrites = 0;
      try {
        Object.defineProperty(Array.prototype, '0', {
          configurable: true,
          get: function () { inheritedReads++; throw new Error('collection storage read inherited index'); },
          set: function () { inheritedWrites++; throw new Error('collection storage wrote inherited index'); }
        });
        exercise('poisoned index');
      } finally {
        if (priorZero) Object.defineProperty(Array.prototype, '0', priorZero);
        else delete Array.prototype[0];
      }
      check(inheritedReads === 0 && inheritedWrites === 0,
        'Map and Set buckets and ordered slots do not observe inherited numeric accessors');
      print('collection prototype safety ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "collection prototype safety ok\n"
    );
}
