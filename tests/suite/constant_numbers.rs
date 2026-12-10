use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn constant_numbers_preserve_primitive_values_and_object_identity() {
    for optimize_constants in [false, true] {
        for optimize_numbers in [false, true] {
            let artifact = compile_javascript_with_options(
                include_str!("../fixtures/constant-numbers.js"),
                JavascriptOptions {
                    optimize_constants,
                    optimize_numbers,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                execute_javascript(&artifact.wasm).unwrap(),
                "constant numbers ok\n",
                "constants={optimize_constants}, numeric locals={optimize_numbers}"
            );
        }
    }
}

#[test]
fn repeated_literal_arrays_reuse_numbers_but_remain_distinct() {
    let source = "function make() { return [0, 1, 2, 3.5]; } var a = make(), b = make(); a[0] = 4; print(a === b); print(b[0]);";
    for optimize_constants in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_constants,
                ..Default::default()
            },
        )
        .unwrap();
        // Inspect the implementation, which may sit behind an ABI adapter.
        let start = artifact
            .wat
            .find("    (func $fs_scalar_body_make-")
            .or_else(|| artifact.wat.find("    (func $make-"))
            .unwrap();
        let body = artifact.wat[start..].split("\n    (func ").next().unwrap();
        assert_eq!(
            body.matches("struct.new $Number").count(),
            if optimize_constants { 0 } else { 4 },
            "{body}"
        );
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "false\n0\n");
    }
}
