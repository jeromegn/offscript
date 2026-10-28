use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn object_pattern_rest_uses_copy_data_properties_and_property_keys() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('object pattern rest');}
      var sym=Symbol('excluded'), other=Symbol('kept'), coerces=0;
      var key={ [Symbol.toPrimitive]:function(){coerces++;return sym;} };
      var source={a:1, b:2}; source[sym]=3; source[other]=4;
      var {[key]: selected, ...rest}=source;
      check(selected===3 && coerces===1 && !(sym in rest) && rest.a===1 && rest.b===2 && rest[other]===4);

      var trace='', changed={};
      Object.defineProperty(changed,'first',{enumerable:true,configurable:true,get:function(){
        trace+='g'; delete changed.later; changed.added=9; Object.defineProperty(changed,'hidden',{value:8}); return 1;
      }});
      changed.later=2;
      var {first, ...copy}=changed;
      check(first===1 && trace==='g' && !('later' in copy) && copy.added===9 && !('hidden' in copy));

      var liveSource={get first(){Object.defineProperty(this,'later',{enumerable:false});return 1;},later:2};
      var {...liveCopy}=liveSource; check(liveCopy.first===1 && !('later' in liveCopy));

      var keyCalls=0, nullThrew=false;
      function keyOnce(){keyCalls++;return 'x';}
      try { var {[keyOnce()]: x, ...r}=null; } catch(e){nullThrew=e instanceof TypeError; }
      check(nullThrew && keyCalls===0);
      var {0: zero, ...chars}='ab'; check(zero==='a' && chars[1]==='b');

      var target={value:0}, assigned={x:1,y:2};
      ({x:target.value,...target.rest}=assigned);
      check(target.value===1 && target.rest.y===2 && !('x' in target.rest));
      var order='', writeTarget={};
      function patternKey(){order+='p';return 'x';}
      function targetBase(){order+='b';return writeTarget;}
      function targetKey(){order+='t';return 'value';}
      var orderedSource={get x(){order+='g';return 6;}, keep:7};
      ({[patternKey()]:targetBase()[targetKey()],...writeTarget.rest}=orderedSource);
      check(order==='pbtg' && writeTarget.value===6 && writeTarget.rest.keep===7);
      function* suspended(source){let {[yield 'key']: value,...tail}=source;yield value;return tail.keep;}
      var iterator=suspended({x:7,keep:8});
      check(iterator.next().value==='key' && iterator.next('x').value===7 && iterator.next().value===8);
      function* nestedYield(){var x,r;return 1+(({a:x=(yield 1),...r}={a:undefined,b:2}),r.b);}
      var nested=nestedYield();check(nested.next().value===1 && nested.next(3).value===3);
      print('object pattern rest ok');
    "#;
    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "object pattern rest ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
