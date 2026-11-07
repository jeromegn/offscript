use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn annex_b_html_close_comments_are_lexed_as_line_comments() {
    for (source, expected) in [
        (
            "--> first-line comment\nvar n = 1;\nprint(n);",
            "1\n",
        ),
        (
            "/* first */ /* second */--> first-line comment\nprint(2);",
            "2\n",
        ),
        (
            "var values = [23]\n-->[0];\nprint(values[0]);",
            "23\n",
        ),
        (
            "var n = 0;\n/*\n*/--> trailing HTML-style comment\nn++;\nprint(n);",
            "1\n",
        ),
        (
            "'use strict';\nvar n = 1;\n--> strict-script comment\nn++;\nprint(n);",
            "2\n",
        ),
    ] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions::default())
            .expect("Annex B HTML close comment should parse in Script code");
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), expected);
    }

    assert!(compile_javascript_with_options(
        "var n = 0; --> this is not at the start of a line\nn++;",
        JavascriptOptions::default(),
    )
    .is_err());

    let artifact = compile_javascript_with_options(
        "if (true) function legacy() { return 7; } print(legacy());",
        JavascriptOptions::default(),
    )
    .expect("Annex B if-clause functions are supported");
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "7\n");
}
