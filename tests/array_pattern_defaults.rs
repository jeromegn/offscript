use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn array_pattern_defaults_are_lazy_and_preserve_abrupt_close() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('array pattern defaults');}
      var calls=0; function fallback(){calls++;return 7;}
      var got=[];
      for(let [x=fallback()] of [[42],[undefined],[null],[0],[false],['']]) got.push(x);
      check(calls===1 && got[0]===42 && got[1]===7 && got[2]===null && got[3]===0 && got[4]===false && got[5]==='');
      let [a=fallback()]=[3]; var [b=fallback()]=[undefined];
      check(a===3 && b===7 && calls===2);
      var assigned=0; [assigned=fallback()]=[11]; check(assigned===11 && calls===2);
      [assigned=fallback()]=[undefined]; check(assigned===7 && calls===3);
      var target={x:0}; [target.x=fallback()]=[4]; check(target.x===4 && calls===3);
      [target.x=fallback()]=[undefined]; check(target.x===7 && calls===4);
      let [[c=fallback()]=[99]]=[[5]]; check(c===5 && calls===4);
      let [[d=fallback()]=[undefined]]=[undefined]; check(d===7 && calls===5);
      var closed=0, thrown={};
      var iterator={next:function(){return {value:[undefined],done:false};},return:function(){closed++;return {};}};
      var src={};src[Symbol.iterator]=function(){return iterator;};
      function fail(){throw thrown;}
      try {for(let [x=fail()] of src){} throw new Error('initializer did not throw');}
      catch(e){check(e===thrown && closed===1);}
      print('array pattern defaults ok');
    "#;
    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "array pattern defaults ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
