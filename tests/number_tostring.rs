use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn number_receiver_radix_order_and_exact_safe_integer_formatting() {
    let source = r#"
      var checkNumber = 0;
      function check(value) { checkNumber++; if (!value) throw new Error('number toString check ' + checkNumber); }
      var format = Number.prototype.toString;
      check(format.name === 'toString' && format.length === 1);
      check(Number.prototype.toString() === '0' && Number.prototype.valueOf() === 0);
      check(format.call(5) === '5' && format.call(new Number(255), 16) === 'ff');
      check(format.call(-255, 16) === '-ff' && format.call(255, 2) === '11111111');
      check(format.call(123456789, 36) === '21i3v9');
      check(format.call(9007199254740991, 16) === '1fffffffffffff');
      check(format.call(-9007199254740991, 16) === '-1fffffffffffff');
      check(format.call(0, 2) === '0' && format.call(-0, 36) === '0');
      check(format.call(NaN, 8) === 'NaN' && format.call(Infinity, 2) === 'Infinity');
      check(format.call(-Infinity, 36) === '-Infinity');
      check(format.call(0.1) === '0.1' && format.call(1e21) === '1e+21');
      check(format.call(5e-324) === '5e-324');
      check(format.call(2.2250738585072014e-308) === '2.2250738585072014e-308');
      check(format.call(1e-7) === '1e-7' && format.call(1e-6) === '0.000001');
      check(format.call(1.7976931348623157e308) === '1.7976931348623157e+308');
      check(format.call(1000000000000000100) === '1000000000000000100');
      // Independent fixed reference outputs for 2^53-1 across every radix.
      var maximum = 9007199254740991, outputs = [
        '11111111111111111111111111111111111111111111111111111',
        '1121202011211211122211100012101111', '133333333333333333333333333',
        '33421042423033203202431', '224404414114114022451', '5350140446150306053',
        '377777777777777777', '47664754584305344', '9007199254740991',
        '2179a75830112627', '702273685b77a27', '2397b7325802695', 'b4c34aaccadc63',
        '4964cdca1dc7b1', '1fffffffffffff', 'f7ded8c9e1f8e', '7e2c925c889fd',
        '416210bi7ca49', '23jc3e8722c9b', '14f01e5ec7fda', 'f92hf53a8cc7',
        '9a9i7gmkbfj5', '5m1bec25hbd7', '3jb4ed3h3aeg', '2bko8jf78bb5',
        '1gk4mmhm95ad', '12bd1h7b56h3', 'lbpf6d7shia', 'f7iboftrod1',
        'aukoap6ali7', '7vvvvvvvvvv', '5t2d3e17rj7', '4cbreicjccv',
        '399uaj5f5vv', '2gosa7pa2gv'
      ], radixIndex = 0;
      while (radixIndex < outputs.length) {
        check(format.call(maximum, radixIndex + 2) === outputs[radixIndex]);
        radixIndex++;
      }
      check(Number.prototype.valueOf.call(new Number(42)) === 42);
      var converted = 0, base = { valueOf: function() { converted++; return 16.9; } };
      check(format.call(255, base) === 'ff' && converted === 1);
      check(format.call(255, new Number(16)) === 'ff');
      var marker = {}, poisoned = { valueOf: function() { throw marker; } }, threw = false;
      try { format.call({}, poisoned); } catch(e) { threw = e instanceof TypeError; }
      check(threw);
      threw = false; try { format.call(0, poisoned); } catch(e) { threw = e === marker; } check(threw);
      var invalid = [null, false, 1, 37, NaN, Infinity, -Infinity], i = 0;
      while (i < invalid.length) {
        threw = false; try { format.call(0, invalid[i]); } catch(e) { threw = e instanceof RangeError; }
        check(threw); i++;
      }
      threw = false; try { format.call(1, Symbol()); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { Number.prototype.valueOf.call({}); } catch(e) { threw = e instanceof TypeError; } check(threw);
      threw = false; try { new Number.prototype.toString(); } catch(e) { threw = e instanceof TypeError; } check(threw);
      // Nondecimal fractional values, and interval boundaries at 2^53.
      check(format.call(0.5, 2) === '0.1');
      check(format.call(0.1, 2) === '0.0001100110011001100110011001100110011001100110011001101');
      check(format.call(0.1, 3) === '0.0022002200220022002200220022002201');
      check(format.call(0.1, 5) === '0.022222222222222222222223');
      // At these odd radices the two nearest candidates are exactly tied.
      // Base 11 checks the parity of the whole significand rather than only
      // its last digit; in base 3 the lower candidate lies outside the
      // asymmetric binary64 interval for this power of two.
      check(format.call(0.5, 11) === '0.5555555555555555');
      check(format.call(0.5, 35) === '0.hhhhhhhhhhi');
      check(format.call(0.5, 3) === '0.1111111111111111111111111111111112');
      check(format.call(9007199254740992, 16) === '20000000000000');
      check(format.call(9007199254740992, 3) === '1121202011211211122211100012101120');
      check(format.call(9007199254740994, 3) === '1121202011211211122211100012101121');
      var smallest = format.call(5e-324, 2);
      check(smallest.length === 1076 && smallest.slice(0, 2) === '0.' && smallest.slice(-8) === '00000001');
      var largest = format.call(1.7976931348623157e308, 2);
      check(largest.length === 1024 && largest.slice(0, 53) === '11111111111111111111111111111111111111111111111111111' && largest.slice(-8) === '00000000');
      print('number toString ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "number toString ok\n"
    );
}
