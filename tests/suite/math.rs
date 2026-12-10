use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn extrema_match_native_oracle_without_host_imports() {
    let artifact = offscript::compile_javascript(&format!(
        "{}\nvar rows = exerciseExtrema(); for (var i = 0; i < rows.length; i++) print(rows[i].join('|'));",
        include_str!("../fixtures/bulk-builtins.js")
    ))
    .unwrap();
    let actual = execute_javascript(&artifact.wasm).unwrap();
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/math-extrema.expected.json")).unwrap();
    let expected = expected
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            row.as_array()
                .unwrap()
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| value.to_string())
                })
                .collect::<Vec<_>>()
                .join("|")
                + "\n"
        })
        .collect::<String>();
    assert_eq!(actual, expected);
    assert!(artifact.wat.contains("fs_js_math_min"));
    assert!(!artifact.wat.contains("\"offscript:js\" \"min\""));
}

#[test]
fn round_preserves_ieee_boundaries_coercions_and_errors() {
    for optimize_numbers in [false, true] {
        let artifact = compile_javascript_with_options(
            include_str!("../fixtures/math-round.js"),
            JavascriptOptions {
                optimize_numbers,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "math round ok\n"
        );
    }
}
