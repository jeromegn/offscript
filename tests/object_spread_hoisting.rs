use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn spread_initializers_keep_var_hoisting_and_lexical_tdz() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('spread binding: ' + message); }
      function ordinary() {
        check(value === undefined, 'var is initialized before its object-spread initializer');
        var value = { ...{ x: 7 } };
        check(value.x === 7, 'var initializer runs once');
        check(nested === undefined, 'nested object spread still hoists');
        var nested = [{ ...{ y: 8 } }];
        check(nested[0].y === 8, 'nested spread initializer works');
      }
      ordinary();
      var referenceError = false;
      try { let lexical = { ...lexical }; } catch (error) { referenceError = error instanceof ReferenceError; }
      check(referenceError, 'lexical initializer retains temporal dead zone');
      function* later() {
        check(item === undefined, 'generator var is hoisted');
        var item = { ...(yield 'source') };
        return item.x;
      }
      var iterator = later();
      check(iterator.next().value === 'source', 'generator yields during initializer');
      var last = iterator.next({x: 9});
      check(last.done && last.value === 9, 'generator initializes after resumption');
      print('object spread hoisting ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "object spread hoisting ok\n");
}
