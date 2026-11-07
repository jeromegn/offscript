use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn hypot_handles_all_arguments_in_order_and_scales_extreme_values() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Math.hypot: ' + message); }
      function near(actual, expected) { return Number.isFinite(actual) && Math.abs(actual - expected) <= 4 * Number.EPSILON * Math.abs(expected); }
      check(Math.hypot() === 0 && Math.hypot(-3) === 3, 'empty and single argument');
      check(Math.hypot(3, 4) === 5 && Math.hypot(2, 3, 6) === 7, 'ordinary values');
      check(near(Math.hypot(3, 4, 12), 13) && near(Math.hypot(12, 4, 3), 13), 'repeated rescaling and argument order');
      check(Math.hypot(1e-300, 1e300, 1e-300) === 1e300 && Math.hypot(1e300, 1e-300, 1e-300) === 1e300, 'wide scale and permutation');
      check(Math.hypot(-0, +0, -0) === 0 && !Object.is(Math.hypot(-0), -0), 'zero signs');
      check(near(Math.hypot(1e308, 1e308), 1.4142135623730951e308), 'large values');
      check(near(Math.hypot(1e-300, 1e-300), 1.4142135623730952e-300), 'small values');
      check(Math.hypot(Infinity, NaN) === Infinity && Math.hypot(NaN, -Infinity) === Infinity, 'infinity precedes NaN');
      check(Number.isNaN(Math.hypot(NaN, 1)) && Number.isNaN(Math.hypot(undefined)), 'NaN values');
      var trace = '';
      var a = {valueOf:function(){trace += 'a'; return Infinity;}};
      var b = {valueOf:function(){trace += 'b'; return NaN;}};
      var c = {valueOf:function(){trace += 'c'; return 4;}};
      check(Math.hypot(a, b, c) === Infinity && trace === 'abc', 'coerce all arguments after infinity');
      trace = '';
      check(Number.isNaN(Math.hypot(b, c)) && trace === 'bc', 'coerce all arguments after NaN');
      try { Math.hypot(Symbol(), 1); throw new Error('expected Symbol TypeError'); }
      catch (error) { check(error instanceof TypeError, 'Symbol conversion'); }
      try { Math.hypot(1, 1n); throw new Error('expected BigInt TypeError'); }
      catch (error) { check(error instanceof TypeError, 'BigInt conversion'); }
      check(Math.hypot.name === 'hypot' && Math.hypot.length === 2, 'function metadata');
      var desc = Object.getOwnPropertyDescriptor(Math, 'hypot');
      check(desc.value === Math.hypot && desc.writable && !desc.enumerable && desc.configurable, 'property descriptor');
      check(!Object.prototype.hasOwnProperty.call(Math.hypot, 'prototype'), 'no prototype');
      try { new Math.hypot(); throw new Error('expected constructor rejection'); }
      catch (error) { check(error instanceof TypeError, 'constructor rejection'); }
      print('Math.hypot ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Math.hypot ok\n"
    );
}
