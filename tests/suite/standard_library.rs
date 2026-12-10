use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

fn check(source: &str, expected: &str) {
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_bindings,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), expected);
    }
}

#[test]
fn string_characters_use_utf16_and_preserve_coercion_order() {
    check(
        include_str!("../fixtures/string-characters.js"),
        "string characters ok\n",
    );
}

#[test]
fn integer_parsing_preserves_radices_rounding_and_coercion() {
    check(include_str!("../fixtures/parse-int.js"), "parse int ok\n");
}

#[test]
fn floating_parsing_preserves_prefix_grammar_rounding_and_coercion() {
    check(include_str!("../fixtures/parse-float.js"), "parse float ok\n");
}

#[test]
fn minimum_and_random_preserve_basic_numeric_semantics() {
    check(
        r#"
        function eq(a, b) { if (a !== b) throw new Error('mismatch'); }
        eq(Math.min(), 1 / 0); eq(Math.min(3, '2', true), 1);
        eq(1 / Math.min(0, -0), -1 / 0); eq(1 / Math.min(-0, 0), -1 / 0);
        var effects = '';
        var n = Math.min(NaN, { valueOf: function () { effects += 'v'; return -3; } });
        eq(n !== n, true); eq(effects, 'v');
        var caught = false;
        try { Math.min(NaN, Symbol()); } catch (error) { caught = error.name === 'TypeError'; }
        eq(caught, true);
        for (var i = 0; i < 100; i++) {
            var x = Math.random({ valueOf: function () { throw new Error('unused'); } });
            eq(x >= 0 && x < 1, true); eq(1 / x > 0, true);
        }
        Math.random = function () { return 0.25; }; eq(Math.random(), 0.25);
        print('minimum and random ok');
    "#,
        "minimum and random ok\n",
    );
}
