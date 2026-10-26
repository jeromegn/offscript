use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn trim_family_preserves_coercion_whitespace_aliases_and_metadata() {
    let source = r#"
      var checkNumber = 0;
      function check(value) { checkNumber++; if (!value) throw new Error('trim check ' + checkNumber); }
      var whitespace = '\u0009\u000a\u000b\u000c\u000d\u0020\u00a0\u1680' +
          '\u2000\u2001\u2002\u2003\u2004\u2005\u2006\u2007\u2008\u2009\u200a' +
          '\u2028\u2029\u202f\u205f\u3000\ufeff';
      check((whitespace + 'x' + whitespace).trim() === 'x');
      check((whitespace + 'x' + whitespace).trimStart() === 'x' + whitespace);
      check((whitespace + 'x' + whitespace).trimEnd() === whitespace + 'x');
      check(' \u180e '.trim() === '\u180e');
      check(' \u0085 '.trim() === '\u0085');
      check('  \ud800a\udc00  '.trim() === '\ud800a\udc00');
      check('abc'.trim() === 'abc' && ''.trim() === '' && ' \t '.trim() === '');
      var large = '', i = 0;
      while (i++ < 128) large += 'abcdefghijklmnop';
      check(large.trim() === large && ('  ' + large + '  ').trim() === large);
      check(String.prototype.trimLeft === String.prototype.trimStart);
      check(String.prototype.trimRight === String.prototype.trimEnd);
      check(String.prototype.trim.name === 'trim' && String.prototype.trim.length === 0);
      check(String.prototype.trimStart.name === 'trimStart' && String.prototype.trimEnd.name === 'trimEnd');
      var desc = Object.getOwnPropertyDescriptor(String.prototype, 'trimLeft');
      check(desc.value === String.prototype.trimStart && desc.writable && !desc.enumerable && desc.configurable);
      var calls = 0, obj = { toString: function() { calls++; return ' x '; }, valueOf: function() { throw new Error('valueOf'); } };
      check(String.prototype.trim.call(obj) === 'x' && calls === 1);
      var marker = {}, threw = false;
      obj.toString = function() { throw marker; };
      try { String.prototype.trimStart.call(obj); } catch (e) { threw = e === marker; }
      check(threw);
      threw = false; try { String.prototype.trim.call(null); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { String.prototype.trim.call(Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { new String.prototype.trim(); } catch(e) { threw = e instanceof TypeError; } check(threw);
      check(String.prototype.trim.call(123) === '123' && String.prototype.trimEnd.call(false) === 'false');
      print('trim ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "trim ok\n"
    );
}
