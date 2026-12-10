use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

fn body<'a>(wat: &'a str, name: &str) -> &'a str {
    // Scalar calls move the implementation behind the legacy ABI adapter.
    let start = wat
        .find(&format!("    (func $fs_scalar_body_{name}-"))
        .or_else(|| wat.find(&format!("    (func ${name}-")))
        .unwrap();
    wat[start..].split("\n    (func ").next().unwrap()
}

fn boxing_sites(body: &str) -> usize {
    // Constant pooling routes computed boxes through its bounded cache helper.
    body.matches("struct.new $Number").count() + body.matches("call $fs_box_number").count()
}

#[test]
fn numeric_locals_preserve_values_control_flow_and_effects() {
    for optimize_bindings in [false, true] {
        for optimize_numbers in [false, true] {
            let artifact = compile_javascript_with_options(
                include_str!("../fixtures/numeric-locals.js"),
                JavascriptOptions {
                    optimize_bindings,
                    optimize_numbers,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                execute_javascript(&artifact.wasm).unwrap(),
                "numeric locals ok\n",
                "bindings={optimize_bindings}, numbers={optimize_numbers}"
            );
        }
    }
}

#[test]
fn numeric_loop_uses_f64_locals_and_only_boxes_the_return() {
    let source = "function hot() { var sum = 0; for (var i = 0; i < 20; i++) sum += i * 2; return sum; } print(hot());";
    let artifact = compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
    let body = body(&artifact.wat, "hot");
    assert!(
        body.contains("(local $fs_binding_") && body.contains(" f64)"),
        "{body}"
    );
    assert!(
        body.contains("f64.add") && body.contains("f64.mul"),
        "{body}"
    );
    assert_eq!(boxing_sites(body), 1, "{body}");
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "380\n");
}

#[test]
fn numeric_assignment_result_shares_its_escaping_box() {
    let source = "function store(a) { var last = a[0]; for (var i = 0; i < 10; i++) last = a[0] = i * 2; return last; } print(store([0]));";
    let artifact = compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
    let body = body(&artifact.wat, "store");
    assert_eq!(boxing_sites(body), 1, "{body}");
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "18\n");
}

#[test]
fn proven_numeric_bitwise_loop_only_boxes_its_return() {
    let source = "function bits() { var x = 1; for (var i = 0; i < 40; i++) x = (x * 1664525 + 1013904223) >>> 0; return x; } print(bits());";
    let artifact = compile_javascript_with_options(source, JavascriptOptions::default()).unwrap();
    let body = body(&artifact.wat, "bits");
    assert!(body.contains("call $fs_number_to_int32"), "{body}");
    assert_eq!(boxing_sites(body), 1, "{body}");
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "3055474921\n");
}
