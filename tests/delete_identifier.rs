use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn delete_identifier_respects_bindings_and_global_properties() {
    let source = r#"
        var checks = 0;
        function check(value) { checks++; if (!value) throw new Error('delete identifier '+checks); }
        check(delete neverDeclared === true);
        for (var name of ['Date', 'JSON']) {
          var descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
          check(descriptor.writable && descriptor.configurable && !descriptor.enumerable);
        }
        check(JSON.parse('{"x":1}').x === 1 && JSON.stringify({x: 1}) === '{"x":1}');
        check(typeof Date === 'function' && new Date(0).getTime() === 0);
        var declared = 11;
        check(delete declared === false && declared === 11);
        function ordinary() {}
        check(delete ordinary === false && typeof ordinary === 'function');
        let lexical = 12;
        check(delete lexical === false && lexical === 12);
        {
          check(delete pending === false);
          let pending = 3;
          check(pending === 3);
        }
        function local(parameter) {
          var variable = 13;
          check(delete parameter === false && parameter === 14);
          check(delete variable === false && variable === 13);
          return () => variable;
        }
        check(local(14)() === 13);
        try { throw 15; } catch (caught) {
          check(delete caught === false && caught === 15);
        }
        implicitDeleteTarget = 16;
        check(delete implicitDeleteTarget === true);
        check(typeof implicitDeleteTarget === 'undefined');
        var getterCalls = 0;
        Object.defineProperty(globalThis, 'configurableDeleteTarget', {
          get: function() { getterCalls++; return 17; }, configurable: true
        });
        check(delete configurableDeleteTarget === true && getterCalls === 0);
        check(typeof configurableDeleteTarget === 'undefined');
        Object.defineProperty(globalThis, 'fixedDeleteTarget', {
          get: function() { getterCalls++; return 18; }, configurable: false
        });
        check(delete fixedDeleteTarget === false && getterCalls === 0);
        var savedDate = Date, savedJSON = JSON;
        check(delete Date === true && typeof Date === 'undefined');
        check(delete JSON === true && typeof JSON === 'undefined');
        globalThis.Date = savedDate;
        globalThis.JSON = savedJSON;
        check(Date === savedDate && JSON === savedJSON);
        print('delete identifiers ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_bindings: optimized,
                optimize_lookups: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "delete identifiers ok\n"
        );
    }
}

#[test]
fn strict_delete_identifier_is_a_syntax_error() {
    assert!(
        compile_javascript_with_options("'use strict'; delete x;", Default::default()).is_err()
    );
}

#[test]
fn deleting_a_global_var_backed_by_a_configurable_property_updates_bindings() {
    let request = ferroscript::conformance::Request {
        harness: "Object.defineProperty(globalThis, 'existingDeleteTarget', {value: 42, writable: true, configurable: true});".into(),
        source: r#"
            var existingDeleteTarget;
            var retainedAfterDelete = 7;
            function readRetained() { return retainedAfterDelete; }
            if (existingDeleteTarget !== 42 || readRetained() !== 7) throw new Error('setup');
            if (delete existingDeleteTarget !== true) throw new Error('delete');
            if (typeof existingDeleteTarget !== 'undefined' || readRetained() !== 7) throw new Error('binding');
            print('configurable global ok');
        "#.into(),
        strict: false,
        raw: false,
        module: false,
        path: String::new(),
    };
    let artifact = ferroscript::conformance::compile(&request)
        .unwrap()
        .unwrap();
    let result = ferroscript::conformance::execute(&artifact.wasm).unwrap();
    assert_eq!(
        (
            result.phase.as_str(),
            result.status.as_str(),
            result.stdout.as_str()
        ),
        ("runtime", "pass", "configurable global ok\n")
    );
}
