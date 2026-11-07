use ferroscript::conformance::{self, Outcome, Request};

fn run(source: &str, harness: &str, strict: bool) -> Outcome {
    let request = Request { source: source.into(), harness: harness.into(), strict, raw: false, module: false, path: String::new() };
    match conformance::compile(&request).unwrap() {
        Ok(artifact) => conformance::execute(&artifact.wasm).unwrap(),
        Err(outcome) => outcome,
    }
}

#[test]
fn user_declarations_are_instantiated_after_harness() {
    let result = run(
        "var existingAccessor; if(existingAccessor !== 42) throw 0;",
        "Object.defineProperty(globalThis, 'existingAccessor', {configurable:true, get:function(){return 42;}, set:function(_){}});",
        false,
    );
    assert_eq!(result.status, "pass", "{result:?}");
    let result = run(
        "if(userFunction() !== 3 || later() !== 4) throw 0; function userFunction(){return 3;} function later(){return 4;}",
        "if(typeof userFunction !== 'undefined' || typeof later !== 'undefined') throw 0;",
        false,
    );
    assert_eq!(result.status, "pass", "{result:?}");
}

#[test]
fn declaration_failure_is_at_the_user_script_boundary() {
    let result = run("var sharedName;", "let sharedName = 1;", false);
    assert_eq!(result.phase, "runtime", "{result:?}");
    assert_eq!(result.status, "throw", "{result:?}");
    assert_eq!(result.error_type.as_deref(), Some("SyntaxError"));
}

#[test]
fn strict_script_and_function_hoisting_remain_lexical() {
    let result = run(
        "if (outer() !== undefined || hoisted() !== 9) throw 0; function outer(){return this;} function hoisted(){return 9;}",
        "function harnessSloppy(){return this;}",
        true,
    );
    assert_eq!(result.status, "pass", "{result:?}");
    let result = run(
        "function f(x){if(local()!==7 || x!==3) throw 0; var x; function local(){return 7;} return x;} if(f(3)!==3) throw 0;",
        "",
        false,
    );
    assert_eq!(result.status, "pass", "{result:?}");
}
