use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn apply_preserves_array_like_access_and_call_semantics() {
    for optimize_bindings in [false, true] {
        for optimize_lookups in [false, true] {
            let artifact = compile_javascript_with_options(
                include_str!("../fixtures/apply.js"),
                JavascriptOptions {
                    optimize_bindings,
                    optimize_lookups,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "apply ok\n");
        }
    }
}

#[test]
fn oversized_apply_lists_fail_before_index_access() {
    let artifact = compile_javascript_with_options(
        r#"
        var reads = 0, calls = 0;
        function target() { calls++; }
        function check(length) {
            var source = { length: length };
            Object.defineProperty(source, '0', { get: function () { reads++; return 1; } });
            var caught = false;
            try { target.apply(null, source); }
            catch (error) { caught = error.name === 'RangeError'; }
            if (!caught) throw new Error('missing argument limit');
        }
        check(65537); check(2147483648); check(4294967296); check(1 / 0);
        if (reads !== 0 || calls !== 0) throw new Error('limit ordering');
        function accepted(length) {
            var marker = {};
            var source = { length: length };
            Object.defineProperty(source, '0', { get: function () { reads++; throw marker; } });
            var caught = false;
            try { target.apply(null, source); }
            catch (error) { caught = error === marker; }
            if (!caught) throw new Error('valid boundary rejected');
        }
        accepted(65536); accepted(65536.9);
        if (reads !== 2 || calls !== 0) throw new Error('boundary ordering');
        print('limit ok');
        "#,
        JavascriptOptions::default(),
    )
    .unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "limit ok\n");
}
