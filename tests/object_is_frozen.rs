use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn integrity_query_covers_descriptors_and_supported_exotics() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('isFrozen '+step);}
      function typeError(f){try{f();}catch(e){return e instanceof TypeError;}return false;}
      var method=Object.isFrozen, d=Object.getOwnPropertyDescriptor(Object,'isFrozen');
      check(d.value===method && d.writable && !d.enumerable && d.configurable);
      check(method.name==='isFrozen' && method.length===1 && typeError(function(){new method({});}));
      check(method() && method(null) && method(true) && method(1) && method('x') && method(Symbol()) && method(1n));
      var o={x:1}; check(!method(o)); Object.preventExtensions(o); check(!method(o));
      Object.defineProperty(o,'x',{configurable:false}); check(!method(o));
      Object.defineProperty(o,'x',{writable:false}); check(method(o));
      var getterCalls=0, setterCalls=0, access={};
      Object.defineProperty(access,'x',{get:function(){getterCalls++;throw 1;},set:function(v){setterCalls+=v;},configurable:false});
      Object.preventExtensions(access); check(method(access) && getterCalls===0);
      access.x=4; check(setterCalls===4 && method(access));
      var symbol=Symbol('key'), symObj={};
      Object.defineProperty(symObj,symbol,{value:1,writable:true,configurable:false}); Object.preventExtensions(symObj);
      check(!method(symObj)); Object.defineProperty(symObj,symbol,{writable:false}); check(method(symObj));
      var empty=Object.preventExtensions({}); check(method(empty));
      var str=Object('abc'); Object.preventExtensions(str); check(method(str));
      var strNamed=Object('a'); strNamed.extra=1; Object.preventExtensions(strNamed); check(!method(strNamed));
      Object.defineProperty(strNamed,'extra',{writable:false,configurable:false}); check(method(strNamed));
      var a=[1]; Object.preventExtensions(a); check(!method(a));
      Object.defineProperty(a,'length',{writable:false}); check(!method(a));
      Object.defineProperty(a,'0',{writable:false,configurable:false}); check(method(a));
      var holes=new Array(2); Object.preventExtensions(holes); check(!method(holes));
      Object.defineProperty(holes,'length',{writable:false}); check(method(holes));
      var view=new Uint8Array([1]); Object.preventExtensions(view); check(!method(view));
      var zero=new Uint8Array(0); Object.preventExtensions(zero); check(method(zero));
      zero.extra=1; check(!Object.hasOwn(zero,'extra') && method(zero));
      var rab=new ArrayBuffer(1,{maxByteLength:2}), track=new Uint8Array(rab);
      check(!method(track) && !Reflect.preventExtensions(track));
      function hardenNames(obj){
        var names=Object.getOwnPropertyNames(obj);
        for(var i=0;i<names.length;i++){
          var descriptor=Object.getOwnPropertyDescriptor(obj,names[i]);
          if ('value' in descriptor) Object.defineProperty(obj,names[i],{writable:false,configurable:false});
          else Object.defineProperty(obj,names[i],{configurable:false});
        }
      }
      function args(){Object.preventExtensions(arguments); check(!method(arguments)); hardenNames(arguments); check(method(arguments));}
      args(1);
      function Lazy(a,b){} Object.preventExtensions(Lazy); check(!method(Lazy));
      hardenNames(Lazy); check(method(Lazy) && typeof Lazy.prototype==='object');
      // The current Promise polyfill exposes its writable state as own keys.
      var promise=Promise.resolve(1); Object.preventExtensions(promise); check(!method(promise));
      hardenNames(promise); check(method(promise));
      function* gen(){yield 7;} var iterator=gen(); Object.preventExtensions(iterator);
      check(method(iterator) && iterator.next().value===7);
      print('isFrozen ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_lookups: optimized,
            optimize_call_arguments: optimized,
            ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "isFrozen ok\n");
    }
}

#[test]
fn array_prototype_missing_and_explicit_length() {
    let template = r#"
      var p=Array.prototype;
      @DEFINE_LENGTH@
      var names=Object.getOwnPropertyNames(p);
      for(var i=0;i<names.length;i++){
        var descriptor=Object.getOwnPropertyDescriptor(p,names[i]);
        if ('value' in descriptor) Object.defineProperty(p,names[i],{writable:false,configurable:false});
        else Object.defineProperty(p,names[i],{configurable:false});
      }
      if(Object.hasOwn(p,Symbol.iterator)) Object.defineProperty(p,Symbol.iterator,{writable:false,configurable:false});
      Object.preventExtensions(p);
      if(Object.isFrozen(p)!==@EXPECTED@) throw new Error('array prototype length');
      print('array prototype integrity ok');
    "#;
    for (define, expected) in [
        ("", "false"),
        ("Object.defineProperty(p,'length',{value:0,writable:false,configurable:false});", "true"),
    ] {
        let source = template.replace("@DEFINE_LENGTH@", define).replace("@EXPECTED@", expected);
        let artifact = compile_javascript_with_options(&source, JavascriptOptions::default()).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "array prototype integrity ok\n");
    }
}
