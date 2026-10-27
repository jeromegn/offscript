use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn set_is_subset_of_observes_set_like_protocol_and_live_set_data() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Set.isSubsetOf: ' + message); }
      check(new Set([1, 2]).isSubsetOf(new Set([2, 1, 3])), 'ordinary subset');
      check(new Set().isSubsetOf(new Set()), 'empty subset');
      check(!new Set([1, 4]).isSubsetOf(new Set([1, 2, 3])), 'ordinary non-subset');

      var order = [];
      var tooSmall = {
        get size() { order.push('size'); return 1; },
        get has() { order.push('has-get'); return function () { order.push('has-call'); return true; }; },
        get keys() { order.push('keys-get'); return function () { throw new Error('keys must not be called'); }; }
      };
      check(!new Set([1, 2]).isSubsetOf(tooSmall) && order.join(',') === 'size,has-get,keys-get',
        'size check happens after GetSetRecord and skips has calls');

      order = [];
      var subsetLike = {
        get size() { order.push('size'); return { valueOf: function () { order.push('number'); return 3; } }; },
        get has() { order.push('has-get'); return function (value) { order.push('has-' + value); return value !== 2; }; },
        get keys() { order.push('keys-get'); return function () { throw new Error('keys must not be called'); }; }
      };
      check(!new Set([1, 2, 3]).isSubsetOf(subsetLike) &&
        order.join(',') === 'size,number,has-get,keys-get,has-1,has-2', 'has is called in SetData order and short-circuits');

      var sizeMarker = {}, sizeCaught;
      try { new Set().isSubsetOf({ get size() { throw sizeMarker; } }); }
      catch (error) { sizeCaught = error; }
      check(sizeCaught === sizeMarker, 'size getter exception propagates unchanged');
      var hasGetMarker = {}, hasGetCaught, hasGetOrder = [];
      try { new Set().isSubsetOf({
        get size() { hasGetOrder.push('size'); return 0; },
        get has() { hasGetOrder.push('has'); throw hasGetMarker; },
        get keys() { hasGetOrder.push('keys'); return function () {}; }
      }); } catch (error) { hasGetCaught = error; }
      check(hasGetCaught === hasGetMarker && hasGetOrder.join(',') === 'size,has',
        'has getter exception propagates before keys access');
      var hasCallMarker = {}, hasCallCaught;
      try { new Set([1]).isSubsetOf({ size: 1, has: function () { throw hasCallMarker; }, keys: function () {} }); }
      catch (error) { hasCallCaught = error; }
      check(hasCallCaught === hasCallMarker, 'has call exception propagates unchanged');
      check(!new Set([1]).isSubsetOf({ size: 1, has: function () { return 0; }, keys: function () {} }),
        'has result uses truthiness rather than requiring a boolean');

      var changing = new Set([1, 2, 3]), visited = [];
      var mutatingLike = { size: 3, has: function (value) {
        visited.push(value);
        if (value === 1) { changing.delete(2); changing.add(4); }
        return true;
      }, keys: function () { throw new Error('keys must not be called'); } };
      check(changing.isSubsetOf(mutatingLike) && visited.join(',') === '1,3,4',
        'receiver iteration observes deletion and later insertion');

      var badSize = false;
      try { new Set().isSubsetOf({ size: NaN, has: function () {}, keys: function () {} }); }
      catch (error) { badSize = error instanceof TypeError; }
      check(badSize, 'NaN size rejected');
      var negativeSize = false;
      try { new Set().isSubsetOf({ size: -1.5, has: function () {}, keys: function () {} }); }
      catch (error) { negativeSize = error instanceof RangeError; }
      check(negativeSize, 'negative integer-coerced size rejected');
      var fractional = new Set().isSubsetOf({
        size: -0.5,
        has: function () { return true; },
        keys: function () { throw new Error('keys must not be called'); }
      });
      check(fractional, 'negative fraction truncates to negative zero');

      var sizeMarker = {}, sizeException = false;
      try { new Set().isSubsetOf({ get size() { throw sizeMarker; } }); }
      catch (error) { sizeException = error === sizeMarker; }
      check(sizeException, 'size getter exception propagates');
      var hasMarker = {}, hasException = false;
      try { new Set([1]).isSubsetOf({ size: 1, has: function () { throw hasMarker; }, keys: function () {} }); }
      catch (error) { hasException = error === hasMarker; }
      check(hasException, 'has exception propagates');
      var falseyHas = new Set([1]).isSubsetOf({ size: 1, has: function () { return 0; }, keys: function () {} });
      check(!falseyHas, 'has result is converted to boolean');

      var wrongReceiver = false;
      try { Set.prototype.isSubsetOf.call({}, {}); } catch (error) { wrongReceiver = error instanceof TypeError; }
      check(wrongReceiver, 'receiver brand checked');
      check(Set.prototype.isSubsetOf.name === 'isSubsetOf' && Set.prototype.isSubsetOf.length === 1,
        'builtin name and length');
      var descriptor = Object.getOwnPropertyDescriptor(Set.prototype, 'isSubsetOf');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'method descriptor');
      var constructible = true;
      try { new Set.prototype.isSubsetOf({}); } catch (error) { constructible = !(error instanceof TypeError); }
      check(!constructible, 'method is not constructible');
      print('Set.isSubsetOf ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Set.isSubsetOf ok\n");
    }
}
