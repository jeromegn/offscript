use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn set_is_disjoint_from_observes_live_set_data_and_iterator_close() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Set.isDisjointFrom: ' + message); }
      check(new Set([1, 2]).isDisjointFrom(new Set([3, 4])), 'disjoint sets');
      check(!new Set([1, 2]).isDisjointFrom(new Set([2, 3])), 'overlapping sets');
      check(new Set().isDisjointFrom(new Set()), 'empty sets');

      var calls = [];
      var smallResult = new Set([1, 2]).isDisjointFrom({
        get size() { calls.push('size'); return 2; },
        get has() { calls.push('has-get'); return function (value) { calls.push('has-' + value); return value === 2; }; },
        get keys() { calls.push('keys-get'); return function () { throw new Error('keys path was not expected'); }; }
      });
      check(!smallResult && calls.join(',') === 'size,has-get,keys-get,has-1,has-2',
        'smaller-side has traversal and early overlap return');

      var changing = new Set([1, 2]), visited = [];
      var stillDisjoint = changing.isDisjointFrom({ size: 2, has: function (value) {
        visited.push(value);
        if (value === 1) { changing.delete(2); changing.add(3); }
        return false;
      }, keys: function () { throw new Error('keys path was not expected'); } });
      check(stillDisjoint && visited.join(',') === '1,3', 'has callbacks mutate the live receiver SetData');

      var receiver = new Set([1, 2, 3]);
      var keysCalls = 0, nextGets = 0, nextCalls = 0, closeCalls = 0, iteratorTrace = [];
      var iteratorResult = receiver.isDisjointFrom({
        size: 1,
        has: function () { throw new Error('has path was not expected'); },
        keys: function () {
          keysCalls++;
          return {
            get next() {
              nextGets++;
              return function () {
                nextCalls++;
                return nextCalls === 1 ? { value: 8, done: false } : { value: 2, done: false };
              };
            },
            get [Symbol.iterator]() { throw new Error('iterator protocol lookup was not expected'); },
            return: function () { closeCalls++; iteratorTrace.push('close'); return {}; }
          };
        }
      });
      check(!iteratorResult && keysCalls === 1 && nextGets === 1 && nextCalls === 2 && closeCalls === 1 &&
        iteratorTrace.join(',') === 'close', 'direct keys iteration closes on early overlap');

      var currentSet = new Set([2, 3]), removeOnNext = 0;
      var mutationDuringKeys = currentSet.isDisjointFrom({ size: 1, has: function () {}, keys: function () {
        return { next: function () {
          removeOnNext++;
          if (removeOnNext === 1) { currentSet.delete(2); return { value: 2, done: false }; }
          return { done: true };
        } };
      } });
      check(mutationDuringKeys && removeOnNext === 2, 'iterator yields are checked against current receiver contents');

      var closeMarker = {}, closeCaught;
      try { new Set([7, 8]).isDisjointFrom({ size: 1, has: function () {}, keys: function () {
        return { next: function () { return { value: 7, done: false }; }, return: function () { throw closeMarker; } };
      } }); } catch (error) { closeCaught = error; }
      check(closeCaught === closeMarker, 'IteratorClose errors propagate on early overlap');

      var returnGetMarker = {}, returnGetCaught;
      try { new Set([7, 8]).isDisjointFrom({ size: 1, has: function () {}, keys: function () {
        return { next: function () { return { value: 7, done: false }; }, get return() { throw returnGetMarker; } };
      } }); } catch (error) { returnGetCaught = error; }
      check(returnGetCaught === returnGetMarker, 'throwing return getter propagates on early overlap');

      var nonCallableReturn = false;
      try { new Set([7, 8]).isDisjointFrom({ size: 1, has: function () {}, keys: function () {
        return { next: function () { return { value: 7, done: false }; }, return: 1 };
      } }); } catch (error) { nonCallableReturn = error instanceof TypeError; }
      check(nonCallableReturn, 'non-callable return is rejected on early overlap');

      var primitiveReturn = false;
      try { new Set([7, 8]).isDisjointFrom({ size: 1, has: function () {}, keys: function () {
        return { next: function () { return { value: 7, done: false }; }, return: function () { return 0; } };
      } }); } catch (error) { primitiveReturn = error instanceof TypeError; }
      check(primitiveReturn, 'primitive return result is rejected on early overlap');

      var stepMarker = {}, stepCaught, unexpectedClose = 0;
      try { new Set([7, 8]).isDisjointFrom({ size: 1, has: function () {}, keys: function () {
        return { next: function () { throw stepMarker; }, return: function () { unexpectedClose++; return {}; } };
      } }); } catch (error) { stepCaught = error; }
      check(stepCaught === stepMarker && unexpectedClose === 0, 'IteratorStepValue errors propagate without closing');

      var noMatchClose = 0;
      check(new Set([1, 2]).isDisjointFrom({ size: 0, has: function () {}, keys: function () {
        var done = false;
        return { next: function () { if (done) return { done: true }; done = true; return { value: 9, done: false }; },
          return: function () { noMatchClose++; return {}; } };
      } }) && noMatchClose === 0, 'exhausted iterator is not closed');

      check(Set.prototype.isDisjointFrom.name === 'isDisjointFrom' && Set.prototype.isDisjointFrom.length === 1,
        'builtin name and length');
      var descriptor = Object.getOwnPropertyDescriptor(Set.prototype, 'isDisjointFrom');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'method descriptor');
      var constructible = true;
      try { new Set.prototype.isDisjointFrom({}); } catch (error) { constructible = !(error instanceof TypeError); }
      check(!constructible, 'method is not constructible');
      print('Set.isDisjointFrom ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Set.isDisjointFrom ok\n");
    }
}
