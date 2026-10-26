use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn synchronous_finally_and_default_parameters_preserve_completion_order() {
    let source = r#"
      var trace='';
      function returned() { try { return 1; } finally { trace+='r'; } }
      function thrown() { try { throw 'a'; } finally { trace+='t'; } }
      function replaced() { try { return 2; } finally { return 3; } }
      function nested() {
        try { try { throw 'a'; } catch(e) { throw 'b'; } finally { trace+='i'; } }
        catch(e) { trace+=e; } finally { trace+='o'; }
      }
      console.log(returned(),replaced());
      try { thrown(); } catch(e) { trace+=e; }
      nested();
      try { trace+='n'; } finally { trace+='f'; }
      for(var i=0;i<3;i++) { try { if(i===0) continue; if(i===2) break; trace+=i; } finally { trace+='l'; } }
      var error='outside'; try { throw 'inside'; } catch(error) { trace+=error; }
      console.log(trace,error);
      var defaults=0;
      function fallback() { defaults++; return 42; }
      function argument(x=fallback()) { return x; }
      console.log(argument(9),argument(),defaults);
      for(var j=0;j<3;j++) { try { throw 'hidden'; } catch(error) { continue; } }
      console.log(error);
      var iterations=0;
      while(true) { while(false) {} iterations++; break; }
      do { do {} while(false); iterations++; break; } while(true);
      switch(iterations) { case 2: console.log('loops ok'); break; default: throw 'wrong'; }
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "1 3\nrtaibonfl1llinside outside\n9 42 1\noutside\nloops ok\n"
    );
}
