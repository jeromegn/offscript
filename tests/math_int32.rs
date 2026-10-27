use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn integer_math_coerces_in_order_and_wraps_to_32_bits() {
    let source = r#"
      function check(value) { if (!value) throw new Error('Math int32'); }
      check(Math.imul(0xffffffff, 5) === -5);
      check(Math.imul(0x7fffffff, 2) === -2 && Math.imul(0x80000000, 2) === 0);
      check(Math.imul(4294967297, -3) === -3 && Math.imul(Infinity, 3) === 0);
      check(Math.imul() === 0 && Math.clz32() === 32);
      check(Math.clz32(0) === 32 && Math.clz32(1) === 31 && Math.clz32(2) === 30);
      check(Math.clz32(65535) === 16 && Math.clz32(65536) === 15);
      check(Math.clz32(0x7fffffff) === 1 && Math.clz32(0x80000000) === 0 && Math.clz32(-1) === 0);
      var order = '', left = {valueOf:function(){ order += 'a'; return 3; }};
      var right = {valueOf:function(){ order += 'b'; return 5; }};
      check(Math.imul(left, right) === 15 && order === 'ab');
      order = ''; var marker = {}, fail = {valueOf:function(){ order += 'x'; throw marker; }};
      try { Math.imul(fail, right); throw new Error('expected throw'); }
      catch (e) { check(e === marker && order === 'x'); }
      try { Math.clz32(1n); throw new Error('expected TypeError'); }
      catch (e) { check(e instanceof TypeError); }
      check(Math.imul.name === 'imul' && Math.imul.length === 2);
      check(Math.clz32.name === 'clz32' && Math.clz32.length === 1);
      try { new Math.imul(1, 2); throw new Error('constructed'); }
      catch (e) { check(e instanceof TypeError); }
      print('Math int32 ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "Math int32 ok\n");
}
