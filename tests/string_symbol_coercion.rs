use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn string_call_describes_symbols_without_changing_abstract_to_string() {
    let source = r#"
      function check(ok) { if (!ok) throw new Error('String(Symbol)'); }
      var symbol = Symbol('example');
      check(String(symbol) === 'Symbol(example)');
      check(String(Symbol()) === 'Symbol()');
      check(String(Symbol.toStringTag) === 'Symbol(Symbol.toStringTag)');
      var old = Symbol.prototype.toString;
      Symbol.prototype.toString = function () { throw new Error('overridden'); };
      check(String(symbol) === 'Symbol(example)');
      Symbol.prototype.toString = old;
      var threw = false;
      try { new String(symbol); } catch (e) { threw = e instanceof TypeError; }
      check(threw);
      threw = false;
      try { '' + symbol; } catch (e) { threw = e instanceof TypeError; }
      check(threw);
      print('string symbol ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "string symbol ok\n"
    );
}
