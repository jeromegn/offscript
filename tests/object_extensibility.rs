use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn extensibility_controls_ordinary_exotic_and_collection_objects() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('extensibility '+step);}
      function typeError(f){try{f();}catch(e){return e instanceof TypeError;}return false;}
      check(!Object.isExtensible(null) && !Object.isExtensible(undefined) && !Object.isExtensible(2));
      check(Object.preventExtensions(null)===null && Object.preventExtensions(undefined)===undefined && Object.preventExtensions(2)===2);
      check(typeError(function(){Reflect.isExtensible(2);}) && typeError(function(){Reflect.preventExtensions(null);}));
      var o={x:1}, symbol=Symbol('s'); check(Object.isExtensible(o) && Reflect.isExtensible(o));
      check(Object.preventExtensions(o)===o && !Object.isExtensible(o) && !Reflect.isExtensible(o) && Reflect.preventExtensions(o));
      o.x=2; o.newName=3; o[symbol]=4; check(o.x===2 && !Object.hasOwn(o,'newName') && !Object.hasOwn(o,symbol));
      check(typeError(function(){'use strict';o.newName=3;}) && typeError(function(){'use strict';o[symbol]=4;}));
      check(!Reflect.defineProperty(o,'newName',{value:3}) && typeError(function(){Object.defineProperty(o,'newName',{value:3});}));
      check(Reflect.defineProperty(o,'x',{value:4}) && o.x===4 && delete o.x && !Reflect.set(o,'x',5));
      var p={}, count=0; Object.defineProperty(p,'setHere',{set:function(v){count=v;},configurable:true});
      var child=Object.create(p); Object.preventExtensions(child); child.setHere=7;
      check(count===7 && !Object.hasOwn(child,'setHere') && Reflect.set(child,'setHere',8) && count===8);
      check(!Reflect.set(child,'newName',1) && Reflect.setPrototypeOf(child,p));
      var symbolSetter=Symbol('setter'); Object.defineProperty(p,symbolSetter,{set:function(v){count=v;},configurable:true});
      child[symbolSetter]=9; check(count===9 && !Object.hasOwn(child,symbolSetter) && Reflect.set(child,symbolSetter,10) && count===10);
      check(!Reflect.setPrototypeOf(child,{}) && Object.getPrototypeOf(child)===p && typeError(function(){Object.setPrototypeOf(child,{});}));
      var arr=[1,,3]; Object.preventExtensions(arr); arr[0]=8; arr[1]=9; arr[3]=10;
      check(arr.length===3 && arr[0]===8 && !Object.hasOwn(arr,'1') && !Object.hasOwn(arr,'3'));
      check(!Reflect.set(arr,'1',9) && !Reflect.defineProperty(arr,'1',{value:9}) && typeError(function(){'use strict';arr[1]=9;}));
      check(Reflect.defineProperty(arr,'0',{value:11}) && arr[0]===11); arr.length=5;
      check(arr.length===5 && !Object.hasOwn(arr,'4') && !Reflect.set(arr,'4',4));
      var pushArray=[1]; Object.preventExtensions(pushArray);
      check(typeError(function(){pushArray.push(2);}) && pushArray.length===1 && pushArray[0]===1 && !Object.hasOwn(pushArray,'1'));
      check(typeError(function(){pushArray.unshift(2);}) && pushArray.length===1 && pushArray[0]===1 && !Object.hasOwn(pushArray,'1'));
      var fillArray=new Array(2); Object.preventExtensions(fillArray);
      check(typeError(function(){fillArray.fill(3);}) && fillArray.length===2 && !Object.hasOwn(fillArray,'0'));
      check(fillArray.reverse()===fillArray && !Object.hasOwn(fillArray,'0') && !Object.hasOwn(fillArray,'1'));
      var reorder=[1,2]; Object.defineProperty(reorder,'0',{get:function(){delete reorder[1];return 1;},configurable:true});
      check(reorder.reverse()===reorder && !Object.hasOwn(reorder,'0') && reorder[1]===1);
      var shiftArray=[1,,]; Object.preventExtensions(shiftArray);
      check(shiftArray.shift()===1 && shiftArray.length===1 && !Object.hasOwn(shiftArray,'0'));
      var copyArray=[1,,]; Object.preventExtensions(copyArray);
      check(typeError(function(){copyArray.copyWithin(1,0,1);}) && !Object.hasOwn(copyArray,'1'));
      var arrayProto={}, arraySetter=0; Object.defineProperty(arrayProto,'0',{set:function(v){arraySetter=v;}});
      var inheritedHole=new Array(1); Object.setPrototypeOf(inheritedHole,arrayProto); Object.preventExtensions(inheritedHole);
      inheritedHole[0]=12; check(arraySetter===12 && !Object.hasOwn(inheritedHole,'0'));
      var dynamic={}, dynamicDesc={get value(){Object.preventExtensions(dynamic);return 2;}};
      check(!Reflect.defineProperty(dynamic,'newKey',dynamicDesc) && !Object.hasOwn(dynamic,'newKey'));
      function F(a,b) {} var fp=F.prototype; Object.preventExtensions(F);
      check(F.prototype===fp && !Object.isExtensible(F) && !Reflect.set(F,'extra',1));
      var promise=Promise.resolve(1); check(Reflect.preventExtensions(promise) && !Reflect.isExtensible(promise) && !Reflect.set(promise,'extra',1));
      function* makeGenerator(){yield 1;} var iterator=makeGenerator(); Object.preventExtensions(iterator);
      check(!Object.isExtensible(iterator) && !Reflect.set(iterator,'extra',1) && iterator.next().value===1);
      function argsTest(){ Object.preventExtensions(arguments); arguments[0]=20; arguments[1]=30; arguments.newName=3; return arguments[0]===20 && !Object.hasOwn(arguments,'1') && !Object.hasOwn(arguments,'newName'); }
      check(argsTest(1));
      var SavedString=String; String=function(){throw 1;}; var boxed=Object('xy'); String=SavedString;
      check(typeof boxed==='object' && Object.getPrototypeOf(boxed)===String.prototype && !Object.hasOwn(boxed,'constructor') && boxed.constructor===String);
      check(Object.keys(boxed).join(',')==='0,1' && Object.getOwnPropertyNames(boxed).join(',')==='0,1,length');
      var str=Object('xy'), inheritedCalls=0, strProto={};
      Object.defineProperty(strProto,'0',{set:function(v){inheritedCalls++;},configurable:true});
      Object.setPrototypeOf(str,strProto); Object.preventExtensions(str);
      check(str[0]==='x' && str.length===2 && Reflect.defineProperty(str,'0',{value:'x'}));
      check(!delete str[0] && !delete str.length && typeError(function(){'use strict';delete str[0];}));
      check(!Reflect.defineProperty(str,'0',{value:'z'}) && !Reflect.set(str,'0','z') && inheritedCalls===0);
      str[0]='z'; check(str[0]==='x' && inheritedCalls===0 && typeError(function(){'use strict';str[0]='z';}));
      check(Reflect.defineProperty(str,'length',{value:2}) && !Reflect.defineProperty(str,'length',{value:3}));
      var strChild=Object.create(str); check(strChild[0]==='x' && '0' in strChild && !Object.hasOwn(strChild,'0'));
      strChild[0]='z'; check(strChild[0]==='x' && !Object.hasOwn(strChild,'0') && typeError(function(){'use strict';strChild[0]='z';}));
      var bytes=new Uint8Array([1,2]); check(Reflect.preventExtensions(bytes) && !Reflect.isExtensible(bytes));
      bytes[0]=255; check(bytes[0]===255 && Reflect.defineProperty(bytes,'1',{value:7}) && bytes[1]===7 && !Reflect.set(bytes,'extra',1));
      var rab=new ArrayBuffer(4,{maxByteLength:8}), track=new Uint8Array(rab), fixed=new Uint8Array(rab,0,2);
      check(!Reflect.preventExtensions(track) && Object.isExtensible(track) && !Reflect.preventExtensions(fixed));
      check(typeError(function(){Object.preventExtensions(track);}) && Object.isExtensible(track));
      rab.resize(0); check(!Reflect.preventExtensions(fixed) && Object.isExtensible(fixed));
      var keyA={}, keyB={}, m=new Map(); m.set(keyA,'a'); Object.preventExtensions(keyA); Object.preventExtensions(keyB); m.set(keyB,'b');
      check(m.get(keyA)==='a' && m.get(keyB)==='b' && m.has(keyA) && m.has(keyB));
      var set=new Set(); set.add(keyA); set.add(keyB); check(set.has(keyA) && set.has(keyB));
      var sd=Object.getOwnPropertyDescriptor(Object,'preventExtensions');
      check(sd.writable && !sd.enumerable && sd.configurable && Object.preventExtensions.name==='preventExtensions' && Object.preventExtensions.length===1);
      check(Reflect.isExtensible.name==='isExtensible' && Reflect.isExtensible.length===1 && typeError(function(){new Reflect.isExtensible();}));
      Object.preventExtensions(globalThis); globalThis.__ext_new__=1; check(!Object.hasOwn(globalThis,'__ext_new__'));
      print('object extensibility ok');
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
            "object extensibility ok\n"
        );
    }
}

#[test]
fn global_declarations_respect_nonextensibility_at_script_boundaries() {
    use ferroscript::conformance::{self, Request};
    fn run(harness: &str, source: &str) -> conformance::Outcome {
        let request = Request {
            source: source.into(),
            harness: harness.into(),
            strict: false,
            raw: false,
            module: false,
            path: String::new(),
        };
        match conformance::compile(&request).unwrap() {
            Ok(artifact) => conformance::execute(&artifact.wasm).unwrap(),
            Err(result) => result,
        }
    }
    for source in ["var blockedGlobal;", "function blockedFunction() {}"] {
        let result = run("Object.preventExtensions(globalThis);", source);
        assert_eq!(result.status, "throw", "{result:?}");
        assert_eq!(
            result.error_type.as_deref(),
            Some("TypeError"),
            "{result:?}"
        );
    }
    let result = run(
        "var existingGlobal=1; Object.preventExtensions(globalThis);",
        "var existingGlobal; existingGlobal=2; if(existingGlobal!==2) throw 1;",
    );
    assert_eq!(result.status, "pass", "{result:?}");
}
