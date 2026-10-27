use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn classic_lexical_loop_tdz_closures_and_completions() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('classic lexical loop');}
      var outer=7, count=0;
      try {for(let outer=outer; false;) {}} catch(e){check(e instanceof ReferenceError);count++;}
      try {for(let a=b,b=1; false;) {}} catch(e){check(e instanceof ReferenceError);count++;}
      check(count===2 && outer===7);
      var closures=[], initial;
      for(let i=0, read=function(){return i;}; i<3; i++) {
        if(i===0) initial=read;
        closures.push(function(){return i;});
      }
      check(initial()===0 && closures[0]()===0 && closures[1]()===1 && closures[2]()===2);
      var pair;
      for(let [a,b]=[1,2]; a<2; a++) {pair=function(){return a+b;};}
      check(pair()===3);
      var updates=[];
      for(let i=0; i<2; updates.push(function(){return i;}),i++) {}
      check(updates[0]()===1 && updates[1]()===2);
      var c=[]; for(const x=4; c.length<2;) {c.push(function(){return x;});}
      check(c[0]()===4 && c[1]()===4);
      var trace='';
      for(let outer=0; outer<5; outer++) {if(outer===0) continue; trace+=outer; if(outer===2) break;}
      check(trace==='12' && outer===7);
      try {for(let outer=9; outer<10; outer++) {throw outer;}} catch(e) {check(e===9 && outer===7);}
      function fail(){throw 41;}
      try {for(let outer=2; fail();) {}} catch(e) {check(e===41 && outer===7);}
      try {for(let outer=2; outer<3; fail()) {}} catch(e) {check(e===41 && outer===7);}
      function early(){var x=6; try {for(let x=5; ; x++) {return function(){return x;};}} finally {check(x===6);}}
      check(early()()===5);
      print('classic lexical loop ok');
    "#;
    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "classic lexical loop ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
