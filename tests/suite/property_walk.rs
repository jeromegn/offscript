use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn iterative_property_walk_preserves_mixed_prototypes_and_live_mutation() {
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            include_str!("../fixtures/property-walk.js"),
            JavascriptOptions {
                optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "property walk ok\n"
        );
    }
}
