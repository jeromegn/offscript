use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn compact_arguments_preserve_identity_mutation_reflection_and_escape() {
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            include_str!("../fixtures/arguments-storage.js"),
            JavascriptOptions {
                optimize_bindings: optimized,
                optimize_lookups: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm)
                .unwrap_or_else(|e| panic!("optimized={optimized}: {e:#}")),
            "arguments storage ok\n"
        );
    }
}

#[test]
fn arguments_snapshot_is_independent_of_reused_native_call_buffers() {
    let artifact = compile_javascript_with_options("", JavascriptOptions::default()).unwrap();
    let mut wat = artifact.wat.replace(
        "(export \"wasi:cli/run@0.2.1#run\" (func $outer_init))",
        "(export \"wasi:cli/run@0.2.1#run\" (func $check_arguments_snapshot))",
    );
    let at = wat.rfind(')').unwrap();
    wat.insert_str(
        at,
        r#"
        (func $check_arguments_snapshot (result i32)
            (local $buffer (ref null $JSArgs))
            (local $saved (ref null $ArgumentsObject))
            i32.const 1 ref.i31 array.new_fixed $JSArgs 1 local.set $buffer
            local.get $buffer ref.as_non_null i32.const 1 call $fs_arguments_object local.set $saved
            local.get $buffer ref.as_non_null i32.const 0 i32.const 0 ref.i31 array.set $JSArgs
            local.get $saved ref.as_non_null f64.const 0 call $fs_get_numeric_index
            ref.cast (ref i31) i31.get_u i32.const 1 i32.ne if unreachable end
            local.get $saved ref.as_non_null struct.get $ArgumentsObject $properties
            ref.is_null i32.eqz if unreachable end
            local.get $saved ref.as_non_null call $fs_arguments_properties drop
            local.get $saved ref.as_non_null struct.get $ArgumentsObject $values
            ref.is_null i32.eqz if unreachable end
            local.get $saved ref.as_non_null f64.const 0 call $fs_get_numeric_index
            ref.cast (ref i31) i31.get_u i32.const 1 i32.ne if unreachable end
            i32.const 0
        )
    "#,
    );
    // Initialize prototypes and literal lookup before exercising reflection.
    wat = wat.replace(
        "i32.const 1 ref.i31 array.new_fixed $JSArgs 1 local.set $buffer",
        "call $outer_init drop i32.const 1 ref.i31 array.new_fixed $JSArgs 1 local.set $buffer",
    );
    assert_eq!(
        execute_javascript(&wat::parse_str(wat).unwrap()).unwrap(),
        ""
    );
}
