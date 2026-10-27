use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn object_patterns_without_rest_read_the_live_original() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('object pattern source');}
      var reads=0, obj={get x(){check(this===obj);return ++reads;}};
      let {x:first,x:second}=obj;
      check(first===1 && second===2 && reads===2 && Object.prototype.hasOwnProperty.call(obj,'x'));
      var mutable={b:1}; let {a=(mutable.b=2),b}=mutable;
      check(a===2 && b===2 && mutable.b===2);
      var inherited={get x(){check(this===child); return 13;}};
      var child=Object.create(inherited); let {x}=child; check(x===13);
      var locked={};Object.defineProperty(locked,'x',{value:6,configurable:false});
      let {x:fixed}=locked; check(fixed===6 && locked.x===6);
      var target={v:0}; ({x:target.v}=obj); check(target.v===3 && reads===3);
      var nested={v:5}; let {n:{v:inner}}={n:nested}; check(inner===5 && nested.v===5);
      var received;
      function use({x}){received=x;}
      use(obj); check(received===4 && reads===4);
      print('object pattern source ok');
    "#;
    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "object pattern source ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
