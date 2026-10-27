use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn ceil_preserves_negative_zero_and_numeric_conversion() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Math.ceil'); }
      check(Object.is(Math.ceil(-0), -0) && Object.is(Math.ceil(0), 0));
      check(Object.is(Math.ceil(-0.5), -0));
      check(Object.is(Math.ceil(-5e-324), -0) && Math.ceil(5e-324) === 1);
      check(Math.ceil(-1.5) === -1 && Math.ceil(1.5) === 2);
      check(Math.ceil(4503599627370496) === 4503599627370496);
      check(Math.ceil(Infinity) === Infinity && Math.ceil(-Infinity) === -Infinity);
      check(Number.isNaN(Math.ceil(NaN)) && Number.isNaN(Math.ceil()));
      var calls = 0, value = {valueOf: function() { calls++; return -0.25; }};
      check(Object.is(Math.ceil(value), -0) && calls === 1);
      try { Math.ceil(Symbol()); throw new Error('expected TypeError'); }
      catch (e) { check(e instanceof TypeError); }
      check(Math.ceil.name === 'ceil' && Math.ceil.length === 1);
      try { new Math.ceil(1); throw new Error('constructed'); }
      catch (e) { check(e instanceof TypeError); }
      print('Math ceil ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Math ceil ok\n");
}
