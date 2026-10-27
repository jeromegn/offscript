use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn index_of_coerces_in_order_and_searches_utf16() {
    let source = r#"
      var n = 0;
      function check(v) { n++; if (!v) throw new Error('indexOf check ' + n); }
      check('ababa'.indexOf('ba') === 1 && 'ababa'.indexOf('ba', 2) === 3);
      check('ababa'.indexOf('ba', Infinity) === -1 && 'ababa'.indexOf('ba', NaN) === 1);
      check('ababa'.indexOf('ba', undefined) === 1 && 'ababa'.indexOf('ab', -Infinity) === 0);
      check('ababa'.indexOf('ab', -2) === 0 && 'ababa'.indexOf('ba', 2.9) === 3);
      check('abc'.indexOf('', 2) === 2 && 'abc'.indexOf('', NaN) === 0);
      check('abc'.indexOf('', Infinity) === 3 && ''.indexOf('') === 0);
      check('abc'.indexOf('abcd') === -1 && 'undefinedxundefined'.indexOf() === 0);
      check('x\ud83d\ude00x\ud83d\ude00'.indexOf('\ud83d\ude00', 2) === 4);
      check('x\ud83d\ude00'.indexOf('\ude00') === 2 && '\ud800x\ud800'.indexOf('\ud800', 1) === 2);
      var big = '', i = 0; while (i++ < 256) big += 'abcdefghijklmnop';
      check(big.indexOf('abc', 1) === 16 && big.indexOf('xyz') === -1);
      var trace = '', receiver = {toString:function() { trace += 'r'; return 'abcabc'; }};
      var search = {toString:function() { trace += 's'; return 'bc'; }};
      var position = {valueOf:function() { trace += 'p'; return 2; }};
      check(String.prototype.indexOf.call(receiver, search, position) === 4 && trace === 'rsp');
      var marker = {}, bad = {toString:function() { trace += 'x'; throw marker; }};
      trace = ''; var threw = false;
      try { String.prototype.indexOf.call(receiver, bad, position); } catch(e) { threw = e === marker; }
      check(threw && trace === 'rx');
      threw = false; try { String.prototype.indexOf.call(null, search, position); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { 'a'.indexOf(Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { 'a'.indexOf('', Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      var fn = String.prototype.indexOf, desc = Object.getOwnPropertyDescriptor(String.prototype, 'indexOf');
      check(fn.name === 'indexOf' && fn.length === 1);
      check(desc.value === fn && desc.writable && !desc.enumerable && desc.configurable);
      threw = false; try { new fn(); } catch(e) { threw = e instanceof TypeError; } check(threw);
      print('indexOf ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "indexOf ok\n");
}
