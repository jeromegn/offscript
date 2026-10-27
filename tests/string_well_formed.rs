use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn well_formed_methods_handle_utf16_coercion_and_metadata() {
    let source = r#"
      var count = 0;
      function check(x) { count++; if (!x) throw new Error('well formed check ' + count); }
      check(''.isWellFormed() && ''.toWellFormed() === '');
      check('abc\ud83d\ude00z'.isWellFormed() && 'abc\ud83d\ude00z'.toWellFormed() === 'abc\ud83d\ude00z');
      check(!'\ud800'.isWellFormed() && '\ud800'.toWellFormed() === '\ufffd');
      check(!'\udfff'.isWellFormed() && '\udfff'.toWellFormed() === '\ufffd');
      check('\ud800\ud800\udc00'.toWellFormed() === '\ufffd\ud800\udc00');
      check('\udc00\ud800\udc00\udc00'.toWellFormed() === '\ufffd\ud800\udc00\ufffd');
      check('\ud800x\udc00'.toWellFormed() === '\ufffdx\ufffd');
      var text = '', i = 0; while (i++ < 256) text += 'abcdefghijklmnop';
      check(text.isWellFormed() && text.toWellFormed() === text);
      text += '\ud800'; check(!text.isWellFormed() && text.toWellFormed() === text.slice(0, -1) + '\ufffd');
      var trace = '', receiver = {toString: function() { trace += 't'; return '\ud800'; }};
      check(!String.prototype.isWellFormed.call(receiver) && trace === 't');
      trace = ''; check(String.prototype.toWellFormed.call(receiver) === '\ufffd' && trace === 't');
      var marker = {}, poison = {toString: function() { throw marker; }}, threw = false;
      try { String.prototype.isWellFormed.call(poison); } catch(e) { threw = e === marker; } check(threw);
      threw = false; try { String.prototype.toWellFormed.call(null); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { String.prototype.isWellFormed.call(Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      var names = ['isWellFormed', 'toWellFormed']; i = 0;
      while (i < names.length) {
        var method = String.prototype[names[i]], desc = Object.getOwnPropertyDescriptor(String.prototype, names[i]);
        check(method.name === names[i] && method.length === 0);
        check(desc.value === method && desc.writable && !desc.enumerable && desc.configurable);
        threw = false; try { new method(); } catch(e) { threw = e instanceof TypeError; } check(threw);
        i++;
      }
      print('well formed ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "well formed ok\n");
}
