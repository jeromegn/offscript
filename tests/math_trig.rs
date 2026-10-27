use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn trigonometric_math_builtins_follow_numeric_conversion_and_ieee_edges() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Math trig: ' + message); }
      var names = ['sin', 'cos', 'tan', 'asin', 'acos', 'atan'];
      for (var i = 0; i < names.length; i++) {
        var name = names[i], fn = Math[name];
        check(fn.name === name && fn.length === 1, name + ' metadata');
        var desc = Object.getOwnPropertyDescriptor(Math, name);
        check(desc.value === fn && desc.writable && !desc.enumerable && desc.configurable, name + ' descriptor');
        check(!Object.prototype.hasOwnProperty.call(fn, 'prototype'), name + ' no prototype');
        try { new fn(0); throw new Error(name + ' constructed'); }
        catch (error) { check(error instanceof TypeError, name + ' construct rejection'); }
        check(Number.isNaN(fn()) && Number.isNaN(fn(NaN)), name + ' NaN');
      }
      check(Object.is(Math.sin(-0), -0) && Object.is(Math.sin(0), 0), 'sin signed zero');
      check(Math.abs(Math.sin(Math.PI / 6) - 0.5) < 1e-15, 'sin finite value');
      check(Math.abs(Math.sin(Math.PI)) < 1e-15, 'sin pi');
      check(Math.cos(-0) === 1 && Math.cos(Infinity) !== Math.cos(Infinity), 'cos zero and infinity');
      check(Math.abs(Math.cos(Math.PI / 3) - 0.5) < 1e-15, 'cos finite value');
      check(Object.is(Math.tan(-0), -0) && Math.tan(Infinity) !== Math.tan(Infinity), 'tan zero and infinity');
      check(Math.abs(Math.tan(Math.PI / 4) - 1) < 1e-15, 'tan finite value');
      check(Object.is(Math.asin(-0), -0) && Math.asin(1) === Math.PI / 2 && Math.asin(-1) === -Math.PI / 2, 'asin range');
      check(Number.isNaN(Math.asin(1.01)) && Number.isNaN(Math.asin(Infinity)), 'asin domain');
      check(Math.acos(1) === 0 && Math.acos(-1) === Math.PI && Math.acos(0) === Math.PI / 2, 'acos range');
      check(Number.isNaN(Math.acos(2)) && Number.isNaN(Math.acos(-Infinity)), 'acos domain');
      check(Object.is(Math.atan(-0), -0) && Math.atan(Infinity) === Math.PI / 2 && Math.atan(-Infinity) === -Math.PI / 2, 'atan range');
      var calls = 0, value = {valueOf:function(){calls++; return 0.5;}};
      check(Math.asin(value, {valueOf:function(){throw new Error('extra argument converted');}}) > 0 && calls === 1, 'coercion and ignored extras');
      var sentinel = {}, caught = false;
      try { Math.cos({valueOf:function(){throw sentinel;}}); } catch (error) { caught = error === sentinel; }
      check(caught, 'conversion exception identity');
      try { Math.atan(Symbol()); throw new Error('expected Symbol TypeError'); }
      catch (error) { check(error instanceof TypeError, 'Symbol conversion'); }
      try { Math.tan(1n); throw new Error('expected BigInt TypeError'); }
      catch (error) { check(error instanceof TypeError, 'BigInt conversion'); }
      print('Math trig ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Math trig ok\n"
    );
}
