use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn set_intersection_uses_set_like_protocol_and_direct_iterators() {
    let source = r#"
      var n=0; function check(ok,label){n++;if(!ok)throw new Error('Set.intersection '+n+': '+label);}
      function throws(fn,C){try{fn();}catch(e){return e instanceof C;}return false;}
      function values(set){var iterator=set.values(),out=[],step;while(!(step=iterator.next()).done)out.push(step.value);return out.join(',');}

      var calls=[];
      var receiver=new Set([3,1,2]);
      var small=receiver.intersection({
        get size(){calls.push('size');return 3;},
        get has(){calls.push('has');return function(v){calls.push('h'+v);return v!==1;}},
        get keys(){calls.push('keys');return function(){throw new Error('keys not used');}}
      });
      check(values(small)==='3,2','small-side result follows receiver order');
      check(calls.join(',')==='size,has,keys,h3,h1,h2','GetSetRecord order and has traversal');

      calls=[];
      var large=receiver.intersection({
        size:1, has:function(){throw new Error('has not used');},
        keys:function(){calls.push('keys-call');var values=[2,3,2,8],index=0;return {
          next:function(){return index<values.length?{value:values[index++],done:false}:{done:true};}
        };}
      });
      check(values(large)==='2,3','large-side follows keys order and ignores duplicates');
      check(calls.join(',')==='keys-call','large-side calls keys once');

      var negativeZero = new Set([0,1,2]).intersection({
        size:1, has:function(){throw new Error('has not used');}, keys:function(){return [-0].values();}
      }).values().next().value;
      check(Object.is(negativeZero,0) && !Object.is(negativeZero,-0),
        'large-side keys iteration canonicalizes -0 in returned SetData');

      var mutationReceiver=new Set([1,2,3]);
      var mutated=mutationReceiver.intersection({size:3,has:function(v){
        if(v===1){mutationReceiver.delete(2);mutationReceiver.add(4);} return true;
      },keys:function(){throw new Error('keys not used');}});
      check(values(mutated)==='1,3,4','small-side traversal observes SetData mutation');

      var sizeCalls='';
      var fractional=new Set([7]).intersection({size:{valueOf:function(){sizeCalls+='v';return -0.5;}},has:function(){return true;},keys:function(){
        var done=false;return {next:function(){if(done)return {done:true};done=true;return {value:7,done:false};}};
      }});
      check(values(fractional)==='7' && sizeCalls==='v','size uses ToIntegerOrInfinity before branching');
      check(throws(function(){new Set().intersection({size:-1.5,has:function(){},keys:function(){}});},RangeError),'negative integer-coerced size rejected');
      check(throws(function(){new Set().intersection({size:NaN,has:function(){},keys:function(){}});},TypeError),'NaN size rejected');
      check(throws(function(){new Set().intersection({size:0n,has:function(){},keys:function(){}});},TypeError),'BigInt size rejected');

      var validation='';
      new Set().intersection({get size(){validation+='s';return 0;},get has(){validation+='h';return function(){};},get keys(){validation+='k';return function(){return {next:function(){return {done:true};}};}}});
      check(validation==='shk','GetSetRecord reads size, has, and keys in order');
      check(throws(function(){Set.prototype.intersection.call({}, {get size(){throw new Error('unexpected');}});},TypeError),'receiver brand checked before other access');
      check(throws(function(){new Set().intersection(null);},TypeError),'other must be an object');

      var savedSymbol=Symbol, changedSymbol;
      try {
        Symbol={iterator:savedSymbol('replacement iterator key')};
        changedSymbol=receiver.intersection({size:1,has:function(){},keys:function(){
          var done=false;return {next:function(){if(done)return {done:true};done=true;return {value:1,done:false};}};
        }});
      } finally { Symbol=savedSymbol; }
      check(values(changedSymbol)==='1','direct iterator ignores reassigned global Symbol.iterator');

      var iteratorError=new Error('next failed'),closeCount=0,caught;
      try { receiver.intersection({size:1,has:function(){},keys:function(){return {
        next:function(){throw iteratorError;},return:function(){closeCount++;return {done:true};}
      };}}); } catch(error) { caught=error; }
      check(caught===iteratorError && closeCount===0,'IteratorStepValue errors propagate without IteratorClose');
      check(Set.prototype.intersection.name==='intersection' && Set.prototype.intersection.length===1,'builtin name and length');
      check(!Object.prototype.propertyIsEnumerable.call(Set.prototype,'intersection'),'method is non-enumerable');
      check(throws(function(){new Set.prototype.intersection({});},TypeError),'method is not constructible');
      print('Set.intersection ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Set.intersection ok\n");
    }
}
