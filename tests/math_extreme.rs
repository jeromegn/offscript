use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn min_max_coerce_all_arguments_and_preserve_signed_zero() {
    let source = r#"
      var step = 0; function check(value) { step++; if (!value) throw new Error('Math min/max ' + step + ' ' + Math.max.name + ' ' + Math.max.length + ' ' + Math.min.name + ' ' + Math.min.length); }
      check(Math.max() === -Infinity && Math.min() === Infinity);
      check(Math.max(-Infinity, -3, 5, 2) === 5 && Math.min(Infinity, -3, 5, 2) === -3);
      check(Object.is(Math.max(-0, 0), 0) && Object.is(Math.max(0, -0), 0));
      check(Object.is(Math.min(-0, 0), -0) && Object.is(Math.min(0, -0), -0));
      check(Object.is(Math.max(-0, -0), -0) && Object.is(Math.min(0, 0), 0));
      var order = '', a = {valueOf:function(){order += 'a'; return NaN;}};
      var b = {valueOf:function(){order += 'b'; return 3;}};
      check(Number.isNaN(Math.max(a, b)) && order === 'ab');
      var marker = {}, c = {valueOf:function(){order += 'c'; throw marker;}};
      order = ''; try { Math.min(a, c); throw new Error('expected throw'); }
      catch (e) { check(e === marker && order === 'ac'); }
      check(Math.max.name === 'max' && Math.max.length === 2);
      check(Math.min.name === 'min' && Math.min.length === 2);
      try { new Math.max(); throw new Error('constructed'); }
      catch (e) { check(e instanceof TypeError); }
      print('Math min/max ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Math min/max ok\n");
}
