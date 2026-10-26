use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn string_search_predicates_preserve_coercion_order_and_utf16() {
    let source = r#"
      var checkNumber = 0;
      function check(value) { checkNumber++; if (!value) throw new Error('string search check ' + checkNumber); }
      check('abcabc'.includes('bc') && 'abcabc'.includes('bc', 3));
      check('abc'.includes('b') && !'abcabc'.includes('ax'));
      check(!'abc'.includes('a', 1) && 'abc'.includes('', Infinity));
      check('abc'.startsWith('b', 1.9) && !'abc'.startsWith('b', -1));
      check('abc'.startsWith('', Infinity) && !'abc'.startsWith('a', Infinity));
      check('abc'.endsWith('bc') && 'abc'.endsWith('ab', 2.9));
      check('abc'.endsWith('', -Infinity) && !'abc'.endsWith('a', -Infinity));
      check('abc'.endsWith('bc', undefined) && !'abc'.endsWith('bc', null));
      check('\ud83d\ude00x'.includes('\ude00', 1));
      check('\ud83d\ude00x'.startsWith('\ud83d') && '\ud83d\ude00x'.endsWith('\ude00', 2));
      var large = '', i = 0;
      while (i++ < 256) large += 'abcdefghijklmnop';
      check(large.startsWith('abc') && large.endsWith('nop') && large.includes('pabc', 1000));
      var names = ['includes', 'startsWith', 'endsWith'], n = 0;
      while (n < names.length) {
        var method = String.prototype[names[n]], trace = '', hits = 0;
        check(method.name === names[n] && method.length === 1);
        var desc = Object.getOwnPropertyDescriptor(String.prototype, names[n]);
        check(desc.value === method && desc.writable && !desc.enumerable && desc.configurable);
        var text = { toString: function() { trace += 't'; return 'abc'; } };
        var search = { toString: function() { trace += 's'; return ''; } };
        Object.defineProperty(search, Symbol.match, { get: function() { hits++; trace += 'm'; return false; } });
        var position = { valueOf: function() { trace += 'p'; return 0; } };
        check(method.call(text, search, position) && trace === 'tmsp' && hits === 1);
        var marker = {}, threw = false, blocked = { toString: function() { throw new Error('unexpected conversion'); } };
        blocked[Symbol.match] = true;
        try { method.call('abc', blocked, position); } catch(e) { threw = e instanceof TypeError; } check(threw);
        Object.defineProperty(blocked, Symbol.match, { get: function() { throw marker; } });
        threw = false; try { method.call('abc', blocked); } catch(e) { threw = e === marker; } check(threw);
        threw = false; try { method.call(null, 'a'); } catch(e) { threw = e instanceof TypeError; } check(threw);
        threw = false; try { method.call(Symbol(), blocked); } catch(e) { threw = e instanceof TypeError; } check(threw);
        threw = false; try { method.call('abc', Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
        threw = false; try { method.call('abc', '', Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
        threw = false; try { new method(); } catch(e) { threw = e instanceof TypeError; } check(threw);
        n++;
      }
      Object.defineProperty(String.prototype, Symbol.match, { configurable: true, get: function() { throw new Error('primitive matcher'); } });
      check('abc'.includes('b') && 'abc'.startsWith('a') && 'abc'.endsWith('c'));
      print('string search ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "string search ok\n"
    );
}
