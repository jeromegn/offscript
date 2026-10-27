use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn string_indexed_methods_preserve_order_utf16_and_bounds() {
    let source = r#"
      var checks = 0;
      function check(v) { checks++; if (!v) throw new Error('indexed string check ' + checks); }
      check('abcdef'.substring(4, 1) === 'bcd');
      check('abcdef'.substring(-Infinity, Infinity) === 'abcdef');
      check('abcdef'.substring(Infinity, -Infinity) === 'abcdef');
      check('abcdef'.substring(NaN, 2.9) === 'ab');
      check('abcdef'.substring(2, undefined) === 'cdef');
      check('abcdef'.substring(0, null) === '' && 'abcdef'.substring(2, 2) === '');
      check('abc'.at() === 'a' && 'abc'.at(-1) === 'c' && 'abc'.at(-1.9) === 'c');
      check('abc'.at(-4) === undefined && 'abc'.at(Infinity) === undefined && 'abc'.at(-Infinity) === undefined);
      check('\ud83d\ude00x'.at(0) === '\ud83d' && '\ud83d\ude00x'.at(1) === '\ude00');
      check('\ud83d\ude00x'.substring(1, 2) === '\ude00');
      check('\ud83d\ude00x'.codePointAt(0) === 128512 && '\ud83d\ude00x'.codePointAt(1) === 56832);
      check('\ud83dx'.codePointAt(0) === 55357 && '\ude00'.codePointAt(0) === 56832);
      check(''.codePointAt() === undefined && 'a'.codePointAt(-1) === undefined && 'a'.codePointAt(Infinity) === undefined);
      var big = '', i = 0; while (i++ < 256) big += 'abcdefghijklmnop';
      check(big.substring(512, 3072).length === 2560 && big.substring(0) === big && big.at(-1) === 'p');
      var trace = '', text = { toString: function() { trace += 't'; return 'abcdef'; } };
      var start = { valueOf: function() { trace += 's'; return 1; } };
      var end = { valueOf: function() { trace += 'e'; return 4; } };
      check(String.prototype.substring.call(text, start, end) === 'bcd' && trace === 'tse');
      trace = ''; check(String.prototype.at.call(text, start) === 'b' && trace === 'ts');
      trace = ''; check(String.prototype.codePointAt.call(text, start) === 98 && trace === 'ts');
      var marker = {}, poison = { valueOf: function() { throw marker; } }, threw = false;
      try { String.prototype.substring.call(text, 0, poison); } catch(e) { threw = e === marker; } check(threw);
      threw = false; try { String.prototype.at.call(null, 0); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { String.prototype.at.call('a', Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { String.prototype.codePointAt.call(Symbol(), 0); } catch(e) { threw = e instanceof TypeError; } check(threw);
      var names = ['substring', 'at', 'codePointAt'], lengths = [2, 1, 1]; i = 0;
      while (i < names.length) {
        var method = String.prototype[names[i]], desc = Object.getOwnPropertyDescriptor(String.prototype, names[i]);
        check(method.name === names[i] && method.length === lengths[i]);
        check(desc.value === method && desc.writable && !desc.enumerable && desc.configurable);
        threw = false; try { new method(); } catch(e) { threw = e instanceof TypeError; } check(threw);
        i++;
      }
      print('indexed strings ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "indexed strings ok\n"
    );
}
