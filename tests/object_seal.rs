use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn seal_preserves_writability_and_array_integrity() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('seal '+step);}
      function typeError(f){try{f();}catch(e){return e instanceof TypeError;}return false;}
      var s=Object.seal, d=Object.getOwnPropertyDescriptor(Object,'seal');
      check(d.value===s && d.writable && !d.enumerable && d.configurable && s.name==='seal' && s.length===1);
      check(s()===undefined && s(null)===null && s(3)===3 && Object.isSealed(3) && typeError(function(){new s({});}));
      var sym=Symbol('s'), hits=0, o={x:1}; o[sym]=2;
      Object.defineProperty(o,'access',{get:function(){throw 1;},set:function(v){hits=v;},configurable:true});
      check(s(o)===o && Object.isSealed(o) && !Object.isFrozen(o) && !Object.isExtensible(o));
      d=Object.getOwnPropertyDescriptor(o,'x'); var sd=Object.getOwnPropertyDescriptor(o,sym);
      check(d.writable && d.enumerable && !d.configurable && sd.writable && !sd.configurable);
      o.x=9; o[sym]=4; o.access=7; check(o.x===9 && o[sym]===4 && hits===7);
      check(!Reflect.deleteProperty(o,'x') && typeError(function(){'use strict';delete o.x;}));
      check(!Reflect.set(o,'new',1) && typeError(function(){'use strict';o.new=1;}));
      var a=[1,,3]; check(s(a)===a && Object.isSealed(a) && !Object.isFrozen(a));
      d=Object.getOwnPropertyDescriptor(a,'0'); check(d.value===1 && d.writable && d.enumerable && !d.configurable);
      a[0]=2; a['2']=4; check(Reflect.set(a,'0',5) && a[0]===5 && a[2]===4);
      check(!Reflect.set(a,'1',6) && !Reflect.deleteProperty(a,'0') && typeError(function(){'use strict';delete a[2];}));
      var child=Object.create(a); child[2]=8; check(Object.hasOwn(child,'2') && child[2]===8 && a[2]===4);
      var receiver={}; check(Reflect.set(a,'2',11,receiver) && receiver[2]===11 && a[2]===4);
      check(Reflect.defineProperty(a,'0',{writable:false}) && !Reflect.set(a,'0',9));
      check(Reflect.set(a,'2',7) && a[2]===7 && Object.isSealed(a));
      Object.freeze(a); check(Object.isFrozen(a) && Object.isSealed(a) && !Reflect.set(a,'2',9));
      check(s(a)===a && Object.isFrozen(a) && !Reflect.set(a,'2',9));
      var b=[1,2]; s(b); b.fill(8); check(b[0]===8 && b[1]===8); b.reverse();
      check(b.copyWithin(0,1)===b && b[0]===8);
      var c=[2,1]; s(c); c.sort(); check(c[0]===1 && c[1]===2);
      check(typeError(function(){c.shift();}) && typeError(function(){c.unshift(0);}));
      check(typeError(function(){b.pop();}) && b.length===2 && b[1]===8);
      check(typeError(function(){b.push(3);}) && b.length===2);
      var sparse=[1,,]; s(sparse); sparse.length=5; check(sparse.length===5);
      check(!Reflect.set(sparse,'length',0) && sparse.length===1 && sparse[0]===1);
      check(typeError(function(){'use strict';sparse.length=0;}) && sparse.length===1);
      var mixed=[1,, ,4]; Object.defineProperty(mixed,'3',{value:4,configurable:false,writable:true});
      s(mixed); mixed.length=6; check(!Reflect.set(mixed,'length',0) && mixed.length===4 && mixed[0]===1 && mixed[3]===4);
      check(!Reflect.deleteProperty(mixed,'3') && Reflect.set(mixed,'3',5) && mixed[3]===5);
      var locked=[1,,]; s(locked); locked.length=5;
      check(!Reflect.defineProperty(locked,'length',{value:0,writable:false}) && locked.length===1);
      check(!Object.getOwnPropertyDescriptor(locked,'length').writable && Object.isSealed(locked));
      check(!Reflect.deleteProperty(locked,'0') && Reflect.set(locked,'0',4) && locked[0]===4);
      var x=new Uint8Array([5]), marker=Symbol('marker'); x.extra=1; x[marker]=2;
      check(typeError(function(){s(x);}) && !Object.isExtensible(x) && !Object.isSealed(x));
      check(Object.getOwnPropertyDescriptor(x,'extra').configurable && Object.getOwnPropertyDescriptor(x,marker).configurable);
      var zero=new Uint8Array(0); zero.extra=1; check(s(zero)===zero && Object.isSealed(zero));
      var rab=new ArrayBuffer(1,{maxByteLength:2}), track=new Uint8Array(rab);
      check(typeError(function(){s(track);}) && Object.isExtensible(track));
      var text=Object('ab'); text.extra=1; check(s(text)===text && Object.isSealed(text) && text[0]==='a');
      var view=new DataView(new ArrayBuffer(1)); view.extra=1; s(view); view.extra=2; view.setUint8(0,7);
      check(Object.isSealed(view) && view.extra===2 && view.getUint8(0)===7);
      print('seal ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions { optimize_lookups: optimized, optimize_call_arguments: optimized, ..Default::default() }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "seal ok\n");
    }
}

#[test]
fn seal_intrinsic_array_prototype_and_freeze_transition() {
    let source = r#"
      var p=Array.prototype; if(Object.seal(p)!==p || !Object.isSealed(p) || Object.isFrozen(p)) throw 1;
      var d=Object.getOwnPropertyDescriptor(p,'length');
      if(d.value!==0 || !d.writable || d.enumerable || d.configurable) throw 2;
      Object.freeze(p); if(!Object.isFrozen(p) || !Object.isSealed(p)) throw 3;
      print('sealed Array.prototype ok');
    "#;
    let artifact = compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "sealed Array.prototype ok\n");
}
