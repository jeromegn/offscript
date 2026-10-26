use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn redundant_zero_and_radix_keys_remain_ordinary_properties() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('Uint8Array numeric key'); }
      var a = new Uint8Array(2), conversions = 0;
      var value = { valueOf: function() { conversions++; return 9; } };
      a['01'] = value; a['00'] = value; a['01.5'] = value;
      a['-01'] = value; a['-00'] = value;
      a['0x10'] = value; a['0X10'] = value; a['0b10'] = value; a['0o10'] = value; a['-0x10'] = value; a['0e1'] = value; a['-0e1'] = value;
      check(conversions === 0 && a['01'] === value && a['00'] === value && a['01.5'] === value);
      check(a['-01'] === value && a['-00'] === value && a['0x10'] === value && a['0X10'] === value);
      check(a['0b10'] === value && a['0o10'] === value && a['-0x10'] === value && a['0e1'] === value && a['-0e1'] === value);
      check('01' in a && '-00' in a && '0x10' in a && '0b10' in a);
      a['0.5'] = value; a['-0.5'] = value; a['-0'] = value;
      check(conversions === 3 && a['0.5'] === undefined && a['-0.5'] === undefined && a['-0'] === undefined);
      a['0'] = value; check(conversions === 4 && a[0] === 9);
      print('uint8array numeric keys ok');
    "#;
    for optimize_lookups in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "uint8array numeric keys ok\n"
        );
    }
}
