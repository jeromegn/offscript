use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn bigint_string_relational_comparison_uses_string_to_bigint() {
    let source = r#"
      function check(ok, label) { if (!ok) throw new Error('BigInt/string relational comparison: ' + label); }

      check(10n < '11' && '11' > 10n && 10n <= '10' && '10' >= 10n, 'decimal and equality');
      var dynamicString = '1' + '1';
      check(10n < dynamicString && dynamicString > 10n && 12n > dynamicString && dynamicString < 12n,
        'dynamically produced strings');
      check(-10n < '-9' && '-9' > -10n && -11n < '-10' && '-10' >= -10n, 'signed decimal');
      check(255n === 255n && 255n < '0x100' && '0xff' <= 255n, 'radix prefixes');
      check(16777216n < '16777217' && '16777217' > 16777216n, 'limb boundary');
      check(340282366920938463463374607431768211456n <
        '340282366920938463463374607431768211457' &&
        '340282366920938463463374607431768211457' > 340282366920938463463374607431768211456n,
        'arbitrary precision');

      check(0n <= '' && '' >= 0n && !(0n < '') && !(0n > ''), 'empty string converts to zero');
      check(0n <= '  ' && '  ' >= 0n && !(0n < '  ') && !('  ' > 0n),
        'whitespace-only string converts to zero');
      for (var invalid of ['+0x1', '-0b1', '1.0', '1e2', '0x', '12x']) {
        check(!(1n < invalid) && !(1n <= invalid) && !(1n > invalid) && !(1n >= invalid),
          'invalid string is unordered: ' + invalid);
      }
      check(1n < ' 2 ' && ' 2 ' > 1n, 'whitespace trimming');

      var order = '';
      var left = { valueOf: function () { order += 'L'; return 1n; } };
      var right = { valueOf: function () { order += 'R'; return '2'; } };
      check(left < right && order === 'LR', 'left-first conversion');
      order = '';
      check(right > left && order === 'RL', 'right-first conversion');
      print('BigInt/string relational comparison ok');
    "#;
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_bindings, ..Default::default() },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "BigInt/string relational comparison ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
