use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn atan2_obeys_argument_order_ieee_edges_and_builtin_metadata() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Math.atan2: ' + message); }
      check(Math.atan2(1, 1) === Math.PI / 4, 'first quadrant');
      check(Math.atan2(1, -1) === 3 * Math.PI / 4, 'second quadrant');
      check(Math.atan2(-1, -1) === -3 * Math.PI / 4, 'third quadrant');
      check(Math.atan2(-1, 1) === -Math.PI / 4, 'fourth quadrant');
      check(Object.is(Math.atan2(+0, 1), +0) && Object.is(Math.atan2(-0, 1), -0), 'zero with positive x');
      check(Math.atan2(+0, -1) === Math.PI && Math.atan2(-0, -1) === -Math.PI, 'zero with negative x');
      check(Math.atan2(1, +0) === Math.PI / 2 && Math.atan2(-1, -0) === -Math.PI / 2, 'zero x');
      check(Math.atan2(Infinity, Infinity) === Math.PI / 4, 'positive infinities');
      check(Math.atan2(Infinity, -Infinity) === 3 * Math.PI / 4, 'opposite infinities');
      check(Math.atan2(-Infinity, -Infinity) === -3 * Math.PI / 4, 'negative y infinity');
      check(Object.is(Math.atan2(1, Infinity), +0) && Object.is(Math.atan2(-1, Infinity), -0), 'positive infinite x');
      check(Math.atan2(1, -Infinity) === Math.PI && Math.atan2(-1, -Infinity) === -Math.PI, 'negative infinite x');
      check(Number.isNaN(Math.atan2()) && Number.isNaN(Math.atan2(NaN, 1)), 'NaN arguments');
      var trace = '', y = {valueOf:function(){trace += 'y'; return NaN;}};
      var x = {valueOf:function(){trace += 'x'; return 1;}};
      check(Number.isNaN(Math.atan2(y, x)) && trace === 'yx', 'ordered conversion after NaN');
      trace = '';
      check(Math.atan2({valueOf:function(){trace += 'y'; return 1;}}, {valueOf:function(){trace += 'x'; return 1;}},
        {valueOf:function(){throw new Error('extra argument converted');}}) === Math.PI / 4 && trace === 'yx', 'extra args ignored');
      try { Math.atan2(Symbol(), 1); throw new Error('expected Symbol TypeError'); }
      catch (error) { check(error instanceof TypeError, 'Symbol conversion'); }
      try { Math.atan2(1, 1n); throw new Error('expected BigInt TypeError'); }
      catch (error) { check(error instanceof TypeError, 'BigInt conversion'); }
      check(Math.atan2.name === 'atan2' && Math.atan2.length === 2, 'function metadata');
      var desc = Object.getOwnPropertyDescriptor(Math, 'atan2');
      check(desc.value === Math.atan2 && desc.writable && !desc.enumerable && desc.configurable, 'property descriptor');
      check(!Object.prototype.hasOwnProperty.call(Math.atan2, 'prototype'), 'no prototype');
      try { new Math.atan2(1, 1); throw new Error('expected constructor rejection'); }
      catch (error) { check(error instanceof TypeError, 'constructor rejection'); }
      print('Math.atan2 ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Math.atan2 ok\n"
    );
}
