use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn lazy_object_metadata_preserves_keys_symbols_and_independent_copies() {
    for optimize_bindings in [false, true] {
        for optimize_lookups in [false, true] {
            let artifact = compile_javascript_with_options(
                include_str!("../fixtures/object-metadata.js"),
                JavascriptOptions {
                    optimize_bindings,
                    optimize_lookups,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                execute_javascript(&artifact.wasm).unwrap(),
                "object metadata ok\n",
                "bindings={optimize_bindings}, lookups={optimize_lookups}"
            );
        }
    }
}
