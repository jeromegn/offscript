use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn from_code_point_converts_once_and_emits_utf16() {
    let source = r#"
      var count = 0;
      function check(v) { count++; if (!v) throw new Error('fromCodePoint check ' + count); }
      check(String.fromCodePoint() === '');
      check(String.fromCodePoint(65) === 'A' && String.fromCodePoint(0) === '\u0000');
      check(String.fromCodePoint(0x1f600) === '\ud83d\ude00');
      check(String.fromCodePoint(0x10ffff) === '\udbff\udfff');
      check(String.fromCodePoint(0xd800) === '\ud800' && String.fromCodePoint(0xdc00) === '\udc00');
      check(String.fromCodePoint(65, 0x1f600, 66, 0x10000) === 'A\ud83d\ude00B\ud800\udc00');
      check(String.fromCodePoint('65', null, true, -0) === 'A\u0000\u0001\u0000');
      var trace = '', first = {valueOf:function() { trace += 'a'; return 65; }}, second = {valueOf:function() { trace += 'b'; return 0x1f600; }};
      check(String.fromCodePoint(first, second) === 'A\ud83d\ude00' && trace === 'ab');
      var bad = {valueOf:function() { trace += 'x'; return 0.5; }}, after = {valueOf:function() { trace += 'z'; return 1; }}, threw = false;
      trace = ''; try { String.fromCodePoint(first, bad, after); } catch(e) { threw = e instanceof RangeError; } check(threw && trace === 'ax');
      var invalid = [-1, 0.5, 0x110000, NaN, Infinity, -Infinity, undefined];
      var i = 0; while (i < invalid.length) { threw = false; try { String.fromCodePoint(invalid[i]); } catch(e) { threw = e instanceof RangeError; } check(threw); i++; }
      threw = false; try { String.fromCodePoint(Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      var marker = {}, poison = {valueOf:function() { throw marker; }};
      threw = false; try { String.fromCodePoint(poison); } catch(e) { threw = e === marker; } check(threw);
      var fn = String.fromCodePoint, desc = Object.getOwnPropertyDescriptor(String, 'fromCodePoint');
      check(fn.name === 'fromCodePoint' && fn.length === 1);
      check(desc.value === fn && desc.writable && !desc.enumerable && desc.configurable);
      threw = false; try { new fn(); } catch(e) { threw = e instanceof TypeError; } check(threw);
      print('fromCodePoint ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "fromCodePoint ok\n");
}
