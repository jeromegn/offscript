use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn index_of_respects_holes_inheritance_and_ordered_conversion() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Array.indexOf'); }
      var a=[10,,30,10];
      check(a.indexOf(10)===0 && a.indexOf(10,1)===3);
      check(a.indexOf(10,-2)===3 && a.indexOf(10,-10)===0);
      check(a.indexOf(10,Infinity)===-1 && a.indexOf(10,-Infinity)===0);
      check(a.indexOf(undefined)===-1 && [NaN].indexOf(NaN)===-1);
      var p={}; Object.defineProperty(p,'1',{get:function(){return 17;},configurable:true});
      Object.setPrototypeOf(a,p);
      check(Array.prototype.indexOf.call(a,17)===1);
      var order='', obj={get length(){order+='l';return 3;}, get 1(){order+='g';return 7;}};
      var start={valueOf:function(){order+='i';return 1;}};
      check(Array.prototype.indexOf.call(obj,7,start)===1 && order==='lig');
      order=''; check(Array.prototype.indexOf.call({length:0},1,start)===-1 && order==='');
      var shrinking=[1,2,3], from={valueOf:function(){shrinking.length=1;return 0;}};
      check(shrinking.indexOf(3,from)===-1);
      check(Array.prototype.indexOf.call('abca','a',1)===3);
      var fn=Array.prototype.indexOf, desc=Object.getOwnPropertyDescriptor(Array.prototype,'indexOf');
      check(fn.name==='indexOf' && fn.length===1 && desc.writable && !desc.enumerable && desc.configurable);
      try { new fn(); throw new Error('constructed'); }
      catch(e) { check(e instanceof TypeError); }
      print('Array.indexOf ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_lookups: optimized,
            optimize_call_arguments: optimized,
            ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Array.indexOf ok\n");
    }
}
