use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};
use ferroscript::conformance::{self, Request};
use ferroscript::repl::Repl;

#[test]
fn global_lexicals_exist_before_source_execution_without_becoming_object_properties() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('global tdz');}
      var hits=0, rhs=0, read=function(){return globalName;};
      Object.defineProperty(globalThis,'globalName',{configurable:true,get:function(){hits++;return 42;}});
      try {globalName;} catch(e){check(e instanceof ReferenceError); hits+=10;}
      try {typeof globalName;} catch(e){check(e instanceof ReferenceError); hits+=10;}
      try {globalName=(rhs=1);} catch(e){check(e instanceof ReferenceError); hits+=10;}
      try {read();} catch(e){check(e instanceof ReferenceError); hits+=10;}
      check(hits===40 && rhs===1);
      let globalName=7;
      check(globalName===7 && read()===7 && globalThis.globalName===42 && hits===41);
      try {typeof Future;} catch(e){check(e instanceof ReferenceError); hits++;}
      class Future {}
      check(typeof Future==='function' && hits===42);
      print('global tdz ok');
    "#;
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_bindings, ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "global tdz ok\n", "optimize_bindings={optimize_bindings}");
    }
}

fn request(source: &str, harness: &str) -> conformance::Outcome {
    let request = Request {
        source: source.into(), harness: harness.into(), strict: false, raw: false,
        module: false, path: String::new(),
    };
    match conformance::compile(&request).unwrap() {
        Ok(artifact) => conformance::execute(&artifact.wasm).unwrap(),
        Err(outcome) => outcome,
    }
}

#[test]
fn harness_and_user_declarations_have_separate_instantiation_boundaries() {
    let result = request(
        "if (typeof later !== 'undefined') throw 0; function read(){return later;} try {read();throw 0;} catch(e){if(!(e instanceof ReferenceError)) throw e;} let later=3; if(read()!==3) throw 0;",
        "if(typeof later !== 'undefined') throw 0;",
    );
    // `typeof later` in the user script is itself in the TDZ.
    assert_eq!((result.phase.as_str(),result.status.as_str(),result.error_type.as_deref()), ("runtime","throw",Some("ReferenceError")), "{result:?}");
    let result = request(
        "function read(){return later;} try {read();throw 0;} catch(e){if(!(e instanceof ReferenceError)) throw e;} let later=3; if(read()!==3) throw 0;",
        "if(typeof later !== 'undefined') throw 0;",
    );
    assert_eq!(result.status,"pass", "{result:?}");
    let result = request("let previous;", "let previous=1;");
    assert_eq!((result.phase.as_str(),result.status.as_str(),result.error_type.as_deref()), ("runtime","throw",Some("SyntaxError")), "{result:?}");
    let result = request("let fresh; function forbidden(){}", "Object.defineProperty(globalThis,'forbidden',{value:1,configurable:false});");
    assert_eq!((result.phase.as_str(),result.status.as_str(),result.error_type.as_deref()), ("runtime","throw",Some("TypeError")), "{result:?}");
}

#[test]
fn failed_global_instantiation_and_abrupt_execution_leave_correct_repl_bindings() {
    let mut repl=Repl::new(Some(2 * 1024 * 1024)).unwrap();
    repl.evaluate("Object.defineProperty(globalThis,'restricted',{value:1,configurable:false}); Object.defineProperty(globalThis,'forbidden',{value:1,configurable:false}); Object.defineProperty(globalThis,'allowedFn',{value:undefined,writable:true,enumerable:true,configurable:false}); let earlier=4;").unwrap();
    assert!(repl.evaluate("let permitted=1; let restricted=2;").is_err());
    assert!(repl.evaluate("let fresh=1; var earlier;").is_err());
    assert!(repl.evaluate("let otherFresh=1; function earlier(){};").is_err());
    assert!(repl.evaluate("let lastFresh=1; function forbidden(){};").is_err());
    assert_eq!(repl.evaluate("console.log(typeof permitted); console.log(typeof fresh); console.log(typeof otherFresh); console.log(typeof lastFresh); console.log(earlier); console.log(globalThis.forbidden);").unwrap(), "undefined\nundefined\nundefined\nundefined\n4\n1\n");
    assert_eq!(repl.evaluate("function allowedFn(){return 8;} console.log(allowedFn());").unwrap(), "8\n");
    assert!(repl.evaluate("globalThis.saved=function(){return pending;}; throw 'stop'; let pending=1;").is_err());
    assert_eq!(repl.evaluate("try {typeof pending;} catch(e){console.log(e instanceof ReferenceError);} try {saved();} catch(e){console.log(e instanceof ReferenceError);}").unwrap(), "true\ntrue\n");
    assert!(repl.evaluate("let pending=2;").is_err());
    assert_eq!(repl.evaluate("console.log('still running');").unwrap(), "still running\n");
}
