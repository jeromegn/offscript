use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn binding_failures_throw_intrinsic_error_objects() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('binding error');}
      var reached=0;
      try { missingBinding; } catch(e) { check(e instanceof ReferenceError); reached++; }
      function assign(){'use strict'; undeclaredBinding=3;}
      try { assign(); } catch(e) { check(e instanceof ReferenceError); reached++; }
      const immutableBinding=4;
      try { immutableBinding=5; } catch(e) { check(e instanceof TypeError); reached++; }
      check(immutableBinding===4);
      check(typeof missingBinding==='undefined');
      check(reached===3);
      print('binding errors ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "binding errors ok\n"
    );
}

#[test]
fn array_constructor_preserves_element_arguments_without_coercing_them() {
    let source = r#"
      function check(ok){if(!ok)throw new Error('array constructor');}
      var object={valueOf:function(){throw new Error('coerced');}};
      var a=Array('x', undefined, object);
      check(a.length===3 && a[0]==='x' && a[1]===undefined && a[2]===object);
      check(1 in a);
      check(Array(object)[0]===object);
      check(new Array('3')[0]==='3');
      check(new Array(undefined).length===1);
      check(new Array(3).length===3 && !(0 in new Array(3)));
      check(new Array().length===0);
      print(new Array('a','b').concat(Array('c')).join(','));
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "a,b,c\n"
    );
}

#[test]
fn script_directives_are_parsed_before_runtime_initialization() {
    for source in [
        "'use strict'; var implements;",
        "'use strict'; function duplicate(a, a) {}",
        "'use strict'; with ({}) {}",
        "'use strict'; delete identifier;",
    ] {
        let error = compile_javascript(source)
            .err()
            .expect("strict early error");
        assert!(
            format!("{error:#}").starts_with("JAWSM parse:"),
            "{error:#}"
        );
    }
    let source = "var implements = 1; function duplicate(a,a){return a;} print(duplicate(1,2));";
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "2\n"
    );
}

#[test]
fn strictness_is_lexical_and_survives_calls_and_exceptions() {
    let source = r#"
      function check(value) { if (!value) throw new Error('strictness'); }
      function sloppy() { return this; }
      function strict() { 'use strict'; return this; }
      function throwing() { 'use strict'; throw 7; }
      function nested() { 'use strict'; return function () { return this; }; }
      check(sloppy() === globalThis);
      check(strict() === undefined);
      check(strict.call(null) === null);
      check(strict.call(7) === 7);
      check(nested()() === undefined);
      try { throwing(); } catch (e) { check(e === 7); }
      check(sloppy() === globalThis);
      var ignored = 1; 'use strict';
      check(sloppy() === globalThis);
      { 'use strict'; }
      check(sloppy() === globalThis);
      print('lexical strictness ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "lexical strictness ok\n"
    );
}

#[test]
fn repl_cells_do_not_share_script_directives() {
    let mut repl = ferroscript::repl::Repl::new(Some(2 * 1024 * 1024)).unwrap();
    assert!(repl.evaluate("'use strict'; var implements;").is_err());
    repl.evaluate("'use strict'; function strictCell(){return this;}")
        .unwrap();
    repl.evaluate("function sloppyCell(){return this;}")
        .unwrap();
    assert_eq!(
        repl.evaluate("print(strictCell() === undefined); print(sloppyCell() === globalThis);")
            .unwrap(),
        "true\ntrue\n"
    );
}
