use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn mapped_arguments_analysis_finds_eval_in_computed_method_names() {
    use boa_ast::scope::Scope;
    use ferroscript_interner::Interner;
    use boa_parser::{Parser, Source};
    use jawsm::contains_eval_identifier_for_arguments_mapping;

    let cases = [
        (
            "function f(a) { ({ [eval('arguments[0] = 7')]() {} }); }",
            "computed object method name",
        ),
        (
            "function f(a) { class C { [eval('arguments[0] = 7')]() {} } }",
            "computed class method name",
        ),
        (
            "function f(a) { return () => ({ [eval('arguments[0] = 7')]() {} }); }",
            "computed method name inside a nested arrow",
        ),
    ];

    for (source, label) in cases {
        let mut parser = Parser::new(Source::from_bytes(source.as_bytes()));
        let mut interner = Interner::default();
        let script = parser
            .parse_script(&Scope::default(), &mut interner)
            .expect("computed method name containing eval should parse");

        assert!(
            contains_eval_identifier_for_arguments_mapping(&script),
            "missed {label}"
        );
    }

    let source = "function f(a) { var evaluate = 0; return a + evaluate; }";
    let mut parser = Parser::new(Source::from_bytes(source.as_bytes()));
    let mut interner = Interner::default();
    let script = parser
        .parse_script(&Scope::default(), &mut interner)
        .expect("eval lookalike should parse");
    assert!(!contains_eval_identifier_for_arguments_mapping(&script));
}

#[test]
fn sloppy_simple_parameter_arguments_aliases_and_disconnects_correctly() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      function mapped(a, b) {
        arguments[0] = 7;
        check(a === 7, 'argument write updates parameter');
        a = 9;
        check(arguments[0] === 9, 'parameter write updates argument');
        check(arguments['0'] === 9, 'static string key reads mapped parameter');
        var key = String(0);
        check(arguments[key] === 9, 'computed string key reads mapped parameter');
        Object.defineProperty(arguments, '0', { value: 11 });
        check(a === 11 && arguments[0] === 11, 'data descriptor value updates alias');
        a = 10;
        check(arguments[key] === 10, 'computed key stays mapped after descriptor materialization');
        var distinctReceiver = {};
        Reflect.set(arguments, '0', 14, distinctReceiver);
        check(a === 10 && distinctReceiver[0] === 14, 'Reflect.set with distinct receiver leaves target binding alone');
        check(Reflect.set(arguments, '0', 15, arguments) && a === 15, 'Reflect.set with target receiver updates binding');
        Object.defineProperty(arguments, '0', { writable: false });
        a = 12;
        check(arguments[0] === 15, 'non-writable descriptor severs alias');
        delete arguments[1];
        b = 13;
        check(!Object.hasOwn(arguments, '1') && b === 13, 'delete severs alias');
      }
      mapped(1, 2);

      function duplicate(a, a) { arguments[0] = 40; check(a === 2, 'earlier duplicate is unmapped'); arguments[1] = 41; check(a === 41, 'last duplicate is mapped'); }
      duplicate(1, 2);
      function duplicateShort(a, a) {
        a = 2;
        check(arguments[0] === 1, 'duplicate name with missing later actual leaves index zero unmapped');
        arguments[0] = 3;
        check(a === 2, 'writing the unmapped surviving actual does not update duplicate parameter');
      }
      duplicateShort(1);

      // The alias remains correct even though parameters change before the
      // function's first read of the arguments binding. Arrows can defer that
      // first read until after the outer function has returned.
      function delayed(a) {
        a = 23;
        return () => arguments[0];
      }
      check(delayed(1)() === 23, 'delayed arrow reads current mapped parameter');

      function computedMethodKey(a) {
        a = 'mapped-key';
        var methods = { [arguments[0]]() { return 42; } };
        return methods['mapped-key']();
      }
      check(computedMethodKey('initial') === 42, 'computed method name reads mapped parameter');

      function reassignedArguments(a) {
        arguments = { 0: 31 };
        a = 32;
        return arguments[0];
      }
      check(reassignedArguments(1) === 31, 'reassignment replaces the implicit arguments object');

      // `with` syntax is not lowered by Ferro yet. The conservative
      // ContainsArguments visitor still traverses its body when this is
      // supported by the compiler.

      function strict(a) { 'use strict'; arguments[0] = 50; check(a === 3, 'strict arguments stay unmapped'); }
      function nonSimple(a = 0) { arguments[0] = 60; check(a === 4, 'non-simple arguments stay unmapped'); }
      strict(3);
      nonSimple(4);

      function* suspended(a) {
        yield 0;
        arguments[0] = 70;
        yield a;
        a = 71;
        yield arguments[0];
      }
      var iterator = suspended(5);
      check(iterator.next().value === 0, 'generator starts');
      check(iterator.next().value === 70, 'mapped arguments survive yield');
      check(iterator.next().value === 71, 'generator parameter write updates argument');
      console.log('mapped arguments ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "mapped arguments ok\n"
    );
}

#[test]
fn mapped_arguments_keep_dynamic_keys_after_property_materialization() {
    let parameters = (0..33).map(|index| format!("p{index}")).collect::<Vec<_>>().join(",");
    let arguments = (0..33).map(|index| index.to_string()).collect::<Vec<_>>().join(",");
    let source = format!(r#"
      function check(value, message) {{ if (!value) throw new Error(message); }}
      function many({parameters}) {{
        var index = 32;
        var key = String(index);
        Object.keys(arguments);
        arguments[key] = 99;
        check(p32 === 99, 'dynamic computed write reaches formal');
        p32 = 100;
        check(arguments[key] === 100, 'dynamic computed read sees formal after materialization');
        Object.defineProperty(arguments, key, {{ value: 101 }});
        check(p32 === 101, 'dynamic descriptor value reaches formal');
        Object.defineProperty(arguments, key, {{ writable: false }});
        p32 = 102;
        check(arguments[key] === 101, 'dynamic non-writable descriptor disconnects');
      }}
      many({arguments});
      console.log('dynamic mapped arguments ok');
    "#);
    assert_eq!(
        execute_javascript(&compile_javascript(&source).unwrap().wasm).unwrap(),
        "dynamic mapped arguments ok\n"
    );
}
