use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn sqrt_obeys_numeric_conversion_and_preserves_negative_zero() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Math.sqrt'); }
      check(Math.sqrt(4) === 2 && Math.sqrt('9') === 3);
      check(Object.is(Math.sqrt(-0), -0) && Object.is(Math.sqrt(0), 0));
      check(Number.isNaN(Math.sqrt(-1)) && Number.isNaN(Math.sqrt(NaN)));
      check(Number.isNaN(Math.sqrt()) && Math.sqrt(Infinity) === Infinity);
      var calls=0, value={valueOf:function(){calls++; return 16;}};
      check(Math.sqrt(value) === 4 && calls === 1);
      try { Math.sqrt(Symbol()); throw new Error('expected TypeError'); }
      catch (e) { check(e instanceof TypeError); }
      check(Math.sqrt.name === 'sqrt' && Math.sqrt.length === 1);
      var desc=Object.getOwnPropertyDescriptor(Math, 'sqrt');
      check(desc.writable && !desc.enumerable && desc.configurable);
      try { new Math.sqrt(1); throw new Error('constructed'); }
      catch (e) { check(e instanceof TypeError); }
      print('Math sqrt ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert!(artifact.wat.contains("f64.sqrt"));
    assert!(!artifact.wat.contains("(import \"ferroscript:js\" \"sqrt\""));
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Math sqrt ok\n");
}
