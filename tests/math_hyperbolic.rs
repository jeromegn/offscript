use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn hyperbolic_and_compensated_math_obey_numeric_conversion_and_edges() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var names = ['expm1', 'log1p', 'sinh', 'cosh', 'tanh', 'asinh', 'acosh', 'atanh'];
      for (var i = 0; i < names.length; i++) {
        var name = names[i], fn = Math[name];
        var desc = Object.getOwnPropertyDescriptor(Math, name);
        check(fn.name === name && fn.length === 1, name + ' metadata');
        check(desc.value === fn && desc.writable && !desc.enumerable && desc.configurable, name + ' descriptor');
        try { new fn(0); throw new Error('constructed'); }
        catch (error) { check(error instanceof TypeError, name + ' constructor'); }
        check(Number.isNaN(fn()) && Number.isNaN(fn(NaN)), name + ' NaN');
        var calls = 0, value = {valueOf:function(){calls++; return 0;}};
        fn(value, {valueOf:function(){throw new Error('extra argument');}});
        check(calls === 1, name + ' coercion');
        try { fn(1n); throw new Error('accepted BigInt'); }
        catch (error) { check(error instanceof TypeError, name + ' BigInt'); }
      }
      var signed = ['expm1', 'log1p', 'sinh', 'tanh', 'asinh', 'atanh'];
      for (var j = 0; j < signed.length; j++)
        check(Object.is(Math[signed[j]](-0), -0), signed[j] + ' negative zero');
      check(Math.expm1(-Infinity) === -1 && Math.expm1(Infinity) === Infinity, 'expm1 infinities');
      check(Math.log1p(-1) === -Infinity && Number.isNaN(Math.log1p(-2)), 'log1p domain');
      check(Math.cosh(-0) === 1 && Math.cosh(-Infinity) === Infinity, 'cosh edges');
      check(Math.sinh(-Infinity) === -Infinity && Math.tanh(-Infinity) === -1, 'hyperbolic infinities');
      check(Math.asinh(-Infinity) === -Infinity && Math.acosh(Infinity) === Infinity, 'inverse infinities');
      check(Math.acosh(1) === 0 && Number.isNaN(Math.acosh(0)), 'acosh domain');
      check(Math.atanh(-1) === -Infinity && Math.atanh(1) === Infinity && Number.isNaN(Math.atanh(2)), 'atanh domain');
      check(Math.abs(Math.expm1(1e-12) - 1e-12) < 1e-23, 'expm1 near zero');
      check(Math.abs(Math.log1p(1e-12) - 1e-12) < 1e-23, 'log1p near zero');
      var sentinel = {}, caught = false;
      try { Math.sinh({valueOf:function(){throw sentinel;}}); } catch (error) { caught = error === sentinel; }
      check(caught, 'abrupt conversion');
      print('Math extended ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Math extended ok\n"
    );
}
