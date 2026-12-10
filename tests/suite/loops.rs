use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn omitted_for_conditions_preserve_break_continue_update_and_return() {
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(
            include_str!("../fixtures/for-loop.js"),
            JavascriptOptions {
                optimize_bindings,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "for loop ok\n");
    }
}
