use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn generator_throw_after_nested_catch_runs_outer_finally() {
    let source = r#"
      var unreachable = 0;
      function* g() {
        try {
          yield 1;
          try {
            yield 2;
            throw exception;
          } catch (error) {
            yield error;
          }
          yield 3;
          unreachable += 1;
        } finally {
          yield 4;
        }
        yield 5;
      }
      var exception = {};
      var iter = g();
      if (iter.next().value !== 1 || iter.next().value !== 2 || iter.next().value !== exception ||
          iter.next().value !== 3) throw new Error('precondition yields');
      var injection = {};
      if (iter.throw(injection).value !== 4 || unreachable !== 0) throw new Error('throw enters finally');
      var caught = null;
      try { iter.next(); } catch (error) { caught = error; }
      if (caught !== injection) throw new Error('injected throw propagates after finally');
      if (!iter.next().done || unreachable !== 0) throw new Error('generator completed');
      console.log('generator nested throw ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator nested throw ok\n"
    );
}
