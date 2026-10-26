use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn same_value_distinguishes_zero_and_compares_values_without_coercion() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Object.is'); }
      check(Object.is(NaN, NaN) && !Object.is(0, -0));
      check(Object.is(-0, -0) && Object.is(0, 0));
      check(Object.is(undefined, undefined) && Object.is(null, null));
      check(!Object.is(null, undefined) && !Object.is(1, '1'));
      check(Object.is(12345678901234567890n, 12345678901234567890n));
      check(Object.is('abc', 'a' + 'bc'));
      var object = {}, other = {}, symbol = Symbol('s');
      object[Symbol.toPrimitive] = function() { throw new Error('coercion'); };
      check(Object.is(object, object) && !Object.is(object, other));
      check(Object.is(symbol, symbol) && !Object.is(symbol, Symbol('s')));
      check(Object.is.length === 2 && Object.is.name === 'is');
      try { new Object.is(0, 0); throw new Error('constructed'); }
      catch (e) { check(e instanceof TypeError); }
      print('Object.is ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Object.is ok\n");
}
