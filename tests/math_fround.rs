use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn fround_uses_single_precision_with_signed_zero_and_ordered_coercion() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Math.fround'); }
      check(Math.fround(1.5) === 1.5);
      check(Math.fround(1.0000000596046448) === 1);
      check(Math.fround(1.0000001192092896) === 1.0000001192092896);
      check(Object.is(Math.fround(-0), -0) && Object.is(Math.fround(-1e-50), -0));
      check(Math.fround(1e40) === Infinity && Math.fround(-1e40) === -Infinity);
      check(Number.isNaN(Math.fround(NaN)) && Number.isNaN(Math.fround()));
      var calls = 0, value = {valueOf:function(){calls++; return 1.5;}};
      check(Math.fround(value) === 1.5 && calls === 1);
      try { Math.fround(Symbol()); throw new Error('expected TypeError'); }
      catch (e) { check(e instanceof TypeError); }
      check(Math.fround.name === 'fround' && Math.fround.length === 1);
      try { new Math.fround(1); throw new Error('constructed'); }
      catch (e) { check(e instanceof TypeError); }
      print('Math fround ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Math fround ok\n");
}
