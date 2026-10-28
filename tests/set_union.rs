use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn set_union_observes_set_like_order_and_snapshots_receiver_data() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Set.union: ' + message); }
      function values(set) { return Array.from(set); }
      function throws(fn, constructor) { try { fn(); } catch (error) { return error instanceof constructor; } return false; }

      check(values(new Set([3, 1, 2]).union(new Set([2, 4, 1, 5]))).join(',') === '3,1,2,4,5',
        'receiver order then unseen keys order');
      check(values(new Set().union(new Set())).length === 0, 'empty union');
      check(values(new Set([0]).union({size:1, has:function(){}, keys:function(){return [-0, 1, 1].values();}})).join(',') === '0,1',
        'duplicate keys and negative zero are canonicalized');

      var base = new Set([1, 2]), order = [];
      var like = {
        get size() { order.push('size'); return {valueOf:function(){order.push('number');return 2;}}; },
        get has() { order.push('has'); return function(){throw new Error('has must not be called');}; },
        get keys() { order.push('keys'); return function () {
          order.push('keys-call');
          base.delete(2); base.add(3);
          return {get next() { order.push('next-get'); var count=0; return function () {
            order.push('next');
            if (count++ === 0) { base.delete(1); base.add(6); return {value:4,done:false}; }
            if (count === 2) return {value:3,done:false};
            return {done:true};
          }; }};
        }; }
      };
      var union = base.union(like);
      check(order.join(',') === 'size,number,has,keys,keys-call,next-get,next,next,next',
        'GetSetRecord then direct iterator order; has is validated but not called');
      check(values(union).join(',') === '1,3,4',
        'keys call mutation precedes receiver snapshot, later mutation does not alter copied data');
      check(values(base).join(',') === '3,6', 'union leaves receiver mutations intact');

      var sizeMarker = {}, sizeCaught;
      try { new Set().union({get size(){throw sizeMarker;}}); } catch (error) { sizeCaught = error; }
      check(sizeCaught === sizeMarker, 'size getter exception propagates');
      check(throws(function(){new Set().union({size:NaN,has:function(){},keys:function(){}});},TypeError), 'NaN size rejected');
      check(throws(function(){new Set().union({size:-1.5,has:function(){},keys:function(){}});},RangeError), 'negative integer-coerced size rejected');
      check(throws(function(){new Set().union({size:0n,has:function(){},keys:function(){}});},TypeError), 'BigInt size rejected');
      check(throws(function(){new Set().union({size:0,has:1,keys:function(){}});},TypeError), 'has validated as callable');
      check(throws(function(){new Set().union({size:0,has:function(){},keys:1});},TypeError), 'keys validated as callable');
      check(throws(function(){new Set().union(null);},TypeError), 'other must be an object');

      var iteratorError = new Error('next failed'), closeCount = 0, closeGetterCount = 0, caught;
      try { new Set([1]).union({size:1,has:function(){},keys:function(){return {
        next:function(){throw iteratorError;}, get return(){closeGetterCount++;return function(){closeCount++;return {};};}
      };}}); } catch (error) { caught = error; }
      check(caught === iteratorError && closeGetterCount === 0 && closeCount === 0,
        'IteratorStepValue errors propagate without reading or calling return');
      var normalCloseGetterCount = 0;
      new Set().union({size:0,has:function(){},keys:function(){var done=false;return {
        next:function(){if(done)return {done:true};done=true;return {value:1,done:false};},
        get return(){normalCloseGetterCount++;return function(){throw new Error('union must not close');};}
      };}});
      check(normalCloseGetterCount === 0, 'normal exhaustion does not access return');

      var wrongReceiver = false;
      try { Set.prototype.union.call({}, {}); } catch (error) { wrongReceiver = error instanceof TypeError; }
      check(wrongReceiver, 'receiver brand checked before set-like access');
      check(Set.prototype.union.name === 'union' && Set.prototype.union.length === 1, 'builtin name and length');
      var descriptor = Object.getOwnPropertyDescriptor(Set.prototype, 'union');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'method descriptor');
      check(throws(function(){new Set.prototype.union({});},TypeError), 'method is not constructible');
      print('Set.union ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Set.union ok\n");
    }
}
