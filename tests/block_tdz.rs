use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn lexical_names_shadow_outer_bindings_before_initialization() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('block temporal dead zone'); }
      var value=10, count=0, rhs=0, closure;
      {
        closure=function(){return value;};
        try { value; } catch(e) { check(e instanceof ReferenceError); count++; }
        try { typeof value; } catch(e) { check(e instanceof ReferenceError); count++; }
        try { value=(rhs=1); } catch(e) { check(e instanceof ReferenceError); count++; }
        try { closure(); } catch(e) { check(e instanceof ReferenceError); count++; }
        check(rhs===1);
        let value=20;
        check(value===20 && closure()===20);
      }
      check(value===10 && count===4);
      {
        try { constant=4; } catch(e) { check(e instanceof ReferenceError); count++; }
        const constant=5;
        try { constant=6; } catch(e) { check(e instanceof TypeError); count++; }
        check(constant===5);
      }
      {
        try { typeof Local; } catch(e) { check(e instanceof ReferenceError); count++; }
        class Local {}
        check(typeof Local==='function');
      }
      {
        try { item; } catch(e) { check(e instanceof ReferenceError); count++; }
        let [item]=[8];
        check(item===8);
      }
      {
        try { let first=second, second=9; } catch(e) { check(e instanceof ReferenceError); count++; }
      }
      check(count===9);
      function localShadow() {
        var value=10, before=false;
        {
          var getter=function(){return value;};
          try { getter(); } catch(e) { before=e instanceof ReferenceError; }
          let value=20;
          check(before && getter()===20);
        }
        return value;
      }
      check(localShadow()===10);
      print('block tdz ok');
    "#;
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_bindings, ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "block tdz ok\n", "optimize_bindings={optimize_bindings}");
    }
}
