use ferroscript::conformance::{self, Request};

fn run(source: &str, harness: &str) -> conformance::Outcome {
    let request = Request {
        source: source.into(),
        harness: harness.into(),
        strict: false,
        raw: false,
    };
    match conformance::compile(&request).unwrap() {
        Ok(artifact) => conformance::execute(&artifact.wasm).unwrap(),
        Err(outcome) => outcome,
    }
}

#[test]
fn structured_errors_are_not_classified_from_names_or_messages() {
    let result = run(
        "var e = new TypeError('x'); e.name='RangeError'; throw e;",
        "",
    );
    assert_eq!(result.phase, "runtime");
    assert_eq!(result.error_type.as_deref(), Some("TypeError"));
    let result = run("throw {name:'TypeError',message:'TypeError'};", "");
    assert_eq!(result.status, "throw");
    assert_eq!(result.error_type, None);
    let result = run("throw 'TypeError';", "");
    assert_eq!(result.error_type, None);
}

#[test]
fn structured_phases_distinguish_user_syntax_harness_and_execution() {
    let result = run("var = ;", "");
    assert_eq!(
        (result.phase.as_str(), result.error_type.as_deref()),
        ("parse", Some("SyntaxError"))
    );
    let result = run(
        "print('must not execute');",
        "throw new TypeError('harness');",
    );
    assert_eq!(result.phase, "harness");
    assert_eq!(result.stdout, "");
    let result = run("throw new SyntaxError('runtime');", "");
    assert_eq!(result.phase, "runtime");
    assert_eq!(result.error_type.as_deref(), Some("SyntaxError"));
}

#[test]
fn raw_syntax_errors_are_observed_without_prefixes() {
    let request = Request {
        source: "#! /bin/js\r\nvar = ;".into(),
        harness: String::new(),
        strict: false,
        raw: true,
    };
    let result = conformance::compile(&request).unwrap().err().unwrap();
    assert_eq!(result.phase, "parse");
    assert_eq!(result.error_type.as_deref(), Some("SyntaxError"));
}
