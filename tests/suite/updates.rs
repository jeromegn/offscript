use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn updates_capture_receivers_and_indices_once_before_getting_and_setting() {
    for optimize_bindings in [false, true] {
        for optimize_numbers in [false, true] {
            let artifact = compile_javascript_with_options(
                include_str!("../fixtures/updates.js"),
                JavascriptOptions {
                    optimize_bindings,
                    optimize_numbers,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                execute_javascript(&artifact.wasm).unwrap(),
                "updates ok\n",
                "bindings={optimize_bindings}, numbers={optimize_numbers}"
            );
        }
    }
}
