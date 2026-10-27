use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn set_difference_observes_set_like_protocol_and_internal_order() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Set.difference: ' + message); }
      function values(set) { return Array.from(set); }

      var first = new Set([1, 2, 3, 4]);
      var second = new Set([3, 2, 8]);
      check(values(first.difference(second)).join(',') === '1,4', 'basic difference');
      check(values(second.difference(first)).join(',') === '8', 'difference preserves receiver order');
      check(values(first.difference(first)).length === 0, 'self difference');
      check(values(first.difference(new Set())).join(',') === '1,2,3,4', 'subtracting empty set');

      var observed = [];
      var setLike = {
        get size() { observed.push('size'); return { valueOf: function () { observed.push('number'); return 4; } }; },
        get has() { observed.push('has-get'); return function (value) { observed.push('has-' + value); return value === 2; }; },
        get keys() { observed.push('keys-get'); return function () { throw new Error('small path must not call keys'); }; }
      };
      var smallPath = new Set([1, 2, 3]).difference(setLike);
      check(values(smallPath).join(',') === '1,3' &&
        observed.join(',') === 'size,number,has-get,keys-get,has-1,has-2,has-3',
        'GetSetRecord and small-side has order');

      var mutableReceiver = new Set([1, 2, 3]), hasVisits = [];
      var mutatingHas = {
        size: 3,
        has: function (value) {
          hasVisits.push(value);
          if (value === 1) mutableReceiver.delete(2);
          return false;
        },
        keys: function () { throw new Error('small path must not call keys'); }
      };
      var stableSnapshot = mutableReceiver.difference(mutatingHas);
      check(values(stableSnapshot).join(',') === '1,2,3' && hasVisits.join(',') === '1,2,3' &&
        values(mutableReceiver).join(',') === '1,3', 'small-side traversal uses copied receiver SetData');

      observed = [];
      var largeOther = {
        size: 1,
        get has() { observed.push('has-get'); return function () { throw new Error('large path must not call has'); }; },
        get keys() { observed.push('keys-get'); return function () { observed.push('keys-call'); return ['b', 'd'][Symbol.iterator](); }; }
      };
      var largePath = new Set(['a', 'b', 'c', 'd']).difference(largeOther);
      check(values(largePath).join(',') === 'a,c' && observed.join(',') === 'has-get,keys-get,keys-call',
        'large-side keys iteration');

      var order = [];
      var orderedLike = {
        get size() { order.push('size'); return 1; },
        get has() { order.push('has-get'); return function () { order.push('has-call'); return false; }; },
        get keys() { order.push('keys-get'); return function () { order.push('keys-call'); return [][Symbol.iterator](); }; }
      };
      new Set([9]).difference(orderedLike);
      check(order.join(',') === 'size,has-get,keys-get,has-call', 'same size uses has after reading all record fields');

      var mutationBase = new Set(['a', 'b', 'c', 'd', 'e']);
      var mutationLike = {
        size: 3,
        get has() { mutationBase.add('q'); return function () { throw new Error('unexpected has call'); }; },
        keys: function () {
          var index = 0, values = ['x', 'b', 'b'];
          return { next: function () {
            if (index === 0) {
              mutationBase.delete('b'); mutationBase.delete('c');
              mutationBase.add('b'); mutationBase.add('d');
            }
            if (index >= values.length) return { done: true };
            return { done: false, value: values[index++] };
          }, [Symbol.iterator]: function () { return this; } };
        }
      };
      var mutationResult = mutationBase.difference(mutationLike);
      check(values(mutationResult).join(',') === 'a,c,d,e,q' && values(mutationBase).join(',') === 'a,d,e,q,b',
        'clone result before other keys iteration mutates receiver');

      var coercions = 0, invalidSizeRejected = false;
      try { new Set([1]).difference({ size: { valueOf: function () { coercions++; return NaN; } }, has: function () {}, keys: function () {} }); }
      catch (error) { invalidSizeRejected = error instanceof TypeError; }
      check(invalidSizeRejected && coercions === 1, 'size is ToNumber-coerced exactly once and NaN rejected');
      var negativeSizeRejected = false;
      try { new Set().difference({ size: -1, has: function () {}, keys: function () {} }); }
      catch (error) { negativeSizeRejected = error instanceof RangeError; }
      check(negativeSizeRejected, 'negative set-like size rejected');
      var fractionalSize = new Set([5]).difference({
        size: { valueOf: function () { return -0.5; } },
        has: function () { throw new Error('negative fraction truncates to negative zero'); },
        keys: function () { return [][Symbol.iterator](); }
      });
      check(values(fractionalSize).join(',') === '5', 'size is integer-coerced before the negative check');
      var negativeFractionRejected = false;
      try { new Set().difference({ size: -1.5, has: function () {}, keys: function () {} }); }
      catch (error) { negativeFractionRejected = error instanceof RangeError; }
      check(negativeFractionRejected, 'negative integer-coerced size is rejected');
      var bigintSizeRejected = false;
      try { new Set().difference({ size: 0n, has: function () {}, keys: function () {} }); }
      catch (error) { bigintSizeRejected = error instanceof TypeError; }
      check(bigintSizeRejected, 'BigInt size rejected by ToNumber');

      var addCount = 0, originalAdd = Set.prototype.add;
      var noPublicAddReceiver = new Set([1, 2]);
      var noPublicAddOther = new Set([2]);
      Set.prototype.add = function (value) { addCount++; return originalAdd.call(this, value); };
      var noPublicAdd = noPublicAddReceiver.difference(noPublicAddOther);
      Set.prototype.add = originalAdd;
      check(values(noPublicAdd).join(',') === '1' && addCount === 0, 'result construction does not call public add');

      class SubSet extends Set {}
      var subclass = new SubSet([1, 2]);
      var subclassResult = subclass.difference(new Set([2]));
      check(subclassResult instanceof Set && !(subclassResult instanceof SubSet),
        'result is a base Set and ignores species');
      check(Set.prototype.difference.name === 'difference' && Set.prototype.difference.length === 1,
        'builtin name and length');
      check(!Object.prototype.hasOwnProperty.call(Set.prototype.difference, 'prototype'), 'method is nonconstructible');
      var constructorRejected = false;
      try { new Set.prototype.difference(); } catch (error) { constructorRejected = error instanceof TypeError; }
      check(constructorRejected, 'cannot construct method');

      var bareReceiver = new Set([1, 2, 3, 4]);
      var bareIteratorResult = bareReceiver.difference({size:1,has:function(){},keys:function(){
        var values=[2,4],index=0;
        return {next:function(){return index<values.length?{value:values[index++],done:false}:{done:true};}};
      }});
      check(values(bareIteratorResult).join(',')==='1,3','keys result is consumed as a direct iterator');

      var savedSymbol=Symbol, changedSymbolResult;
      try {
        Symbol={iterator:savedSymbol('replacement iterator key')};
        changedSymbolResult=bareReceiver.difference({size:1,has:function(){},keys:function(){
          var done=false;
          return {next:function(){if(done)return {done:true};done=true;return {value:4,done:false};}};
        }});
      } finally { Symbol=savedSymbol; }
      check(values(changedSymbolResult).join(',')==='1,2,3','keys iterator ignores reassigned global Symbol.iterator');

      var iteratorError=new Error('next failed'), closeCount=0, iteratorErrorResult;
      try {
        bareReceiver.difference({size:1,has:function(){},keys:function(){return {
          next:function(){throw iteratorError;},return:function(){closeCount++;return {done:true};}
        };}});
      } catch (error) { iteratorErrorResult=error; }
      check(iteratorErrorResult===iteratorError && closeCount===0,
        'IteratorStepValue errors propagate without IteratorClose');
      print('Set.difference ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Set.difference ok\n"
    );
}
