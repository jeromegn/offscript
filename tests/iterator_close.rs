use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn for_of_iterator_close_preserves_completion_and_scope() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('iterator close');}
      function iterable(next, close){
        var iterator={next:next};
        if(close!==undefined) iterator.return=close;
        var source={}; source[Symbol.iterator]=function(){return iterator;};
        return source;
      }
      function item(){return {value:1,done:false};}
      var calls=0, it=iterable(item,function(){calls++; return {};});
      for(let x of it){break;} check(calls===1);
      function early(){for(let x of it){return x;}}
      check(early()===1 && calls===2);
      try {for(let x of it){throw 17;}} catch(e){check(e===17);}
      check(calls===3);
      var receiver={next:item,return:function(){check(this===receiver);return {};}};
      var receiverSource={};receiverSource[Symbol.iterator]=function(){return receiver;};
      for(let x of receiverSource){break;}
      for(let x of iterable(item,null)){break;}
      for(let x of iterable(item,undefined)){break;}
      var count=0;
      var finite=iterable(function(){count++; return {done:count>2,value:count};},function(){calls++;return {};});
      for(let x of finite){continue;} check(count===3 && calls===3);
      var badNext=iterable(function(){throw 31;},function(){calls++;return {};});
      try {for(let x of badNext){}} catch(e){check(e===31);}
      var badDone=iterable(function(){return {get done(){throw 33;}};},function(){calls++;return {};});
      try {for(let x of badDone){}} catch(e){check(e===33);}
      var badValue=iterable(function(){return {done:false,get value(){throw 32;}};},function(){calls++;return {};});
      try {for(let x of badValue){}} catch(e){check(e===32);} check(calls===3);
      var overrideCount=0, overrideCalls=0;
      var overrideSource=iterable(function(){return {value:1,done:++overrideCount>2};},function(){overrideCalls++;return {};});
      for(let x of overrideSource){try{break;}finally{continue;}}
      check(overrideCalls===0 && overrideCount===3);
      overrideCount=0;
      for(let x of overrideSource){try{continue;}finally{break;}}
      check(overrideCalls===1 && overrideCount===1);
      var original={}, closeError={};
      var rejects=iterable(item,function(){throw closeError;});
      try {for(let x of rejects){throw original;}} catch(e){check(e===original);}
      try {for(let x of rejects){break;} throw new Error('missing close error');} catch(e){check(e===closeError);}
      function returnThroughError(){for(let x of rejects){return 9;}}
      try {returnThroughError(); throw new Error('missing return close error');} catch(e){check(e===closeError);}
      var primitive=iterable(item,function(){return 5;});
      try {for(let x of primitive){break;} throw new Error('missing close type error');} catch(e){check(e instanceof TypeError);}
      try {for(let x of primitive){throw original;}} catch(e){check(e===original);}
      var noncallable=iterable(item,7);
      try {for(let x of noncallable){break;} throw new Error('missing method type error');} catch(e){check(e instanceof TypeError);}
      try {for(let x of noncallable){throw original;}} catch(e){check(e===original);}
      var getterCalls=0, getter={next:item}; Object.defineProperty(getter,'return',{get:function(){getterCalls++;throw closeError;}});
      var getterSource={};getterSource[Symbol.iterator]=function(){return getter;};
      try {for(let x of getterSource){throw original;}} catch(e){check(e===original);}
      try {for(let x of getterSource){break;} throw new Error('missing getter error');} catch(e){check(e===closeError);}
      check(getterCalls===2);
      var target={set x(value){throw original;}};
      try {for(target.x of it){}} catch(e){check(e===original);} check(calls===4);
      var trace=''; var outer=iterable(item,function(){trace+='o';return {};});
      var inner=iterable(item,function(){trace+='i';return {};});
      for(let x of outer){for(let y of inner){break;} break;} check(trace==='io');
      trace=''; try {for(let x of outer){for(let y of inner){throw original;}}} catch(e){check(e===original);}
      check(trace==='io');
      print('iterator close ok');
    "#;
    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "iterator close ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
