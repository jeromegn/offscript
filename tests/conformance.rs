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
fn native_error_intrinsics_have_constructor_call_and_inheritance_semantics() {
    let result = run(
        concat!(
            "var calls=0; var input={toString:function(){calls++;return 'message';}}; ",
            "var receiver={}; var called=EvalError.call(receiver,input); ",
            "var constructed=new URIError(input); class SubError extends EvalError{} ",
            "var sub=new SubError(); var ep=Object.getOwnPropertyDescriptor(EvalError,'prototype'); ",
            "var mp=Object.getOwnPropertyDescriptor(called,'message'); ",
            "var np=Object.getOwnPropertyDescriptor(EvalError.prototype,'name'); ",
            "if(typeof EvalError!=='function'||typeof URIError!=='function'||EvalError.name!=='EvalError'||URIError.name!=='URIError'||EvalError.length!==1||URIError.length!==1)throw 1; ",
            "if(calls!==2||called===receiver||called.message!=='message'||constructed.message!=='message')throw 2; ",
            "if(Object.getPrototypeOf(EvalError)!==Error||Object.getPrototypeOf(URIError)!==Error||Object.getPrototypeOf(EvalError.prototype)!==Error.prototype||Object.getPrototypeOf(URIError.prototype)!==Error.prototype)throw 3; ",
            "if(Object.getPrototypeOf(called)!==EvalError.prototype||Object.getPrototypeOf(constructed)!==URIError.prototype||Object.getPrototypeOf(sub)!==SubError.prototype)throw 4; ",
            "if(ep.writable!==false||ep.enumerable!==false||ep.configurable!==false||mp.writable!==true||mp.enumerable!==false||mp.configurable!==true)throw 5; ",
            "if(np.value!=='EvalError'||np.writable!==true||np.enumerable!==false||np.configurable!==true)throw 6; ",
            "if(Object.prototype.hasOwnProperty.call(EvalError(), 'message')||Object.prototype.hasOwnProperty.call(URIError(undefined), 'message'))throw 7;",
        ),
        "",
    );
    assert_eq!(result.status, "pass", "{result:?}");

    let result = run(
        "try { EvalError(Symbol()); throw 0; } catch (error) { if (!(error instanceof TypeError)) throw 1; }",
        "",
    );
    assert_eq!(result.status, "pass", "{result:?}");

    let result = run(
        "var e=new EvalError('runtime'); e.name='URIError'; throw e;",
        "",
    );
    assert_eq!(result.error_type.as_deref(), Some("EvalError"));
    let result = run(
        "var e=URIError('runtime'); e.name='EvalError'; throw e;",
        "",
    );
    assert_eq!(result.error_type.as_deref(), Some("URIError"));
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

#[test]
fn invalid_generated_wasm_is_reported_as_a_compiler_error() {
    // The Wasm is syntactically valid but its function cannot satisfy the
    // declared return type, matching invalid output from the JS compiler.
    let wasm = wat::parse_str("(module (func (result i32)))").unwrap();
    let outcome = conformance::execute(&wasm).unwrap();
    assert_eq!(
        (outcome.phase.as_str(), outcome.status.as_str()),
        ("compile", "error")
    );
    assert_eq!(outcome.error_type, None);
    assert!(outcome.diagnostic.is_some());
}

#[test]
fn restricted_global_property_rejects_lexical_declaration() {
    let result = run("let undefined;", "");
    assert_eq!(result.status, "throw");
    assert_eq!(result.error_type.as_deref(), Some("SyntaxError"));
}

#[test]
fn global_lexical_declaration_rejects_an_existing_var_binding() {
    let result = run("let existingVar;", "var existingVar = 1;");
    assert_eq!(result.status, "throw");
    assert_eq!(result.error_type.as_deref(), Some("SyntaxError"));
}

#[test]
fn global_lexical_binding_respects_existing_property_attributes() {
    let configurable = run(
        "let sharedName = 6; if (sharedName !== 6 || globalThis.sharedName !== 5) throw 0;",
        "Object.defineProperty(globalThis, 'sharedName', {value: 5, configurable: true});",
    );
    assert_eq!(configurable.status, "pass");
    let restricted = run(
        "let restrictedName;",
        "Object.defineProperty(globalThis, 'restrictedName', {value: 1});",
    );
    assert_eq!(restricted.status, "throw");
    assert_eq!(restricted.error_type.as_deref(), Some("SyntaxError"));
}

#[test]
fn bare_global_var_does_not_set_an_existing_accessor() {
    let result = run(
        "var existingAccessor; if (existingAccessor !== 42 || calls !== 0) throw 0;",
        "var calls=0; Object.defineProperty(globalThis, 'existingAccessor', {configurable:true, get:function(){return 42;}, set:function(){calls++;}});",
    );
    assert_eq!(result.status, "pass", "{result:?}");
}
