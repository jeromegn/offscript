use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn repeat_and_padding_preserve_coercion_order_utf16_and_bounds() {
    let source = r#"
      var checks = 0;
      function check(v) { checks++; if (!v) throw new Error('string padding check ' + checks); }
      check('abc'.repeat(2.9) === 'abcabc');
      check('abc'.repeat(-0.5) === '' && 'abc'.repeat(NaN) === '');
      check('abc'.repeat() === '' && 'abc'.repeat(1) === 'abc');
      check(''.repeat(9007199254740991) === '');
      var threw = false;
      try { ''.repeat(Infinity); } catch (e) { threw = e instanceof RangeError; } check(threw);
      threw = false; try { 'x'.repeat(-1); } catch (e) { threw = e instanceof RangeError; } check(threw);
      threw = false; try { 'x'.repeat(2147483648); } catch (e) { threw = e instanceof RangeError; } check(threw);
      threw = false; try { 'ab'.repeat(1073741824); } catch (e) { threw = e instanceof RangeError; } check(threw);
      check('a'.padStart(5, 'bc') === 'bcbca');
      check('a'.padEnd(5, 'bc') === 'abcbc');
      check('a'.padStart(4) === '   a' && 'a'.padEnd(4, undefined) === 'a   ');
      var ignoredFill = { toString: function() { throw new Error('ignored fill'); } };
      check('abc'.padStart() === 'abc' && 'abc'.padEnd(undefined, ignoredFill) === 'abc');
      check('a'.padStart(3, null) === 'nua' && 'a'.padEnd(3, null) === 'anu');
      check('abc'.padStart(Infinity, '') === 'abc' && 'abc'.padEnd(Infinity, '') === 'abc');
      check('a'.padEnd(2, '\ud83d\ude00') === 'a\ud83d');
      check('a'.padStart(2, '\ud83d\ude00') === '\ud83da');
      var big = 'ab'.repeat(2048);
      check(big.length === 4096 && big.startsWith('abab') && big.endsWith('abab'));
      var one = 'z'.repeat(4096);
      check(one.length === 4096 && one.startsWith('zzzz') && 'x'.padStart(4096, 'z').startsWith('zzzz'));
      check('x'.padStart(4096, 'ab').length === 4096 && 'x'.padEnd(4096, 'ab').endsWith('ba'));
      var trace = '', receiver = { toString: function() { trace += 's'; return 'abc'; } };
      var count = { valueOf: function() { trace += 'n'; return 2; } };
      check(String.prototype.repeat.call(receiver, count) === 'abcabc' && trace === 'sn');
      var fill = { toString: function() { trace += 'f'; return 'xy'; } };
      trace = ''; count.valueOf = function() { trace += 'n'; return 5; };
      check(String.prototype.padStart.call(receiver, count, fill) === 'xyabc' && trace === 'snf');
      trace = ''; count.valueOf = function() { trace += 'n'; return 3; };
      check(String.prototype.padEnd.call(receiver, count, fill) === 'abc' && trace === 'sn');
      threw = false; try { 'x'.padStart(2147483648, 'a'); } catch(e) { threw = e instanceof RangeError; } check(threw);
      threw = false; try { 'x'.padStart(2147483648, Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      check('x'.padStart(2147483648, '') === 'x');
      var marker = {}, calls = 0, poison = { valueOf: function() { calls++; throw marker; } };
      threw = false; try { String.prototype.repeat.call(Symbol(), poison); } catch(e) { threw = e instanceof TypeError; } check(threw && calls === 0);
      threw = false; try { String.prototype.padEnd.call('x', poison); } catch(e) { threw = e === marker; } check(threw && calls === 1);
      var names = ['repeat', 'padStart', 'padEnd'], i = 0;
      while (i < names.length) {
        var method = String.prototype[names[i]], desc = Object.getOwnPropertyDescriptor(String.prototype, names[i]);
        check(method.name === names[i] && method.length === 1);
        check(desc.value === method && desc.writable && !desc.enumerable && desc.configurable);
        threw = false; try { new method(); } catch(e) { threw = e instanceof TypeError; } check(threw);
        i++;
      }
      print('string padding ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "string padding ok\n"
    );
}
