use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn cbrt_matches_ecmascript_coercion_and_metadata() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Math.cbrt'); }
      check(Math.cbrt(8) === 2 && Math.cbrt(-8) === -2);
      check(Math.cbrt(0) === 0 && Object.is(Math.cbrt(-0), -0));
      check(Math.cbrt(Infinity) === Infinity && Math.cbrt(-Infinity) === -Infinity);
      check(Number.isNaN(Math.cbrt(NaN)) && Number.isNaN(Math.cbrt()));
      check(Math.cbrt(null) === 0 && Math.cbrt('27') === 3);
      var calls = 0;
      check(Math.cbrt({valueOf:function(){ calls++; return -125; }}) === -5 && calls === 1);
      try { Math.cbrt(Symbol()); throw new Error('expected TypeError'); }
      catch (error) { check(error instanceof TypeError); }
      try { Math.cbrt(1n); throw new Error('expected BigInt TypeError'); }
      catch (error) { check(error instanceof TypeError); }
      check(Math.cbrt.name === 'cbrt' && Math.cbrt.length === 1);
      check(!Object.prototype.hasOwnProperty.call(Math.cbrt, 'prototype'));
      try { new Math.cbrt(); throw new Error('expected constructor rejection'); }
      catch (error) { check(error instanceof TypeError); }
      print('math cbrt ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "math cbrt ok\n"
    );
}
