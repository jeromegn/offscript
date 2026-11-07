use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn array_from_constructs_results_and_observes_specified_order() {
    let source = r#"
      var n=0; function check(v){if(!v)throw new Error('Array.from construct '+(++n));}
      var objectConstructor = Object.getOwnPropertyDescriptor(Object.prototype, 'constructor');
      check(objectConstructor.value === Object && objectConstructor.writable &&
            !objectConstructor.enumerable && objectConstructor.configurable);
      check(Array.from.call(Object, []).constructor === Object);
      var mapThis={tag:17}, mapperCalls=0;
      function Result(length){this.initialLength=length;}
      var source={0:'a',1:'b',length:2};
      var mapped=Array.from.call(Result,source,function(value,index){
        check(this===mapThis); mapperCalls++; return value+index;
      },mapThis);
      check(mapped instanceof Result && mapped.initialLength===2);
      check(mapped[0]==='a0' && mapped[1]==='b1' && mapped.length===2 && mapperCalls===2);
      var descriptor=Object.getOwnPropertyDescriptor(mapped,'0');
      check(descriptor.value==='a0' && descriptor.writable && descriptor.enumerable && descriptor.configurable);

      var events=[];
      function IterableResult(){events.push('construct');}
      var iterable={};
      Object.defineProperty(iterable,Symbol.iterator,{get:function(){
        events.push('get iterator method');
        return function(){events.push('call iterator method');var i=0;return {next:function(){
          i++; return i===1?{value:5,done:false}:{done:true};
        }};};
      }});
      var fromIterable=Array.from.call(IterableResult,iterable);
      check(events.join('|')==='get iterator method|construct|call iterator method');
      check(fromIterable instanceof IterableResult && fromIterable[0]===5 && fromIterable.length===1);

      function ExplicitResult(){return {marker:23};}
      var explicit=Array.from.call(ExplicitResult,[8,9]);
      check(!(explicit instanceof ExplicitResult) && explicit.marker===23 && explicit[1]===9 && explicit.length===2);
      var fallback=Array.from.call({},[3,4]);
      check(Array.isArray(fallback) && fallback[0]===3 && fallback[1]===4);
      var nullIterator=Array.from({0:'fallback',length:1,[Symbol.iterator]:null});
      check(nullIterator[0]==='fallback' && nullIterator.length===1);
      function BoundResult(length){this.boundLength=length;}
      var Bound=BoundResult.bind(null), boundResult=Array.from.call(Bound,source);
      check(boundResult instanceof BoundResult && boundResult.boundLength===2 && boundResult[0]==='a');
      var nonConstructor=Array.from.call(Array.prototype.values,[6,7]);
      check(Array.isArray(nonConstructor) && nonConstructor[1]===7);

      var order='';
      var badItems={get [Symbol.iterator](){order+='i';return function(){return {next:function(){return {done:true};}};}}};
      var badMapper=false;
      try{Array.from.call(Result,badItems,null);}catch(e){badMapper=e instanceof TypeError;}
      check(badMapper && order==='');
      var nullOrder=false;
      try{Array.from.call(Result,null,null);}catch(e){nullOrder=e instanceof TypeError;}
      check(nullOrder);

      var conversions='';
      var lengthLike={get length(){conversions+='l';return {valueOf:function(){conversions+='c';return 1.8;}};},0:'z'};
      function LengthResult(length){conversions+='C';this.passedLength=length;}
      var lengthResult=Array.from.call(LengthResult,lengthLike);
      check(conversions==='lcC' && lengthResult.passedLength===1 && lengthResult[0]==='z' && lengthResult.length===1);

      var closeCalls=0, closeIterator={next:function(){return {value:1,done:false};},return:function(){closeCalls++;return {};}};
      var throwingIterable={[Symbol.iterator]:function(){return closeIterator;}}, marker={}, caught;
      try{Array.from(throwingIterable,function(){throw marker;});}catch(e){caught=e;}
      check(caught===marker && closeCalls===1);
      var defineClose=0, defineIterator={next:function(){return {value:2,done:false};},return:function(){defineClose++;return {};}};
      var defineIterable={[Symbol.iterator]:function(){return defineIterator;}}, defineError=false;
      function LockedResult(){Object.defineProperty(this,'0',{value:0,writable:true,configurable:false});}
      try{Array.from.call(LockedResult,defineIterable);}catch(e){defineError=e instanceof TypeError;}
      check(defineError && defineClose===1);

      function returnArray(value){return function(){return value;};}
      function blockedItems(counter){return {[Symbol.iterator]:function(){return {
        next:function(){return {value:9,done:false};},
        return:function(){counter.count++;return {};}
      };}};}
      var frozenCounter={count:0}, frozenArray=Object.freeze([1]), frozenError=false;
      try{Array.from.call(returnArray(frozenArray),blockedItems(frozenCounter));}catch(e){frozenError=e instanceof TypeError;}
      check(frozenError && frozenCounter.count===1);
      var sealedCounter={count:0}, sealedArray=Object.seal([1]), sealedError=false;
      try{Array.from.call(returnArray(sealedArray),blockedItems(sealedCounter));}catch(e){sealedError=e instanceof TypeError;}
      check(sealedError && sealedCounter.count===1);
      var holeCounter={count:0}, nonExtensibleHole=Object.preventExtensions(new Array(1)), holeError=false;
      try{Array.from.call(returnArray(nonExtensibleHole),blockedItems(holeCounter));}catch(e){holeError=e instanceof TypeError;}
      check(holeError && holeCounter.count===1);

      var hugeMarker={}, hugeCaught, hugeSource={0:1,length:4294967296};
      function OrdinaryResult(length){this.requestedLength=length;}
      try{Array.from.call(OrdinaryResult,hugeSource,function(){throw hugeMarker;});}catch(e){hugeCaught=e;}
      check(hugeCaught===hugeMarker);
      print('Array.from construct ok');
    "#;
    for optimized in [false, true] {
        let options = if optimized {
            JavascriptOptions::default()
        } else {
            JavascriptOptions {
                optimize_bindings: false,
                optimize_numbers: false,
                optimize_additions: false,
                optimize_lookups: false,
                optimize_forwarding: false,
                optimize_constants: false,
                optimize_empty_arguments: false,
                optimize_strings: false,
                optimize_function_tables: false,
                optimize_call_arguments: false,
                optimize_properties: false,
                ..Default::default()
            }
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Array.from construct ok\n");
    }
}
