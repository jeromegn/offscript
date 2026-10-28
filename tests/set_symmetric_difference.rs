use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn set_symmetric_difference_tracks_snapshot_and_live_set_data() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Set.symmetricDifference: ' + message); }
      function values(set) { return Array.from(set); }
      function throws(fn, constructor) { try { fn(); } catch (error) { return error instanceof constructor; } return false; }

      check(values(new Set([1, 2, 3]).symmetricDifference(new Set([2, 4, 4, 1, 5, 1]))).join(',') === '3,4,5',
        'receiver order, duplicate set-like keys, and symmetric membership');
      check(values(new Set().symmetricDifference(new Set())).length === 0, 'empty result');
      check(values(new Set([0, 1]).symmetricDifference({size:1,has:function(){throw new Error('has must not be called');},keys:function(){return [-0].values();}})).join(',') === '1',
        'negative zero matches receiver zero');
      var addedZero = new Set().symmetricDifference({size:1,has:function(){throw new Error('has must not be called');},keys:function(){return [-0].values();}}).values().next().value;
      check(Object.is(addedZero, 0) && !Object.is(addedZero, -0), 'new zero key is canonicalized');

      var receiver = new Set([1, 2]), order = [];
      var setLike = {
        get size() { order.push('size'); return {valueOf:function(){order.push('number');return 2;}}; },
        get has() { order.push('has'); return function(){throw new Error('has must be validated but unused');}; },
        get keys() { order.push('keys'); return function () {
          order.push('keys-call');
          receiver.delete(2); receiver.add(3);
          var count = 0;
          return {get next() { order.push('next-get'); return function () {
            order.push('next');
            if (count++ === 0) { receiver.delete(1); receiver.add(4); return {value:1,done:false}; }
            if (count === 2) return {value:3,done:false};
            if (count === 3) return {value:4,done:false};
            if (count === 4) return {value:5,done:false};
            return {done:true};
          }; }};
        }; }
      };
      var result = receiver.symmetricDifference(setLike);
      check(order.join(',') === 'size,number,has,keys,keys-call,next-get,next,next,next,next,next',
        'GetSetRecord then GetIteratorFromMethod order; next is read once');
      check(values(result).join(',') === '1,5' && values(receiver).join(',') === '3,4',
        'snapshot follows keys creation, while SetDataHas observes live receiver mutations');

      var marker = {}, caught;
      try { new Set([1]).symmetricDifference({size:1,has:function(){},keys:function(){return {
        next:function(){throw marker;}, get return(){throw new Error('return must not be read');}
      };}}); } catch (error) { caught = error; }
      check(caught === marker, 'IteratorStepValue abrupt completion propagates without IteratorClose');
      var valueMarker = {}, valueCaught, returnReads = 0;
      try { new Set().symmetricDifference({size:1,has:function(){},keys:function(){return {
        next:function(){return {done:false,get value(){throw valueMarker;}};},
        get return(){returnReads++;return function(){return {};};}
      };}}); } catch (error) { valueCaught = error; }
      check(valueCaught === valueMarker && returnReads === 0, 'value getter throw does not close iterator');

      var sizeMarker = {}, sizeCaught;
      try { new Set().symmetricDifference({get size(){throw sizeMarker;}}); } catch (error) { sizeCaught = error; }
      check(sizeCaught === sizeMarker, 'size getter exception propagates');
      check(throws(function(){new Set().symmetricDifference({size:NaN,has:function(){},keys:function(){}});},TypeError), 'NaN size rejected');
      check(throws(function(){new Set().symmetricDifference({size:-1.5,has:function(){},keys:function(){}});},RangeError), 'negative integer-coerced size rejected');
      check(throws(function(){new Set().symmetricDifference({size:0n,has:function(){},keys:function(){}});},TypeError), 'BigInt size rejected');
      check(throws(function(){Set.prototype.symmetricDifference.call({}, {get size(){throw new Error('receiver first');}});},TypeError),
        'receiver brand checked before reading other');
      check(throws(function(){new Set().symmetricDifference(null);},TypeError), 'other must be an object');

      var changedSymbol = Symbol, directReceiver = new Set([1]), directResult;
      try {
        Symbol = {iterator: changedSymbol('replacement')};
        directResult = directReceiver.symmetricDifference({size:1,has:function(){},keys:function(){
          var done=false; return {next:function(){if(done)return {done:true};done=true;return {value:2,done:false};}};
        }});
      } finally { Symbol = changedSymbol; }
      check(values(directResult).join(',') === '1,2', 'keys iterator is consumed directly without Symbol.iterator');

      check(result instanceof Set && Object.getPrototypeOf(result) === Set.prototype && result.has(5), 'result has Set internal slot and prototype');
      check(Set.prototype.symmetricDifference.name === 'symmetricDifference' && Set.prototype.symmetricDifference.length === 1,
        'builtin name and length');
      var descriptor = Object.getOwnPropertyDescriptor(Set.prototype, 'symmetricDifference');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'method descriptor');
      check(throws(function(){new Set.prototype.symmetricDifference({});},TypeError), 'method is not constructible');
      print('Set.symmetricDifference ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Set.symmetricDifference ok\n");
    }
}
