use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn named_reads_throw_on_null_and_undefined() {
    let source = r#"
        function check(value, message) { if (!value) throw new Error(message); }
        for (let base of [null, undefined]) {
          let caught;
          try { base.value; } catch (e) { caught = e; }
          check(caught instanceof TypeError, 'plain read');
          caught = undefined;
          try { typeof base.value; } catch (e) { caught = e; }
          check(caught instanceof TypeError, 'typeof read');
          caught = undefined;
          let evaluations = 0, conversions = 0;
          let key = { toString() { conversions++; return 'value'; } };
          try { base[(evaluations++, key)](); } catch (e) { caught = e; }
          check(caught instanceof TypeError && evaluations === 1 && conversions === 0, 'computed call order');
          caught = undefined;
          try { base.value(); } catch (e) { caught = e; }
          check(caught instanceof TypeError, 'named call');
          check(base?.value === undefined, 'optional read');
        }
        let count = 0, object = { get value() { count++; return 9; } };
        check(object.value === 9 && count === 1, 'getter');
        check([1, 2].length === 2 && 'abc'.length === 3, 'fast paths');
        check(typeof (12).toString === 'function', 'primitive prototype');
        print('named property reads ok');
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
            "named property reads ok\n"
        );
    }
}
