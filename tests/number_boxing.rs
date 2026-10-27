use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn number_boxing_uses_intrinsics_and_preserves_values() {
    let source = r#"
      var step=0; function check(ok){step++;if(!ok)throw new Error('number boxing '+step);}
      var SavedNumber=Number, proto=Number.prototype;
      var d=Object.getOwnPropertyDescriptor(proto,'constructor');
      check(d.value===SavedNumber && d.writable && !d.enumerable && d.configurable);
      Number=function(){throw new Error('wrong constructor');};
      var boxed=Object(42), constructed=new SavedNumber(-0);
      check(typeof boxed==='object' && Object.getPrototypeOf(boxed)===proto && boxed.valueOf()===42);
      check(Object.getPrototypeOf(constructed)===proto && 1/constructed.valueOf()===-Infinity);
      check(Object.prototype.toString.call(boxed)==='[object Number]');
      boxed[Symbol.toStringTag]='Custom'; check(Object.prototype.toString.call(boxed)==='[object Custom]');
      check(!Object.hasOwn(boxed,'constructor') && !Object.hasOwn(constructed,'constructor'));
      check(boxed.constructor===SavedNumber && constructed.constructor===SavedNumber);
      Number=SavedNumber;
      Object.preventExtensions(boxed); boxed.extra=1; check(!Object.hasOwn(boxed,'extra'));
      var count=0, arg={valueOf:function(){count++;return 17;}};
      var x=new Number(arg); check(count===1 && x.valueOf()===17);
      check(new Number(12n).valueOf()===12 && new Number().valueOf()===0);
      print('number boxing ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_lookups: optimized,
            optimize_call_arguments: optimized,
            ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "number boxing ok\n");
    }
}
