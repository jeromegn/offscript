use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn reflect_delete_obeys_descriptors_exotics_and_key_order() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('Reflect.deleteProperty '+step);}
      function typeError(f){try{f();}catch(e){return e instanceof TypeError;}return false;}
      var d=Object.getOwnPropertyDescriptor(Reflect,'deleteProperty'), fn=Reflect.deleteProperty;
      check(d.value===fn && d.writable && !d.enumerable && d.configurable && fn.name==='deleteProperty' && fn.length===2);
      check(typeError(function(){new fn({},'x');}));
      var called=0, key={toString:function(){called++;return 'x';}};
      check(typeError(function(){fn(1,key);}) && called===0);
      check(typeError(function(){fn(null,key);}) && called===0);
      var thrown={}; check((function(){try{fn({}, {toString:function(){throw thrown;}});}catch(e){return e===thrown;}return false;})());
      var proto={x:3}, o=Object.create(proto); o.x=7;
      check(fn(o,key) && called===1 && !Object.hasOwn(o,'x') && o.x===3 && fn(o,'missing'));
      o.undefined=1; check(fn(o) && !Object.hasOwn(o,'undefined'));
      Object.defineProperty(o,'fixed',{value:9,configurable:false});
      check((function(){'use strict';return fn(o,'fixed');})()===false && o.fixed===9);
      check(typeError(function(){'use strict';delete o.fixed;}) && !delete o.fixed);
      var mutate={}; mutate.x=1;
      check(!fn(mutate,{toString:function(){Object.defineProperty(mutate,'x',{configurable:false});return 'x';}}) && mutate.x===1);
      var sym=Symbol('key'); o[sym]=1; check(fn(o,sym) && !Object.hasOwn(o,sym));
      Object.defineProperty(o,sym,{value:2,configurable:false}); check(!fn(o,sym) && o[sym]===2);
      var a=[1,2,3]; check(fn(a,'1') && a.length===3 && !Object.hasOwn(a,'1'));
      Object.defineProperty(a,'0',{value:7,configurable:true}); check(fn(a,'0') && !Object.hasOwn(a,'0') && a.length===3);
      Object.defineProperty(a,'2',{value:8,configurable:false}); check(!fn(a,'2') && a[2]===8 && !fn(a,'length'));
      a['01']=11; a['-0']=12; check(fn(a,'01') && fn(a,'-0') && !Object.hasOwn(a,'01') && !Object.hasOwn(a,'-0'));
      var s=Object('xy'); check(!fn(s,'0') && !fn(s,'length') && fn(s,'2'));
      var bytes=new Uint8Array([4,5]); check(!fn(bytes,'0') && bytes[0]===4 && fn(bytes,'2'));
      bytes.extra=1; check(fn(bytes,'extra') && !Object.hasOwn(bytes,'extra'));
      var buffer=new ArrayBuffer(2,{maxByteLength:4}), view=new Uint8Array(buffer);
      check(!fn(view,'0')); buffer.resize(0); check(fn(view,'0'));
      function args(){check(fn(arguments,'0') && !Object.hasOwn(arguments,'0') && arguments.length===1);}
      args(3);
      print('Reflect.deleteProperty ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_lookups: optimized,
            optimize_call_arguments: optimized,
            ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Reflect.deleteProperty ok\n");
    }
}
