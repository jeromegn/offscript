use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn nullish_property_assignment_preserves_evaluation_order() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error(message); }
      for (let base of [null, undefined]) {
        let count = 0, error;
        try { base.value = ++count; } catch (e) { error = e; }
        check(error instanceof TypeError && count === 1, 'named assignment order');
        let evaluated = 0, coerced = 0;
        let key = { toString() { coerced++; throw new Error('key coercion'); } };
        error = undefined;
        try { base[(evaluated++, key)] = ++count; } catch (e) { error = e; }
        check(error instanceof TypeError && evaluated === 1 && coerced === 0 && count === 2, 'computed assignment order');
        error = undefined;
        try { base.value += ++count; } catch (e) { error = e; }
        check(error instanceof TypeError && count === 2, 'compound assignment reads before RHS');
        error = undefined;
        try { base.value++; } catch (e) { error = e; }
        check(error instanceof TypeError && count === 2, 'update reads before write');
      }
      let object = {value: 1};
      object.value += 2; object['value'] = 4;
      check(object.value === 4, 'ordinary assignment');
      print('null property assignment ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_bindings: optimized,
                optimize_lookups: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "null property assignment ok\n"
        );
    }
}
