use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn nonlexical_loop_completions_restore_lexical_scope() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('nonlexical loop scope');}
      function continuing(){
        function read(){return x;}
        for(var i=0;i<3;i++){continue;}
        let x=42; return read();
      }
      function breaking(){
        function read(){return x;}
        for(var i=0;i<3;i++){break;}
        let x=42; return read();
      }
      function throwing(){
        function read(){return x;}
        try {for(var i=0;i<3;i++){throw 9;}} catch(e){check(e===9);}
        let x=42; return read();
      }
      function nested(){
        function read(){return x;}
        for(var i=0;i<3;i++){
          {let inner=i; if(inner<2) continue;}
          for(var j=0;j<2;j++){continue;}
        }
        let x=42; return read();
      }
      function catching(){
        function read(){return x;}
        for(var i=0;i<3;i++){try {throw i;} catch(e){continue;}}
        let x=42; return read();
      }
      function returning(){
        var x=6;
        try {for(var i=0;i<1;i++){return 5;}} finally {check(x===6);}
      }
      check(continuing()===42 && breaking()===42 && throwing()===42 && nested()===42 && catching()===42 && returning()===5);
      print('nonlexical loop scope ok');
    "#;
    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "nonlexical loop scope ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
