use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn iterable_loop_bindings_have_tdz_fresh_cells_and_restore_outer_scope() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('iterable loop binding');}
      var values=[1,2], keys={a:1,b:2}, count=0;
      try {for(let values of values){} } catch(e){check(e instanceof ReferenceError);count++;}
      try {for(const keys in keys){} } catch(e){check(e instanceof ReferenceError);count++;}
      check(count===2 && values.length===2 && keys.a===1);
      var rhsClosure;
      function captureRhs(f){rhsClosure=f; return [1];}
      for(let hidden of captureRhs(function(){return hidden;})) {}
      try {rhsClosure(); throw new Error('RHS closure escaped TDZ');}
      catch(e) {check(e instanceof ReferenceError);}
      var closures=[];
      for(let value of values) {closures.push(function(){return value;});}
      check(closures[0]()===1 && closures[1]()===2 && typeof value==='undefined');
      var keyClosures=[];
      for(const key in keys) {keyClosures.push(function(){return key;});}
      check(keyClosures.length===2 && keyClosures[0]()==='a' && keyClosures[1]()==='b' && typeof key==='undefined');
      var trace='', shadow=10;
      for(let shadow of [1,2,3]) {if(shadow===1) continue; trace+=shadow; if(shadow===2) break;}
      check(trace==='2' && shadow===10);
      try {for(let shadow of [4]) {throw shadow;}} catch(e){check(e===4 && shadow===10);}
      function early(){var x=9; try {for(let x of [7]) {return function(){return x;};}} finally {check(x===9);}}
      check(early()()===7);
      var nested=[];
      for(let a of [1,2]) {
        for(let b of [3]) {nested.push(function(){return a+b;}); continue;}
      }
      check(nested.length===2 && nested[0]()===4 && nested[1]()===5);
      var dest; for(dest of [5]){} check(dest===5);
      var field; for(field in {only:1}){} check(field==='only');
      var iterator={next:function(){return {done:true,get value(){throw 'value read after done';}};}};
      var iterable={}; iterable[Symbol.iterator]=function(){return iterator;};
      for(let ignored of iterable) {throw 'unexpected iteration';}
      print('iterable loop bindings ok');
    "#;
    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "iterable loop bindings ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
