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

      function ordinary0() { return 0; } function ordinary1(a) { return a; }
      function ordinary2(a,b) { return a+b; }
      function ordinary3(a,b,c) { return a+b+c; } function ordinary4(a,b,c,d) { return a+b+c+d; }
      var ordinary = [ordinary0, ordinary1, ordinary2, ordinary3, ordinary4];
      var arrow0 = () => 0, arrow1 = a => a, arrow2 = (a,b) => a+b;
      var arrow3 = (a,b,c) => a+b+c, arrow4 = (a,b,c,d) => a+b+c+d;
      var arrows = [arrow0, arrow1, arrow2, arrow3, arrow4];
      var methods = {
        m0() { return 0; }, m1(a) { return a; }, m2(a,b) { return a+b; },
        m3(a,b,c) { return a+b+c; }, m4(a,b,c,d) { return a+b+c+d; }
      };
      var methodList = [methods.m0, methods.m1, methods.m2, methods.m3, methods.m4];
      for (var arity = 0; arity <= 4; arity++) {
        check(ordinary[arity].length === arity, 'ordinary arity ' + arity);
        check(ordinary[arity].prototype.constructor === ordinary[arity] &&
          Object.getPrototypeOf(ordinary[arity].prototype) === Object.prototype,
          'ordinary constructor prototype at arity ' + arity);
        check(arrows[arity].length === arity && !Object.prototype.hasOwnProperty.call(arrows[arity], 'prototype'),
          'arrow remains nonconstructible at arity ' + arity);
        check(methodList[arity].length === arity && !Object.prototype.hasOwnProperty.call(methodList[arity], 'prototype'),
          'object method remains nonconstructible at arity ' + arity);
      }
      check(ordinary[2](4, 5) === 9 && arrows[2](4, 5) === 9 && methods.m2(4, 5) === 9,
        'two-argument ordinary, arrow and method calls remain ordinary calls');
      check(ordinary[3].bind(null, 1).length === 2, 'bound arity metadata survives packed flags');

      function* generator0() { yield 0; }
      function* generator1(a) { yield a; }
      function* generator2(a,b) { yield a+b; }
      function* generator3(a,b,c) { yield a+b+c; }
      var generators = [generator0, generator1, generator2, generator3];
      var generatorArgs = [[], [4], [4,5], [4,5,6]];
      var generatorValues = [0, 4, 9, 15];
      for (var generatorArity = 0; generatorArity <= 3; generatorArity++) {
        var generator = generators[generatorArity];
        var generatorPrototype = generator.prototype;
        var iterator = generator.apply(null, generatorArgs[generatorArity]);
        check(generator.length === generatorArity &&
          Object.getPrototypeOf(generatorPrototype) === Object.getPrototypeOf(generator0.prototype) &&
          Object.getPrototypeOf(iterator) === generatorPrototype &&
          iterator.next().value === generatorValues[generatorArity],
          'generator identity and invocation at arity ' + generatorArity);
        check(!Object.prototype.hasOwnProperty.call(generatorPrototype, 'constructor'),
          'generator prototype shape at arity ' + generatorArity);
      }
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
