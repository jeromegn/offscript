use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn object_pattern_defaults_are_lazy_and_preserve_abrupt_close() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('object pattern defaults');}
      var calls=0; function fallback(){calls++;return 7;}
      var got=[];
      for(let {value:x=fallback()} of [{value:42},{value:undefined},{value:null},{value:0},{value:false},{value:''}]) got.push(x);
      check(calls===1 && got[0]===42 && got[1]===7 && got[2]===null && got[3]===0 && got[4]===false && got[5]==='');
      let {a=fallback()}={a:3}; var {b=fallback()}={};
      check(a===3 && b===7 && calls===2);
      var assigned=0; ({a:assigned=fallback()}={a:11}); check(assigned===11 && calls===2);
      ({a:assigned=fallback()}={}); check(assigned===7 && calls===3);
      var target={x:0}; ({a:target.x=fallback()}={a:4}); check(target.x===4 && calls===3);
      ({a:target.x=fallback()}={}); check(target.x===7 && calls===4);
      var trace='', source={get chosen(){trace+='g';return undefined;},extra:9};
      function key(){trace+='k';return 'chosen';}
      function init(){trace+='i';return 5;}
      let {[key()]: selected=init(), ...rest}=source;
      check(selected===5 && trace==='kgi' && rest.extra===9 && !('chosen' in rest));
      var closed=0, thrown={};
      var iterator={next:function(){return {value:{},done:false};},return:function(){closed++;return {};}};
      var src={};src[Symbol.iterator]=function(){return iterator;};
      function fail(){throw thrown;}
      try {for(let {x=fail()} of src){} throw new Error('initializer did not throw');}
      catch(e){check(e===thrown && closed===1);}
      print('object pattern defaults ok');
    "#;
    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "object pattern defaults ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
