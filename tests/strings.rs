use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn typeof_handles_dynamic_strings_and_all_primitive_kinds() {
    let artifact = ferroscript::compile_javascript(
        r#"
      print(typeof String.fromCharCode(97));
      print(typeof ('a' + String.fromCharCode(98)));
      print(typeof null); print(typeof undefined);
      print(typeof 1n); print(typeof Symbol('x'));
      print(typeof false); print(typeof 42);
    "#,
    )
    .unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "string\nstring\nobject\nundefined\nbigint\nsymbol\nboolean\nnumber\n"
    );
}

#[test]
fn concatenation_preserves_utf16_primitive_conversion_and_exception_order() {
    for (optimize_numbers, optimize_additions, optimize_strings) in [
        (false, false, false),
        (false, false, true),
        (true, false, true),
        (true, true, false),
        (true, true, true),
    ] {
        let artifact = compile_javascript_with_options(
            include_str!("fixtures/string-concatenation.js"),
            JavascriptOptions {
                optimize_numbers,
                optimize_additions,
                optimize_strings,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "string concatenation ok\n",
            "numbers={optimize_numbers}, additions={optimize_additions}, strings={optimize_strings}"
        );
    }
}
