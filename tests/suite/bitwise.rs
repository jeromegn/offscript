use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn bitwise_initializers_hoist_correctly_and_preserve_operand_effects() {
    for optimize_bindings in [false, true] {
        for optimize_numbers in [false, true] {
            let artifact = compile_javascript_with_options(
                include_str!("../fixtures/bitwise.js"),
                JavascriptOptions {
                    optimize_bindings,
                    optimize_numbers,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                execute_javascript(&artifact.wasm).unwrap(),
                "bitwise ok\n",
                "bindings={optimize_bindings}, numbers={optimize_numbers}"
            );
        }
    }
}
