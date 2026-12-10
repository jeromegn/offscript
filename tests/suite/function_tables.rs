use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn code_tables_preserve_closure_identity_receivers_construction_and_suspension() {
    for optimize_function_tables in [false, true] {
        let artifact = compile_javascript_with_options(
            include_str!("../fixtures/function-tables.js"),
            JavascriptOptions {
                optimize_function_tables,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            artifact.wat.contains("call_indirect $fs_js_code_table"),
            optimize_function_tables
        );
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "function tables ok\n"
        );
    }
}
