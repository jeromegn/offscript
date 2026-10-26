use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn string_numeric_grammar_rejects_invalid_or_incomplete_inputs() {
    let long_hex = "f".repeat(300);
    let source = format!(r#"
      function check(value, name) {{ if (!value) throw new Error(name); }}
      var invalid = ['+', '-', '.', '+.', '-.', 'e1', '.e1', '1e', '1e+', '1e-',
        '0x', '0o', '0b', '+0x1', '-0x1', '+0o7', '-0b1', '0x1_2', '0o1_2', '0b1_0',
        '1_2', '1.2_3', '1e2_3', '0x{long_hex}g'];
      for (var i=0; i<invalid.length; i++) {{
        check(Number.isNaN(Number(invalid[i])), 'invalid '+invalid[i]);
        check(isNaN(invalid[i]), 'global isNaN '+invalid[i]);
      }}
      check(Number('0xFf')===255 && Number('0o17')===15 && Number('0b101')===5, 'radices');
      check(Number('0x1000000000000081')===0x1000000000000100, 'radix single rounding');
      check(Number('0x20000000000001')===0x20000000000000, 'radix tie even down');
      check(Number('0x20000000000003')===0x20000000000004, 'radix tie even up');
      check(Number('+.5')===0.5 && Number('-1.5e+2')===-150 && Number('1.')===1, 'decimal');
      check(Number('0.1')===0.1 && Number('0.3')===0.3 && Number('1.25')===1.25, 'decimal rounding');
      check(Number('9007199254740991')===9007199254740991, 'largest exact mantissa');
      check(Number('9007199254740991e-15')===9.007199254740991, 'decimal boundary division');
      check(Number('9007199254740980e1')===90071992547409792, 'decimal tie even down');
      check(Number('9007199254740972e1')===90071992547409728, 'decimal tie even up');
      check(Number('1e22')===1e22 && Number('1e-22')===1e-22, 'fast exponent limits');
      check(Number('1e-16')===1e-16, 'small decimal');
      check(Number('5e-324')===Number.MIN_VALUE && Number('1e-324')===0, 'subnormal fallback');
      check(Number('1e309')===Infinity, 'overflow fallback');
      check(Number('\u00a0\u2028 12 \uFEFF')===12, 'whitespace');
      check(Number('1e99999999999999999999999')===Infinity, 'large positive exponent');
      check(Number('1e-99999999999999999999999')===0, 'large negative exponent');
      check(1/Number('-0')===-Infinity, 'negative zero');
      print('string numeric grammar ok');
    "#);
    assert_eq!(execute_javascript(&compile_javascript(&source).unwrap().wasm).unwrap(),
               "string numeric grammar ok\n");
}
