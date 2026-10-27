use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn abs_and_sign_preserve_number_coercion_and_signed_zero() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Math abs/sign'); }
      check(Object.is(Math.abs(-0), 0) && Object.is(Math.abs(0), 0));
      check(Object.is(Math.sign(-0), -0) && Object.is(Math.sign(0), 0));
      check(Number.isNaN(Math.abs(NaN)) && Number.isNaN(Math.sign(NaN)));
      check(Number.isNaN(Math.abs()) && Number.isNaN(Math.sign()));
      check(Math.abs(-Infinity) === Infinity && Math.sign(-Infinity) === -1);
      check(Math.abs('-2.5') === 2.5 && Math.sign('2.5') === 1);
      var calls = 0, value = {valueOf: function(){ calls++; return -3; }};
      check(Math.abs(value) === 3 && Math.sign(value) === -1 && calls === 2);
      try { Math.abs(Symbol()); throw new Error('expected TypeError'); }
      catch (e) { check(e instanceof TypeError); }
      check(Math.abs.name === 'abs' && Math.abs.length === 1);
      check(Math.sign.name === 'sign' && Math.sign.length === 1);
      try { new Math.sign(1); throw new Error('constructed'); }
      catch (e) { check(e instanceof TypeError); }
      print('Math abs/sign ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Math abs/sign ok\n");
}
