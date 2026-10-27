use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn every_obeys_array_iteration_order_callback_semantics_and_builtin_metadata() {
    let source = r#"
      var checkNumber=0;
      function check(value) { checkNumber++; if (!value) throw new Error('Array.every check '+checkNumber); }
      function typeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }
      var fn=Array.prototype.every, desc=Object.getOwnPropertyDescriptor(Array.prototype,'every');
      var nameDesc=Object.getOwnPropertyDescriptor(fn,'name');
      check(fn.name==='every');
      check(fn.length===1);
      check(!nameDesc.writable && !nameDesc.enumerable && nameDesc.configurable);
      check(desc.writable && !desc.enumerable && desc.configurable);
      check(!Object.prototype.hasOwnProperty.call(fn,'prototype'));
      check(typeError(function(){new fn();}));

      // ToObject precedes length access; callback validation follows ToLength.
      var order='';
      check(typeError(function(){fn.call(null,{});}) && order==='');
      var empty={get length(){order+='l';return 0;}};
      var coerced=false, invalid={toString:function(){coerced=true;throw new Error('coerced');},valueOf:function(){coerced=true;throw new Error('coerced');}};
      check(typeError(function(){fn.call(empty,invalid);}));
      check(order==='l' && !coerced);
      order='';
      check(fn.call({get length(){order+='l';return -1;}},function(){})===true && order==='l');

      // HasProperty includes inherited indexes, and is evaluated for each
      // index so mutations affect later visits while length stays snapshotted.
      var proto={}; Object.defineProperty(proto,'1',{value:20,configurable:true});
      var sparse=[10,,30]; Object.setPrototypeOf(sparse,proto);
      var seen=[];
      check(fn.call(sparse,function(value,index,array){seen.push([value,index,array===sparse]);return true;}));
      check(seen.length===3 && seen[1][0]===20 && seen[1][1]===1 && seen[1][2]);
      var mutating=[1,2,3], visits='';
      check(mutating.every(function(value,index){visits+=index;if(index===0){delete mutating[1];mutating[2]=9;mutating[3]=10;}return true;}));
      check(visits==='02');

      // The shared iteration helper also serves forEach, map, filter, and some.
      var sharedThis={bias:3,limit:1}, iterated='';
      check([1,2].forEach(function(value){check(this===sharedThis);iterated+=value;},sharedThis)===undefined && iterated==='12');
      check([1,2].map(function(value){return value+this.bias;},sharedThis).join(',')==='4,5');
      check([1,2,3].filter(function(value){return value>this.limit;},sharedThis).join(',')==='2,3');
      check([0,1,2].some(function(value){return value===this.limit;},sharedThis)===true);

      // Callback's own bind/call properties are irrelevant; receiver is the
      // provided thisArg and the callback is invoked only until failure.
      var receiver={marker:7}, calls=0;
      function callback(value,index,array){calls++;return this===receiver&&value===index+1&&array===values;}
      Object.defineProperty(callback,'bind',{get:function(){throw new Error('callback.bind observed');}});
      Object.defineProperty(callback,'call',{get:function(){throw new Error('callback.call observed');}});
      var values=[1,2,3];
      check(fn.call(values,callback,receiver)===true && calls===3);
      calls=0;
      var marker={};
      try { fn.call(values,function(){throw marker;}); throw new Error('callback exception swallowed'); }
      catch(error) { check(error===marker); }
      check(typeError(function(){fn.call([],null);}) && typeError(function(){fn.call({},undefined); }));
      print('Array.every ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups: optimized,
                optimize_call_arguments: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "Array.every ok\n",
            "optimized={optimized}"
        );
    }
}
