use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn bigint_zero_is_falsy_and_nonzero_values_are_truthy() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('BigInt truthiness'); }
      check(Boolean(0n) === false && Boolean(-0n) === false && Boolean(BigInt('0')) === false);
      check(Boolean(1n) === true && Boolean(-1n) === true && Boolean(18446744073709551616n) === true);
      check(!0n && !(-0n) && !!1n && !!(-1n));
      var result = 0;
      if (0n) result = 1;
      if (-1n) result = result + 2;
      check(result === 2 && (0n ? 1 : 2) === 2 && (1n ? 1 : 2) === 1);
      var view = new DataView(new ArrayBuffer(8));
      view.setUint8(7, 255);
      check(view.getBigInt64(0, 0n) === 255n);
      check(view.getBigInt64(0, 1n) === -0x100000000000000n);
      print('bigint truthiness ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        ).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "bigint truthiness ok\n");
    }
}
