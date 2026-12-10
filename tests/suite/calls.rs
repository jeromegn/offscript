use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn calls_resolve_callee_before_arguments_and_preserve_receivers() {
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(
            include_str!("../fixtures/calls.js"),
            JavascriptOptions {
                optimize_bindings,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "calls ok\n");
    }
}
