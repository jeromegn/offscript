use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn bigint_relational_comparison_handles_signs_and_arbitrary_limbs() {
    let source = r#"
      function check(ok, label) { if (!ok) throw new Error('BigInt relational comparison: ' + label); }

      check(0n < 1n && 1n > 0n && 0n <= 0n && 0n >= 0n, 'zero and unit');
      check(-1n < 0n && 0n > -1n && -1n <= -1n && -1n >= -1n, 'negative values');
      check(-2n < -1n && -1n > -2n && -2n <= -2n && -2n >= -2n, 'negative magnitude order');
      check(0n < 16777216n && 16777216n > 0n &&
        16777216n <= 16777216n && 16777216n >= 16777216n, 'base-2^24 limb boundary');
      check(16777215n < 16777216n && 16777216n > 16777215n, 'different limb counts');

      var high = 340282366920938463463374607431768211456n;
      var highPlusOne = 340282366920938463463374607431768211457n;
      check(high < highPlusOne && highPlusOne > high, 'high limb comparison');
      check(-highPlusOne < -high && -high > -highPlusOne, 'negative high limb comparison');
      check(!(highPlusOne < high) && !(high > highPlusOne), 'opposite order');
      check(high <= high && high >= high && !(high < high) && !(high > high), 'equal magnitudes');

      var order = '';
      var left = { valueOf: function () { order += 'L'; return high; } };
      var right = { valueOf: function () { order += 'R'; return highPlusOne; } };
      check(left < right && order === 'LR', 'less-than coercion order');
      order = '';
      check(right > left && order === 'RL', 'greater-than coercion order');
      print('BigInt relational comparison ok');
    "#;
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_bindings,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "BigInt relational comparison ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
