use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

/// Whether compiled code outside the runtime's own `fs_forward_*` helpers
/// calls the forwarding fast path. `fs_forward_apply_scalar` always calls
/// `fs_forward_apply` as its fallback, so a whole-WAT search is not enough.
fn forwards_user_calls(wat: &str) -> bool {
    let mut runtime_helper = false;
    for line in wat.lines() {
        if let Some(name) = line.trim_start().strip_prefix("(func ") {
            runtime_helper = name.starts_with("$fs_forward_");
        }
        if !runtime_helper && line.contains("call $fs_forward_apply") {
            return true;
        }
    }
    false
}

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
                forwards_user_calls(&artifact.wat),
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
        assert!(!forwards_user_calls(&artifact.wat));
        execute_javascript(&artifact.wasm).unwrap();
    }
}
