use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn exponentiation_uses_number_and_bigint_semantics() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Exponentiation: ' + message); }
      check(2 ** 10 === 1024 && 9 ** 0.5 === 3 && (-2) ** 3 === -8, 'Number values');
      check((-(2 ** 2)) === -4 && ((-2) ** 2) === 4, 'right associativity and unary precedence');
      check((NaN ** 0) === 1 && (1 ** NaN) !== (1 ** NaN) && (NaN ** 1) !== (NaN ** 1), 'NaN ordering');
      check(Object.is((-0) ** 3, -0) && Object.is((-0) ** 2, 0), 'signed zero positive powers');
      check(((-0) ** -3) === -Infinity && ((-0) ** -2) === Infinity, 'signed zero negative powers');
      check(((-Infinity) ** 3) === -Infinity && ((-Infinity) ** 2) === Infinity, 'infinite base signs');
      check(Object.is((-Infinity) ** -3, -0) && Object.is((-Infinity) ** -2, 0), 'negative infinite base reciprocal signs');
      check(Object.is((-0) ** 9007199254740991, -0) && Object.is((-0) ** 9007199254740992, 0), 'odd exponent boundary at 2^53');
      check(((-0) ** -9007199254740991) === -Infinity && ((-0) ** -9007199254740992) === Infinity, 'negative exponent parity boundary at 2^53');
      check(((-1) ** Infinity) !== ((-1) ** Infinity), 'unit base with infinite exponent');
      check((2 ** Infinity) === Infinity && (0.5 ** Infinity) === 0, 'infinite exponent magnitude');
      check(((-2) ** 0.5) !== ((-2) ** 0.5), 'negative finite base and fractional exponent');
      check(((-2) ** -3) === -0.125, 'negative base and negative odd exponent');
      check(((-1e200) ** 3) === -Infinity && Object.is((-1e-200) ** 3, -0), 'overflow and underflow preserve odd negative sign');
      check((Math.pow(1, NaN)) !== (Math.pow(1, NaN)) && Object.is(Math.pow(-0, -3), -Infinity), 'Math.pow shares Number exponentiation edge semantics');

      check((0n ** 0n) === 1n && (0n ** (-0n)) === 1n && (2n ** 0n) === 1n && (0n ** 3n) === 0n, 'BigInt zero and unit exponent');
      check((2n ** 10n) === 1024n && ((-2n) ** 11n) === -2048n && ((-2n) ** 12n) === 4096n, 'BigInt repeated squaring signs');
      check((2n ** 24n) === 16777216n && (3n ** 20n) === 3486784401n && ((-3n) ** 21n) === -10460353203n, 'BigInt powers cross 24-bit limbs');
      check((0n ** 281474976710656n) === 0n, 'zero base avoids work for a huge exponent');
      check(((-1n) ** 18446744073709551616n) === 1n, 'BigInt unit base handles large exponent');
      function typeError(run) { try { run(); } catch (error) { return error instanceof TypeError; } return false; }
      function rangeError(run) { try { run(); } catch (error) { return error instanceof RangeError; } return false; }
      check(rangeError(function(){ return 2n ** -1n; }) && rangeError(function(){ return 0n ** -1n; }), 'negative BigInt exponent');
      check(typeError(function(){ return 2n ** 2; }) && typeError(function(){ return 2 ** 2n; }), 'mixed Number and BigInt');
      check(rangeError(function(){ return 2n ** 281474976710656n; }), 'unrepresentable BigInt result fails before long iteration');
      check(rangeError(function(){ return 2n ** 51539607528n; }), 'largest i32-addressable limb count is checked');

      var trace = '';
      function left() { trace += 'l'; return {valueOf:function(){trace += 'L'; return 2n;}}; }
      function right() { trace += 'r'; return {valueOf:function(){trace += 'R'; return 3n;}}; }
      check(left() ** right() === 8n && trace === 'lrLR', 'expression and ToNumeric evaluation order');
      var marker = {}, caught = false;
      trace = '';
      try { ({valueOf:function(){throw marker;}}) ** {valueOf:function(){trace += 'X'; return 2n;}}; }
      catch (error) { caught = error === marker; }
      check(caught && trace === '', 'left coercion error stops right coercion');

      var assigned = 2n;
      assigned **= 10n;
      check(assigned === 1024n, 'BigInt exponentiation assignment');
      var numberAssigned = 2;
      numberAssigned **= 3;
      check(numberAssigned === 8, 'Number exponentiation assignment');
      print('Exponentiation ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Exponentiation ok\n"
    );
}
