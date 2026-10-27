use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn freeze_descriptors_arrays_and_typed_array_partial_failure() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('freeze '+step);}
      function typeError(f){try{f();}catch(e){return e instanceof TypeError;}return false;}
      var f=Object.freeze, fd=Object.getOwnPropertyDescriptor(Object,'freeze');
      check(fd.value===f && fd.writable && !fd.enumerable && fd.configurable && f.name==='freeze' && f.length===1);
      check(f()===undefined && f(null)===null && f(3)===3 && typeError(function(){new f({});}));
      var sym=Symbol('x'), hits=0, proto={inherited:3};
      var left={x:1}, right={x:1}; f(left); right.x=2; check(left.x===1 && right.x===2);
      var o=Object.create(proto); o.x=1; o[sym]=2;
      Object.defineProperty(o,'access',{get:function(){throw 1;},set:function(v){hits=v;},configurable:true});
      check(f(o)===o && Object.isFrozen(o) && !Object.isExtensible(o));
      var d=Object.getOwnPropertyDescriptor(o,'x'), sd=Object.getOwnPropertyDescriptor(o,sym), ad=Object.getOwnPropertyDescriptor(o,'access');
      check(d.value===1 && !d.writable && !d.configurable && !sd.writable && !sd.configurable && !ad.configurable && typeof ad.set==='function');
      o.x=8; o[sym]=8; o.access=9; check(o.x===1 && o[sym]===2 && hits===9 && proto.inherited===3);
      check(typeError(function(){'use strict';o.x=2;}) && !Reflect.set(o,'x',2) && !Reflect.deleteProperty(o,'x'));
      var a=[1,,3]; check(f(a)===a && Object.isFrozen(a));
      check(a.length===3 && a[0]===1 && !Object.hasOwn(a,'1') && a[2]===3);
      var d0=Object.getOwnPropertyDescriptor(a,'0'); check(d0.value===1 && d0.enumerable && !d0.writable && !d0.configurable);
      check(!Object.getOwnPropertyDescriptor(a,'length').writable);
      a[0]=5; a['2']=5; check(a[0]===1 && a[2]===3);
      check(typeError(function(){'use strict';a[0]=4;}) && !Reflect.set(a,'0',4));
      check(!Reflect.deleteProperty(a,'0') && Reflect.deleteProperty(a,'1') && typeError(function(){'use strict';delete a[2];}));
      check(Reflect.defineProperty(a,'0',{value:1}) && !Reflect.defineProperty(a,'0',{value:2}));
      check(Reflect.defineProperty(a,'length',{writable:false}) && !Reflect.defineProperty(a,'length',{writable:true}));
      var child=Object.create(a); child[2]=8; check(!Object.hasOwn(child,'2') && child[2]===3);
      check(!Reflect.set(a,'2',9,{}) && typeError(function(){'use strict';child[2]=9;}));
      check(typeError(function(){a.push(1);}) && typeError(function(){a.pop();}) && typeError(function(){a.fill(0);}));
      check(typeError(function(){a.copyWithin(0,2);}) && typeError(function(){a.reverse();}) && typeError(function(){a.sort();}) && typeError(function(){a.splice(0,1);}));
      var z=f([]); check(typeError(function(){z.pop();}) && typeError(function(){z.push();}) && typeError(function(){z.shift();}) && typeError(function(){z.unshift();}));
      check(z.reverse()===z && z.fill(1)===z && z.copyWithin(0,0)===z);
      var sparse=new Array(1), called=0, setterProto={}; Object.defineProperty(setterProto,'0',{set:function(v){called=v;}});
      Object.setPrototypeOf(sparse,setterProto); f(sparse); sparse[0]=12; check(called===12 && !Object.hasOwn(sparse,'0'));
      var special=[1]; Object.defineProperty(special,'0',{get:function(){return 8;},set:function(v){hits=v;},configurable:true});
      f(special); special[0]=11; check(hits===11 && special[0]===8 && Object.isFrozen(special));
      var b=new Uint8Array([5]), marker=Symbol('marker'); b.extra=1; b[marker]=2;
      check(typeError(function(){f(b);}) && !Object.isExtensible(b) && !Object.isFrozen(b));
      var bd=Object.getOwnPropertyDescriptor(b,'extra'), bm=Object.getOwnPropertyDescriptor(b,marker);
      check(bd.writable && bd.configurable && bm.writable && bm.configurable && b[0]===5);
      var zero=new Uint8Array(0); zero.extra=1; check(f(zero)===zero && Object.isFrozen(zero));
      var rab=new ArrayBuffer(1,{maxByteLength:2}), track=new Uint8Array(rab); track.extra=1;
      check(typeError(function(){f(track);}) && Object.isExtensible(track) && Object.getOwnPropertyDescriptor(track,'extra').configurable);
      var text=Object('ab'); text.extra=1; check(f(text)===text && Object.isFrozen(text) && text[0]==='a');
      check(!Object.getOwnPropertyDescriptor(text,'extra').writable && !Reflect.deleteProperty(text,'0'));
      var dataView=new DataView(new ArrayBuffer(1)); dataView['0']=13;
      check(Reflect.get(dataView,'0')===13 && Object.hasOwn(dataView,'0'));
      var typedLength=Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype),'length').get;
      check(typeError(function(){typedLength.call(dataView);}) && typeError(function(){DataView.prototype.getUint8.call(b,0);}));
      f(dataView); dataView.setUint8(0,7);
      check(Object.isFrozen(dataView) && dataView.getUint8(0)===7);
      var resized=new ArrayBuffer(4,{maxByteLength:8}), fixedView=new DataView(resized,0,2), trackingView=new DataView(resized);
      resized.resize(1); check(typeError(function(){return fixedView.byteLength;}) && trackingView.byteLength===1);
      resized.resize(5); check(fixedView.byteLength===2 && trackingView.byteLength===5);
      print('freeze ok');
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
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "freeze ok\n");
    }
}

#[test]
fn intrinsic_array_prototype_gets_immutable_length() {
    let source = r#"
      var p=Array.prototype; if(Object.freeze(p)!==p || !Object.isFrozen(p)) throw 1;
      var d=Object.getOwnPropertyDescriptor(p,'length');
      if(d.value!==0 || d.writable || d.enumerable || d.configurable) throw 2;
      print('frozen Array.prototype ok');
    "#;
    let artifact = compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "frozen Array.prototype ok\n"
    );
}

#[test]
fn pop_obeys_deletion_and_length_order() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('pop '+step);}
      function typeError(f){try{f();}catch(e){return e instanceof TypeError;}return false;}
      var a=[1,2]; Object.defineProperty(a,'1',{value:2,configurable:false});
      check(typeError(function(){a.pop();}) && a.length===2 && a[1]===2);
      var empty=[]; Object.defineProperty(empty,'length',{writable:false});
      check(typeError(function(){empty.pop();}) && empty.length===0);
      var locked=[42]; Object.defineProperty(locked,'length',{writable:false});
      check(typeError(function(){locked.pop();}) && locked.length===1 && !Object.hasOwn(locked,'0'));
      var obj={0:8,length:1}; check(Array.prototype.pop.call(obj)===8 && obj.length===0 && !Object.hasOwn(obj,'0'));
      var events='', indexed={length:1}; Object.defineProperty(indexed,'0',{get:function(){events+='g';return 9;},configurable:true});
      check(Array.prototype.pop.call(indexed)===9 && events==='g' && !Object.hasOwn(indexed,'0') && indexed.length===0);
      var failed={length:1}, coercions=0; Object.defineProperty(failed,'0',{value:5,configurable:false});
      failed.toString=function(){coercions++;return 'fail';};
      check(typeError(function(){Array.prototype.pop.call(failed);}) && coercions===0 && failed.length===1);
      print('pop ok');
    "#;
    let artifact = compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "pop ok\n");
}
