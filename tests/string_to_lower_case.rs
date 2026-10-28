use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn string_to_lower_case_uses_full_unicode_default_mapping_and_final_sigma() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('toLowerCase: ' + label); }
      var method = String.prototype.toLowerCase;
      var descriptor = Object.getOwnPropertyDescriptor(String.prototype, 'toLowerCase');
      check(method.name === 'toLowerCase' && method.length === 0, 'name and length');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'descriptor');
      check('ABC XYZ'.toLowerCase() === 'abc xyz', 'ASCII');
      check('\u0130'.toLowerCase() === 'i\u0307', 'full expansion');
      check('\u1E9E'.toLowerCase() === '\u00DF', 'simple mapping');
      check('\u{10400}'.toLowerCase() === '\u{10428}', 'supplementary mapping');
      check('\uD800A\uDC00'.toLowerCase() === '\uD800a\uDC00', 'lone surrogates');
      check('\u039F\u03A3'.toLowerCase() === '\u03BF\u03C2', 'final sigma at end');
      check('\u039F\u03A3!'.toLowerCase() === '\u03BF\u03C2!', 'final sigma before punctuation');
      check('\u039F\u03A3\u0301'.toLowerCase() === '\u03BF\u03C2\u0301', 'skip trailing case ignorable');
      check('\u039F\u03A3\u0301A'.toLowerCase() === '\u03BF\u03C3\u0301a', 'later cased letter blocks final');
      check('\u03A3'.toLowerCase() === '\u03C3', 'no preceding cased letter');
      check('\u039F\u0301\u03A3'.toLowerCase() === '\u03BF\u0301\u03C2', 'skip preceding case ignorable');
      check('ALREADY LOWER'.toLowerCase() === 'already lower', 'unchanged mapping');
      check(__es.unicode_is_cased(0x0391) === true && __es.unicode_is_cased(0x0301) === false,
        'Cased helper returns booleans');
      check(__es.unicode_is_case_ignorable(0x0301) === true &&
        __es.unicode_is_case_ignorable(0x0391) === false,
        'Case_Ignorable helper returns booleans');
      print('String.prototype.toLowerCase ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups: optimized,
                optimize_call_arguments: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "String.prototype.toLowerCase ok\n", "optimized={optimized}");
    }
}
