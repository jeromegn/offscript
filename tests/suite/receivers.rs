use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

fn check(source: &str, expected: &str) {
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups: optimized,
                optimize_function_tables: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), expected);
    }
}

#[test]
fn reads_preserve_detached_sloppy_calls_and_intentional_captures() {
    check(
        include_str!("../fixtures/receiver-sloppy.js"),
        "detached sloppy ok\n",
    );
}

#[test]
fn reads_preserve_detached_strict_calls() {
    check(
        include_str!("../fixtures/receiver-strict.js"),
        "detached strict ok\n",
    );
}

#[test]
fn runtime_iterator_calls_pass_their_receivers() {
    check(
        include_str!("../fixtures/receiver-iterators.js"),
        "iterator receivers ok\n",
    );
}

#[test]
fn private_and_super_calls_pass_their_receivers() {
    // The pinned QuickJS fails the super getter-call case. Deno and Node
    // agree with the specification and this fixture's expected behavior.
    check(
        include_str!("../fixtures/receiver-classes.js"),
        "class receivers ok\n",
    );
}
