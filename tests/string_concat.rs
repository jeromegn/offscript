use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn concat_converts_once_in_order_and_copies_utf16() {
    let source = r#"
      var n = 0;
      function check(v) { n++; if (!v) throw new Error('concat check ' + n); }
      check('abc'.concat() === 'abc' && 'abc'.concat('') === 'abc');
      check(''.concat('x') === 'x' && ''.concat('', 'x', '') === 'x');
      check('a'.concat('b', 'c') === 'abc');
      check('a'.concat(undefined, null, true, 12) === 'aundefinednulltrue12');
      check('\ud800'.concat('x', '\udc00') === '\ud800x\udc00');
      check('x'.concat('\ud83d', '\ude00') === 'x\ud83d\ude00');
      var big = '', i = 0; while (i++ < 256) big += 'abcdefghijklmnop';
      check(big.concat(big).length === 8192 && big.concat('z').charAt(4096) === 'z');
      var trace = '', receiver = {toString:function() { trace += 'r'; return 'R'; }};
      var a = {toString:function() { trace += 'a'; return ''; }};
      var b = {toString:function() { trace += 'b'; return 'B'; }};
      var c = {toString:function() { trace += 'c'; return 'C'; }};
      check(String.prototype.concat.call(receiver, a, b, c) === 'RBC' && trace === 'rabc');
      var marker = {}, bad = {toString:function() { trace += 'x'; throw marker; }};
      trace = ''; var threw = false;
      try { String.prototype.concat.call(receiver, a, bad, c); } catch(e) { threw = e === marker; }
      check(threw && trace === 'rax');
      threw = false; try { String.prototype.concat.call(null, b); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { 'a'.concat(Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      var fn = String.prototype.concat, desc = Object.getOwnPropertyDescriptor(String.prototype, 'concat');
      check(fn.name === 'concat' && fn.length === 1);
      check(desc.value === fn && desc.writable && !desc.enumerable && desc.configurable);
      threw = false; try { new fn(); } catch(e) { threw = e instanceof TypeError; } check(threw);
      print('concat ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "concat ok\n");
}
