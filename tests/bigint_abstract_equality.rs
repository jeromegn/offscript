use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn bigint_abstract_equality_covers_numeric_string_and_object_coercions() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('BigInt abstract equality: ' + message); }

      check(1n == 1 && 1 == 1n && !(1n != 1) && !(1 != 1n), 'integer Number pairs');
      check(9007199254740993n != 9007199254740992 && 9007199254740992 != 9007199254740993n, 'precision');
      check(9007199254740992n == 9007199254740992, 'exact large integer');
      check(!(1n == 1.5) && !(1.5 == 1n) && !(0n == NaN) && !(NaN == 0n), 'fraction and NaN');
      check(!(1n == Infinity) && !(Infinity == 1n) && 0n == -0 && -0 == 0n, 'infinity and signed zero');

      check(0n == '' && '' == 0n && 0n == '  \t\n' && '  ' == 0n, 'empty strings');
      check(12n == '12' && '12' == 12n && -12n == '-12' && '+12' == 12n, 'decimal strings');
      check(255n == '0xff' && '0b1010' == 10n && 8n == '0o10', 'radix strings');
      check(!(1n == '1.0') && !('1e0' == 1n) && !(1n == '0x1p0'), 'invalid numeric strings');
      check(!(1n == '+0x1') && !('-0b1' == 1n) && !(1n == '1n'), 'invalid signed radix and suffix');
      check(0n == '-0' && '-0' == 0n, 'negative zero string');

      check(true == 1n && 1n == true && false == 0n && 0n == false, 'booleans');
      check(!(0n == null) && !(0n == undefined) && !(0n == Symbol()), 'nullish and Symbol');
      check(1n === 1n && !(1n === 1) && !(1n === '1'), 'strict equality unchanged');

      var order = '';
      var left = { [Symbol.toPrimitive](hint) { order += 'L' + hint; return 4n; } };
      var right = { [Symbol.toPrimitive](hint) { order += 'R' + hint; return '4'; } };
      check(left == 4 && order === 'Ldefault', 'object to primitive with Number');
      order = '';
      check(4n == left && order === 'Ldefault', 'reversed object conversion');
      order = '';
      check(left == '4' && order === 'Ldefault', 'object to primitive with String');
      order = '';
      check(!(left == right) && order === '', 'both objects compare by identity first');

      var thrown = {};
      var bad = { [Symbol.toPrimitive]() { throw thrown; } };
      var caught;
      try { bad == 1n; } catch (error) { caught = error; }
      check(caught === thrown, 'coercion exception identity');

      var view = new BigInt64Array([0n, 2n, 4n, 6n]);
      check(Array.prototype.findLast.call(view, value => value == 4) === 4n, 'typed array callback');
      print('BigInt abstract equality ok');
    "#;

    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_bindings, ..Default::default() },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "BigInt abstract equality ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
