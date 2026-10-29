use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn sum_precise_uses_exact_finite_accumulation_and_spec_state_rules() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Math.sumPrecise: ' + message); }
      function same(a, b) { return Object.is(a, b); }

      check(Math.sumPrecise([]) === 0, 'empty iterable');
      check(same(Math.sumPrecise([-0, -0]), -0), 'all negative zero');
      check(same(Math.sumPrecise([-0, +0]), +0), 'positive zero changes result sign');
      check(same(Math.sumPrecise([-0, 1, -1]), +0), 'finite cancellation is positive zero');

      check(Math.sumPrecise([1e100, 1, -1e100]) === 1, 'large cancellation');
      check(Math.sumPrecise([Number.MIN_VALUE, Number.MIN_VALUE]) === 2 * Number.MIN_VALUE, 'subnormal accumulation');
      check(Math.sumPrecise([1e100, -1e100, Number.MIN_VALUE]) === Number.MIN_VALUE, 'cancelled high limbs do not leak into subnormal result');
      check(Math.sumPrecise([Number.MAX_VALUE, Number.MAX_VALUE, -Number.MAX_VALUE]) === Number.MAX_VALUE, 'finite exact sum can avoid intermediate overflow');
      check(Math.sumPrecise([1e308, -1e308, 1]) === 1, 'cancellation around large magnitudes');
      check(Math.sumPrecise([8.98846567431158e307, 8.988465674311579e307, -1.7976931348623157e308]) === 9.9792015476736e291, 'rounding near overflow');
      check(Math.sumPrecise([-1.1442589134409902e308, 4.494232837155791e307, -1.3482698511467367e308, 4.494232837155792e307]) === -1.5936821971565687e308, 'exact midpoint rounding');
      check(Math.sumPrecise([-2.534858246857893e115, 8.988465674311579e307, 8.98846567431158e307]) === Number.MAX_VALUE, 'rounding to largest finite number');
      check(Math.sumPrecise([1.3588124894186193e308, 1.4803986201152006e223, 6.741349255733684e307]) === Infinity, 'rounded overflow');
      var x20 = 2 ** -1002 + 2 ** -1046;
      var x21 = 2 ** -1001 + 2 ** -1045;
      var x22 = 2 ** -1000 + 2 ** -1044;
      var x23 = 2 ** -999 + 2 ** -1043;
      check(Math.sumPrecise([x20]) === x20 && Math.sumPrecise([-x20]) === -x20, 'limb offset 20, both signs');
      check(Math.sumPrecise([x21]) === x21 && Math.sumPrecise([-x21]) === -x21, 'limb offset 21, both signs');
      check(Math.sumPrecise([x22]) === x22 && Math.sumPrecise([-x22]) === -x22, 'limb offset 22, both signs');
      check(Math.sumPrecise([x23]) === x23 && Math.sumPrecise([-x23]) === -x23, 'limb offset 23, both signs');

      check(Number.isNaN(Math.sumPrecise([NaN, Infinity])), 'NaN state');
      check(Math.sumPrecise([Infinity, 1, Infinity]) === Infinity, 'positive infinity state');
      check(Math.sumPrecise([-Infinity, -1]) === -Infinity, 'negative infinity state');
      check(Number.isNaN(Math.sumPrecise([Infinity, -Infinity])), 'opposite infinities');

      var trace = '';
      var iterable = {
        [Symbol.iterator]: function() {
          var i = 0;
          return {
            next: function() { trace += 'n'; return i++ === 0 ? {value: 2, done: false} : {done: true}; },
            return: function() { trace += 'r'; return {}; }
          };
        }
      };
      check(Math.sumPrecise(iterable) === 2 && trace === 'nn', 'iterator protocol and normal exhaustion');

      var closed = 0, coerced = 0;
      var bad = {
        [Symbol.iterator]: function() {
          var i = 0;
          return {
            next: function() { return {value: i++ === 0 ? 1 : {valueOf:function(){coerced++; return 2;}}, done:false}; },
            return: function() { closed++; return {}; }
          };
        }
      };
      try { Math.sumPrecise(bad); throw new Error('expected TypeError'); }
      catch (e) { check(e instanceof TypeError, 'rejects non-Number'); }
      check(closed === 1 && coerced === 0, 'closes iterator without coercing');

      check(Math.sumPrecise.name === 'sumPrecise' && Math.sumPrecise.length === 1, 'metadata');
      var descriptor = Object.getOwnPropertyDescriptor(Math, 'sumPrecise');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'descriptor');
      try { new Math.sumPrecise([]); throw new Error('expected non-constructor'); }
      catch (e) { check(e instanceof TypeError, 'not a constructor'); }
      print('Math.sumPrecise ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Math.sumPrecise ok\n"
    );
}
