use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn for_of_reads_next_once_per_iterator_record() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('iterator next cache');}
      var reads=0, steps=0, closes=0, order='';
      var iterator={return:function(){closes++;return {};}};
      function next(){check(this===iterator);order+='n';return {value:++steps,done:steps>2};}
      Object.defineProperty(iterator,'next',{configurable:true,get:function(){reads++;order+='g';return next;}});
      var iterable={};iterable[Symbol.iterator]=function(){order+='i';return iterator;};
      var seen='';
      for(let item of iterable){
        seen+=item;
        Object.defineProperty(iterator,'next',{configurable:true,get:function(){throw 'next re-read';}});
      }
      check(seen==='12' && reads===1 && steps===3 && closes===0 && order==='ignnn');
      var badRead={next:null,return:function(){closes++;return {};}};
      Object.defineProperty(badRead,'next',{get:function(){throw 71;}});
      var badSource={}; badSource[Symbol.iterator]=function(){return badRead;};
      try {for(let item of badSource){} throw new Error('next getter did not throw');}
      catch(e){check(e===71 && closes===0);}
      var notCallable={next:7,return:function(){closes++;return {};}};
      var badCall={};badCall[Symbol.iterator]=function(){return notCallable;};
      try {for(let item of badCall){} throw new Error('next was callable');}
      catch(e){check(e instanceof TypeError && closes===0);}
      var repeatReads=0;
      var repeat={};Object.defineProperty(repeat,'next',{get:function(){repeatReads++;return function(){return {done:true};};}});
      var repeatSource={};repeatSource[Symbol.iterator]=function(){return repeat;};
      for(var a of repeatSource){} for(var b of repeatSource){}
      check(repeatReads===2);
      print('iterator next cache ok');
    "#;
    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "iterator next cache ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
