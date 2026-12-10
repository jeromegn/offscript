use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn guarded_forwarding_preserves_fallbacks_order_and_escaping_values() {
    for optimize_bindings in [false, true] {
        for optimize_forwarding in [false, true] {
            let artifact = compile_javascript_with_options(
                include_str!("../fixtures/forwarding.js"),
                JavascriptOptions {
                    optimize_bindings,
                    optimize_forwarding,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                execute_javascript(&artifact.wasm).unwrap(),
                "forwarding ok\n",
                "bindings={optimize_bindings}, forwarding={optimize_forwarding}"
            );
            assert_eq!(
                artifact.wat.contains("call $fs_forward_apply"),
                optimize_bindings && optimize_forwarding
            );
        }
    }
}

#[test]
fn forwarding_rejects_formal_parameters_and_other_argument_uses() {
    for source in [
        "function target() {} function named(a) { return target.apply(null, arguments); } named(1);",
        "function target() {} function used() { var x = arguments; return target.apply(null, x); } used(1);",
    ] {
        let artifact =
            compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
        assert!(!artifact.wat.contains("call $fs_forward_apply"));
        execute_javascript(&artifact.wasm).unwrap();
    }
}
