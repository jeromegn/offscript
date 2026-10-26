use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn bigint_strict_equality_compares_canonical_values_across_boxes() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('BigInt strict equality'); }
      check(0n === -0n && 0n === BigInt('0') && -0n === BigInt('-0'));
      check(1n === 1n && -1n === -1n && 1n !== -1n && -1n !== 1n);
      check(0x1000000n === 0x1000000n && 0x1000000n !== 0xffffffn);
      check(0x1000000000000n !== 0x1000000n && 0x1000000n !== 0x1000000000000n);
      check(0x10000000000000000n === 0x10000000000000000n);
      check(0x10000000000000000n !== 0n && 0n !== 0x10000000000000000n);
      check(42n !== 42 && 42 !== 42n && 42n !== '42' && '42' !== 42n);
      check(1n !== true && true !== 1n && 0n !== false && 0n !== null && 0n !== undefined);
      print('bigint equality ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        ).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "bigint equality ok\n");
    }
}
