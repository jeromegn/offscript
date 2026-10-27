use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn prototype_mutation_preserves_identity_validation_and_cycles() {
    let source = r#"
      var step=0; function check(ok) { step++; if (!ok) throw new Error('prototype ' + step); }
      function typeError(f) { try { f(); } catch(e) { return e instanceof TypeError; } return false; }
      var a={}, b={x: 1}, c={x: 2};
      check(Object.setPrototypeOf(a,b) === a && Object.getPrototypeOf(a) === b && a.x === 1 && 'x' in a);
      check(Reflect.setPrototypeOf(a,c) && Object.getPrototypeOf(a) === c && a.x === 2);
      check(Reflect.setPrototypeOf(a,c) && Reflect.setPrototypeOf(a,null) && Object.getPrototypeOf(a) === null && a.x === undefined && !('x' in a));
      check(Object.setPrototypeOf(a,b) === a && !Reflect.setPrototypeOf(b,a) && Object.getPrototypeOf(b) === Object.prototype);
      check(typeError(function(){ Object.setPrototypeOf(b,a); }) && Object.getPrototypeOf(b) === Object.prototype);
      check(!Reflect.setPrototypeOf(a,a) && typeError(function(){ Object.setPrototypeOf(a,a); }));
      check(Object.getPrototypeOf(Object.prototype) === null && Reflect.setPrototypeOf(Object.prototype,null));
      check(!Reflect.setPrototypeOf(Object.prototype,{}) && typeError(function(){Object.setPrototypeOf(Object.prototype,{});}));
      check(Object.setPrototypeOf(4,b) === 4 && Object.setPrototypeOf(false,null) === false);
      check(typeError(function(){ Object.setPrototypeOf(null,b); }) && typeError(function(){ Object.setPrototypeOf(undefined,b); }));
      check(typeError(function(){ Object.setPrototypeOf(1,2); }) && typeError(function(){ Reflect.setPrototypeOf(1,{}); }) && typeError(function(){ Reflect.setPrototypeOf({},undefined); }));
      var arr=[1], ap={someKey: 123}; check(Object.setPrototypeOf(arr,ap) === arr && Object.getPrototypeOf(arr) === ap && arr.someKey === 123);
      check(!Reflect.setPrototypeOf(ap,arr));
      function F() {} var fp={flag:5}; check(Reflect.setPrototypeOf(F,fp) && Object.getPrototypeOf(F) === fp && F.flag === 5);
      var bytes=new Uint8Array(2), tp={custom:7}; check(Reflect.setPrototypeOf(bytes,tp) && Object.getPrototypeOf(bytes) === tp && bytes[0] === 0 && bytes.custom === 7);
      var p=Promise.resolve(1), pp={p:8}; check(Reflect.setPrototypeOf(p,pp) && Object.getPrototypeOf(p) === pp && p.p === 8 && !Reflect.setPrototypeOf(pp,p));
      var original=Object.getPrototypeOf(globalThis), globalProto={globalFlag:42};
      check(Reflect.setPrototypeOf(globalThis,globalProto) && Object.getPrototypeOf(globalThis) === globalProto && globalThis.globalFlag === 42);
      check(Reflect.setPrototypeOf(globalThis,original));
      check(Object.getPrototypeOf(true) === Boolean.prototype && typeError(function(){Object.getPrototypeOf(null);}));
      var desc=Object.getOwnPropertyDescriptor(Object,'setPrototypeOf');
      check(desc.writable && !desc.enumerable && desc.configurable && Object.setPrototypeOf.name === 'setPrototypeOf' && Object.setPrototypeOf.length === 2);
      desc=Object.getOwnPropertyDescriptor(Reflect,'setPrototypeOf'); check(desc.writable && !desc.enumerable && desc.configurable && Reflect.setPrototypeOf.name === 'setPrototypeOf' && Reflect.setPrototypeOf.length === 2);
      check(typeError(function(){new Object.setPrototypeOf();}) && typeError(function(){new Reflect.setPrototypeOf();}));
      print('prototype mutation ok');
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
            "prototype mutation ok\n"
        );
    }
}
