use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn slice_and_character_methods_obey_indexing_coercion_and_metadata() {
    let source = r#"
      var checks = 0;
      function check(v) { checks++; if (!v) throw new Error('slice and chars ' + checks); }
      check('abcdef'.slice(1, 4) === 'bcd');
      check('abcdef'.slice(4, 1) === '' && 'abcdef'.slice(-4, -1) === 'cde');
      check('abcdef'.slice(-Infinity, Infinity) === 'abcdef');
      check('abcdef'.slice(Infinity, -Infinity) === '');
      check('abcdef'.slice(NaN, 2.9) === 'ab' && 'abcdef'.slice(-2.9) === 'ef');
      check('abcdef'.slice(2, undefined) === 'cdef' && 'abcdef'.slice(2, null) === '');
      check('abc'.charAt() === 'a' && 'abc'.charCodeAt() === 97);
      check('abc'.charAt(-1) === '' && 'abc'.charAt(Infinity) === '');
      check(Number.isNaN('abc'.charCodeAt(-1)) && Number.isNaN(''.charCodeAt()));
      check('\ud83d\ude00x'.slice(1, 2) === '\ude00');
      check('\ud83d\ude00x'.charAt(0) === '\ud83d' && '\ud83d\ude00x'.charCodeAt(1) === 56832);
      check('\ud83dx'.charCodeAt(0) === 55357 && '\ude00'.charAt(0) === '\ude00');
      var trace = '', text = { toString: function() { trace += 't'; return 'abcdef'; } };
      var start = { valueOf: function() { trace += 's'; return 5; } };
      var end = { valueOf: function() { trace += 'e'; return 2; } };
      check(String.prototype.slice.call(text, start, end) === '' && trace === 'tse');
      trace = ''; check(String.prototype.charAt.call(text, end) === 'c' && trace === 'te');
      trace = ''; check(String.prototype.charCodeAt.call(text, end) === 99 && trace === 'te');
      var marker = {}, poison = { valueOf: function() { throw marker; } }, threw = false;
      try { String.prototype.slice.call(text, Infinity, poison); } catch(e) { threw = e === marker; } check(threw);
      threw = false; try { String.prototype.charAt.call(null, poison); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { String.prototype.charCodeAt.call('a', Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      var big = '', i = 0; while (i++ < 256) big += 'abcdefghijklmnop';
      check(big.slice(512, 3072).length === 2560 && big.slice(0) === big && big.charAt(4095) === 'p');
      var names = ['slice', 'charAt', 'charCodeAt'], lengths = [2, 1, 1]; i = 0;
      while (i < names.length) {
        var method = String.prototype[names[i]], desc = Object.getOwnPropertyDescriptor(String.prototype, names[i]);
        check(method.name === names[i] && method.length === lengths[i]);
        check(desc.value === method && desc.writable && !desc.enumerable && desc.configurable);
        threw = false; try { new method(); } catch(e) { threw = e instanceof TypeError; } check(threw);
        i++;
      }
      print('slice and chars ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "slice and chars ok\n");
}
