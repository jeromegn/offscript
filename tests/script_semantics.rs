use ferroscript::{compile_javascript, execute_javascript};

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
