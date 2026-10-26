use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn functions_expose_expected_argument_count_lazily() {
    let source = r#"
      var step = 0;
      function check(ok) { step++; if (!ok) throw new Error('function length ' + step); }
      function f(a,b,c) {} function defaults(a,b=4,c) {} function rest(a,...b) {}
      function pattern({x}, [y], z) {} function patternDefault({x}={}, y) {}
      var arrow = (a,b=1,c) => a; var restArrow = (...args) => args;
      var obj = { method(a,b) {} };
      function* gen(a,b=1) {} async function af(a,b) {}
      check(gen.length === 1 && af.length === 2);
      check(f.length === 3 && defaults.length === 1 && rest.length === 1);
      check(pattern.length === 3 && patternDefault.length === 0 && arrow.length === 1 && restArrow.length === 0 && obj.method.length === 2);
      var desc = Object.getOwnPropertyDescriptor(f, 'length');
      check(desc.value === 3 && !desc.writable && !desc.enumerable && desc.configurable);
      check(Object.hasOwn(f,'length') && Function.prototype.length === 0 && Function.prototype.name === '');
      check(f.bind(null, 1).length === 2 && f.bind(null, 1, 2, 3, 4).length === 0);
      Object.defineProperty(f, 'length', {value: 8}); check(f.length === 8 && f.bind(null, 1).length === 7);
      check(delete f.length && !Object.hasOwn(f, 'length') && f.length === 0);
      var g = function(a,b) {}; check(delete g.length && !Object.hasOwn(g, 'length') && g.length === 0);
      var h = function(a,b,c) {}; var p = h.prototype; check(h.length === 3 && p.constructor === h);
      Object.defineProperty(h, 'length', {get: function(){return 99;}, configurable: true}); check(h.length === 99);
      print('function length ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups: optimized,
                optimize_call_arguments: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "function length ok\n"
        );
    }
}
