use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn math_log2_handles_edges_coercion_and_builtin_metadata() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Math.log2'); }
      check(Math.log2(1) === 0 && Math.log2(2) === 1);
      check(Math.log2(4) === 2 && Math.log2(8) === 3);
      check(Math.log2(-0) === -Infinity && Math.log2(+0) === -Infinity);
      check(Math.log2(null) === -Infinity && Math.log2(undefined) !== Math.log2(undefined));
      check(Math.log2(-0.9) !== Math.log2(-0.9));
      check(Math.log2(-10) !== Math.log2(-10) && Math.log2(-Infinity) !== Math.log2(-Infinity));
      check(Math.log2(NaN) !== Math.log2(NaN));
      check(Math.log2(Infinity) === Infinity && Math.log2('8') === 3);
      check(Math.log2() !== Math.log2());
      var calls = 0, value = {valueOf:function(){calls++; return 4;}};
      check(Math.log2(value, {valueOf:function(){throw new Error('extra argument converted');}}) === 2 && calls === 1);
      try { Math.log2(Symbol()); throw new Error('expected TypeError'); }
      catch(e) { check(e instanceof TypeError); }
      try { Math.log2(1n); throw new Error('expected BigInt TypeError'); }
      catch(e) { check(e instanceof TypeError); }
      var sentinel = {}, caught = false;
      try { Math.log2({valueOf:function(){throw sentinel;}}); } catch(e) { caught = e === sentinel; }
      check(caught);
      check(Math.log2.name === 'log2' && Math.log2.length === 1);
      var desc = Object.getOwnPropertyDescriptor(Math, 'log2');
      check(desc.value === Math.log2 && desc.writable && !desc.enumerable && desc.configurable);
      check(!Object.prototype.hasOwnProperty.call(Math.log2, 'prototype'));
      try { new Math.log2(); throw new Error('constructed'); }
      catch(e) { check(e instanceof TypeError); }
      print('Math log2 ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Math log2 ok\n"
    );
}
