use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn addition_pairs_preserve_types_effects_and_exception_order() {
    for optimize_bindings in [false, true] {
        for optimize_additions in [false, true] {
            let artifact = compile_javascript_with_options(
                include_str!("../fixtures/addition-pairs.js"),
                JavascriptOptions {
                    optimize_bindings,
                    optimize_additions,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                execute_javascript(&artifact.wasm).unwrap(),
                "addition pairs ok\n",
                "bindings={optimize_bindings}, additions={optimize_additions}"
            );
        }
    }
}

// Count executed Number allocations only while `chain` runs, including any
// helper it calls. Arguments/setup/reporting are excluded, the return is not.
fn count_chain_allocations(wat: &str) -> String {
    let implementation = if wat.contains("(func $fs_scalar_body_chain-1\n") {
        "(func $fs_scalar_body_chain-1"
    } else {
        "(func $chain-1"
    };
    let mut output = String::new();
    let mut chain = false;
    let mut entry = false;
    let mut found = false;
    let mut globals = false;
    let mut function_indent = None;
    for line in wat.lines() {
        let text = line.trim();
        let indent = line.len() - line.trim_start().len();
        if !globals && text.starts_with("(global $") {
            output.push_str("(global $test_count (mut i32) (i32.const 0))\n(global $test_active (mut i32) (i32.const 0))\n");
            globals = true;
        }
        if text.starts_with("(func $") {
            function_indent = Some(indent);
            chain = text == implementation;
            entry = chain;
            found |= chain;
        } else if text == ")" && function_indent == Some(indent) {
            function_indent = None;
        }
        if entry && !text.is_empty() && !text.starts_with('(') {
            output.push_str(
                "i32.const 0\nglobal.set $test_count\ni32.const 1\nglobal.set $test_active\n",
            );
            entry = false;
        }
        if function_indent.is_some() && text == "struct.new $Number" {
            output.push_str("global.get $test_active\nif\nglobal.get $test_count\ni32.const 1\ni32.add\nglobal.set $test_count\nend\n");
        }
        if chain && text == "return" {
            output.push_str("i32.const 0\nglobal.set $test_active\nglobal.get $test_count\nf64.convert_i32_u\ncall $new_number\ncall $create_arguments_1\ncall $log\n");
        }
        output.push_str(line);
        output.push('\n');
    }
    assert!(found && globals);
    output
}

#[test]
fn numeric_addition_chain_allocates_only_its_escaping_return() {
    for optimize_additions in [false, true] {
        let artifact = compile_javascript_with_options(
            // Keep intermediate results outside the existing small-integer
            // cache so this measures physical allocations in both modes.
            "function chain(a,b,c) { return (a+b+c)*2; } print(chain(1000,2000,3000));",
            JavascriptOptions {
                optimize_additions,
                ..Default::default()
            },
        )
        .unwrap();
        let instrumented = wat::parse_str(count_chain_allocations(&artifact.wat)).unwrap();
        assert_eq!(
            execute_javascript(&instrumented).unwrap(),
            if optimize_additions {
                "1\n12000\n"
            } else {
                "3\n12000\n"
            }
        );
    }
}

#[test]
fn dynamic_multiplication_chain_avoids_intermediate_number_boxes() {
    for optimize_additions in [false, true] {
        let artifact = compile_javascript_with_options(
            "function chain(a,b,c,d) { return a*b+c*d; } print(chain(1000,2000,3000,4000));",
            JavascriptOptions { optimize_additions, ..Default::default() },
        ).unwrap();
        let instrumented = wat::parse_str(count_chain_allocations(&artifact.wat)).unwrap();
        assert_eq!(execute_javascript(&instrumented).unwrap(),
            if optimize_additions { "1\n14000000\n" } else { "3\n14000000\n" });
    }
}
