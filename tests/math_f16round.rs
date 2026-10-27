use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn math_f16round_uses_binary16_round_to_nearest_ties_even() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Math.f16round: ' + message); }
      check(Math.f16round(1) === 1 && Math.f16round(-2) === -2, 'exact values');
      check(Math.f16round(1.5) === 1.5 && Math.f16round(2 ** -14) === 2 ** -14 &&
        Math.f16round(2 ** -24) === 2 ** -24 && Math.f16round(65504) === 65504,
        'exact normal, subnormal and boundary values');
      check(Math.f16round(1.00048828125) === 1, 'normal halfway rounds to even lower');
      check(Math.f16round(1.00146484375) === 1.001953125, 'normal halfway rounds to even upper');
      check(Math.f16round(-1.00048828125) === -1 && Math.f16round(-1.00146484375) === -1.001953125,
        'negative normal halfway rounds symmetrically');
      check(Math.f16round(65519) === 65504 && Math.f16round(65520) === Infinity, 'overflow boundary');
      check(Object.is(Math.f16round(-0), -0) && Object.is(Math.f16round(-Number.MIN_VALUE), -0), 'signed zero');
      check(Math.f16round(2 ** -24) === 2 ** -24, 'smallest subnormal');
      check(Math.f16round(2 ** -25) === 0, 'subnormal halfway rounds to even zero');
      check(Math.f16round(3 * 2 ** -25) === 2 ** -23, 'subnormal halfway rounds to even two');
      check(Object.is(Math.f16round(-(3 * 2 ** -25)), -(2 ** -23)), 'negative subnormal halfway rounds symmetrically');
      check(Math.f16round(Infinity) === Infinity && Math.f16round(-Infinity) === -Infinity, 'infinities');
      check(Number.isNaN(Math.f16round(NaN)) && Number.isNaN(Math.f16round()), 'NaN values');
      var order = '';
      var converted = { valueOf: function () { order += 'v'; return 1.00048828125; } };
      check(Math.f16round(converted) === 1 && order === 'v', 'single ordered numeric coercion');
      var symbolRejected = false, bigintRejected = false;
      try { Math.f16round(Symbol()); } catch (error) { symbolRejected = error instanceof TypeError; }
      try { Math.f16round(1n); } catch (error) { bigintRejected = error instanceof TypeError; }
      check(symbolRejected && bigintRejected, 'reject Symbol and BigInt');
      check(Math.f16round.name === 'f16round' && Math.f16round.length === 1, 'builtin metadata');
      check(!Object.prototype.hasOwnProperty.call(Math.f16round, 'prototype'), 'no own prototype');
      var constructorRejected = false;
      try { new Math.f16round(); } catch (error) { constructorRejected = error instanceof TypeError; }
      check(constructorRejected, 'not constructible');
      print('Math.f16round ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Math.f16round ok\n"
    );
}
