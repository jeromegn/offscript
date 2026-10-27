use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn from_char_code_wraps_each_number_and_exposes_builtin_metadata() {
    let source = r#"
      var n = 0;
      function check(v) { n++; if (!v) throw new Error('fromCharCode check ' + n); }
      check(String.fromCharCode() === '');
      check(String.fromCharCode(65, 66, 67) === 'ABC');
      check(String.fromCharCode(65536, -1, 65537.9, -65537.9) === '\u0000\uffff\u0001\uffff');
      check(String.fromCharCode(NaN, Infinity, -Infinity, undefined, null) === '\u0000\u0000\u0000\u0000\u0000');
      check(String.fromCharCode(4294967297, -4294967297, 9007199254740991) === '\u0001\uffff\uffff');
      check(String.fromCharCode(18446744073709555712) === '\u1000');
      check(String.fromCharCode(1e100) === '\u0000');
      check(String.fromCharCode(0xd800, 0xdc00, 0xdfff) === '\ud800\udc00\udfff');
      var trace = '', a = {valueOf:function() { trace += 'a'; return 65; }}, b = {valueOf:function() { trace += 'b'; return 66; }};
      check(String.fromCharCode(a, b) === 'AB' && trace === 'ab');
      var marker = {}, bad = {valueOf:function() { trace += 'x'; throw marker; }}, threw = false;
      trace = ''; try { String.fromCharCode(a, bad, b); } catch(e) { threw = e === marker; } check(threw && trace === 'ax');
      threw = false; try { String.fromCharCode(Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      var fn = String.fromCharCode, desc = Object.getOwnPropertyDescriptor(String, 'fromCharCode');
      check(fn.name === 'fromCharCode' && fn.length === 1);
      check(desc.value === fn && desc.writable && !desc.enumerable && desc.configurable);
      threw = false; try { new fn(); } catch(e) { threw = e instanceof TypeError; } check(threw);
      print('fromCharCode ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "fromCharCode ok\n");
}
