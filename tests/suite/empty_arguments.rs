use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn sharing_empty_buffers_preserves_observable_arguments_and_reentrant_calls() {
    for optimize_empty_arguments in [false, true] {
        for optimize_bindings in [false, true] {
            let artifact = compile_javascript_with_options(
                include_str!("../fixtures/empty-arguments.js"),
                JavascriptOptions {
                    optimize_empty_arguments,
                    optimize_bindings,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                execute_javascript(&artifact.wasm).unwrap(),
                "empty arguments ok\n",
                "empty buffers={optimize_empty_arguments}, bindings={optimize_bindings}"
            );
        }
    }
}
