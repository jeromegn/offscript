use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn math_log10_handles_edges_coercion_and_builtin_metadata() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Math.log10'); }
      check(Math.log10(1) === 0 && Math.log10(10) === 1);
      check(Math.log10(100) === 2 && Math.log10(1000) === 3);
      check(Math.log10(-0) === -Infinity && Math.log10(+0) === -Infinity);
      check(Math.log10(null) === -Infinity && Math.log10(undefined) !== Math.log10(undefined));
      check(Math.log10(-1) !== Math.log10(-1) && Math.log10(-Infinity) !== Math.log10(-Infinity));
      check(Math.log10(NaN) !== Math.log10(NaN));
      check(Math.log10(Infinity) === Infinity && Math.log10('100') === 2);
      check(Math.log10() !== Math.log10());
      var calls = 0, value = {valueOf:function(){calls++; return 100;} };
      check(Math.log10(value, {valueOf:function(){throw new Error('extra argument converted');}}) === 2 && calls === 1);
      try { Math.log10(Symbol()); throw new Error('expected TypeError'); }
      catch(e) { check(e instanceof TypeError); }
      try { Math.log10(1n); throw new Error('expected BigInt TypeError'); }
      catch(e) { check(e instanceof TypeError); }
      var sentinel = {}, caught = false;
      try { Math.log10({valueOf:function(){throw sentinel;}}); } catch(e) { caught = e === sentinel; }
      check(caught);
      check(Math.log10.name === 'log10' && Math.log10.length === 1);
      var desc = Object.getOwnPropertyDescriptor(Math, 'log10');
      check(desc.value === Math.log10 && desc.writable && !desc.enumerable && desc.configurable);
      check(!Object.prototype.hasOwnProperty.call(Math.log10, 'prototype'));
      try { new Math.log10(); throw new Error('constructed'); }
      catch(e) { check(e instanceof TypeError); }
      print('Math log10 ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Math log10 ok\n"
    );
}
