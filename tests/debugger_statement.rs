use ferroscript::{compile_javascript, conformance, execute_javascript};

#[test]
fn debugger_is_a_statement_and_honors_automatic_semicolons() {
    let source = r#"
      var count = 0;
      debugger;
      while (false) debugger;
      if (true) debugger
      +1;
      debugger /* comment with newline
      */ (count++);
      var obj = { debugger: 7 };
      print(count + ' ' + obj.debugger);
    "#;
    let artifact = compile_javascript(source).expect("debugger statement should compile");
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "1 7\n");
}

#[test]
fn debugger_is_not_an_expression() {
    for source in [
        "(debugger);",
        "var value = debugger;",
        "consume(debugger);",
        "debugger + 1;",
        "\\u0064ebugger;",
    ] {
        let request = conformance::Request {
            source: source.into(),
            harness: String::new(),
            strict: false,
            raw: false,
            module: false,
            path: String::new(),
        };
        let outcome = conformance::compile(&request).unwrap().err().unwrap();
        assert_eq!(outcome.phase, "parse", "source: {source}");
        assert_eq!(outcome.error_type.as_deref(), Some("SyntaxError"), "source: {source}");
    }
}
