use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn void_initializers_preserve_side_effects_in_strict_and_sloppy_scripts() {
    let body = r#"
      function check(ok, message) {
        if (!ok) throw new Error('void initializer: ' + message);
      }

      var trace = [];
      function effect(label) {
        trace.push(label);
        return 99;
      }

      var direct = void effect('direct');
      trace.push('after-direct');
      check(direct === undefined, 'void call initializer yields undefined');

      var functionDiscarded = void (function() {
        effect('expression-call');
      })();
      trace.push('after-expression');
      check(functionDiscarded === undefined, 'void function expression yields undefined');

      var fn = function() {
        trace.push('function-body');
        return void effect('function-call');
      };
      trace.push('after-function-init');
      var viaFunction = fn();
      trace.push('after-function-call');
      check(typeof fn === 'function', 'function expression initializer is retained');
      check(viaFunction === undefined, 'function returns void result');
      check(
        trace.join('|') === 'direct|after-direct|expression-call|after-expression|after-function-init|function-body|function-call|after-function-call',
        'initializer effects happen once and in source order'
      );
      print('void initializer hoisting ok');
    "#;

    for strict in [false, true] {
        let source = if strict {
            format!("\"use strict\";\n{body}")
        } else {
            body.to_string()
        };
        let artifact = compile_javascript(&source).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "void initializer hoisting ok\n",
            "strict={strict}"
        );
    }
}
