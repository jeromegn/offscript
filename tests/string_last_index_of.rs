use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn last_index_of_preserves_conversion_order_and_utf16() {
    let source = r#"
      var n = 0;
      function check(v) { n++; if (!v) throw new Error('lastIndexOf check ' + n); }
      check('ababa'.lastIndexOf('ba') === 3 && 'ababa'.lastIndexOf('ba', 2) === 1);
      check('ababa'.lastIndexOf('ba', Infinity) === 3 && 'ababa'.lastIndexOf('ba', NaN) === 3);
      check('ababa'.lastIndexOf('ba', undefined) === 3 && 'ababa'.lastIndexOf('ba', -Infinity) === -1);
      check('ababa'.lastIndexOf('ab', -2) === 0 && 'ababa'.lastIndexOf('ba', 2.9) === 1);
      check('abc'.lastIndexOf('', 2) === 2 && 'abc'.lastIndexOf('', NaN) === 3);
      check('abc'.lastIndexOf('', -Infinity) === 0 && ''.lastIndexOf('') === 0);
      check('abc'.lastIndexOf('abcd') === -1 && 'undefinedxundefined'.lastIndexOf() === 10);
      check('x\ud83d\ude00x\ud83d\ude00'.lastIndexOf('\ud83d\ude00') === 4);
      check('x\ud83d\ude00'.lastIndexOf('\ude00') === 2 && '\ud800x\ud800'.lastIndexOf('\ud800') === 2);
      var big = '', i = 0; while (i++ < 256) big += 'abcdefghijklmnop';
      check(big.lastIndexOf('abc') === 4080 && big.lastIndexOf('xyz') === -1);
      var trace = '', receiver = {toString:function() { trace += 'r'; return 'abcabc'; }};
      var search = {toString:function() { trace += 's'; return 'bc'; }};
      var position = {valueOf:function() { trace += 'p'; return 3; }};
      check(String.prototype.lastIndexOf.call(receiver, search, position) === 1 && trace === 'rsp');
      var marker = {}, bad = {toString:function() { trace += 'x'; throw marker; }};
      trace = ''; var threw = false;
      try { String.prototype.lastIndexOf.call(receiver, bad, position); } catch(e) { threw = e === marker; }
      check(threw && trace === 'rx');
      threw = false; try { String.prototype.lastIndexOf.call(null, search, position); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { 'a'.lastIndexOf(Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { 'a'.lastIndexOf('', Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      var fn = String.prototype.lastIndexOf, desc = Object.getOwnPropertyDescriptor(String.prototype, 'lastIndexOf');
      check(fn.name === 'lastIndexOf' && fn.length === 1);
      check(desc.value === fn && desc.writable && !desc.enumerable && desc.configurable);
      threw = false; try { new fn(); } catch(e) { threw = e instanceof TypeError; } check(threw);
      print('lastIndexOf ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "lastIndexOf ok\n");
}
