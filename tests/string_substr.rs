use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn string_substr_implements_annex_b_index_and_length_semantics() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('String.substr: ' + message); }
      var method = String.prototype.substr;
      var descriptor = Object.getOwnPropertyDescriptor(String.prototype, 'substr');
      check(method.name === 'substr' && method.length === 2, 'builtin metadata');
      check(descriptor.writable && descriptor.configurable && !descriptor.enumerable, 'property descriptor');
      check('Mozilla'.substr(1, 2) === 'oz', 'ordinary range');
      check('Mozilla'.substr(-2) === 'la', 'negative start and omitted length');
      check('Mozilla'.substr(-20, 3) === 'Moz', 'negative start clamps to zero');
      check('Mozilla'.substr(3, 99) === 'illa', 'length clamps to remaining text');
      check('Mozilla'.substr(Infinity) === '', 'positive infinity start');
      check('Mozilla'.substr(-Infinity, 2) === 'Mo', 'negative infinity start');
      check('Mozilla'.substr(2, undefined) === 'zilla', 'explicit undefined length defaults to the end');
      check('Mozilla'.substr(2, null) === '', 'explicit null length converts to zero');
      check('Mozilla'.substr(NaN, 2) === 'Mo', 'NaN start converts to zero');
      check(''.substr(0) === '', 'empty string');
      var emoji = '\ud83d\ude00';
      check(emoji.substr(0, 1).length === 1 && emoji.substr(0, 1).charCodeAt(0) === 0xd83d,
        'slicing counts UTF-16 code units');

      var order = '';
      var start = {valueOf:function(){order += 's'; return -2;}};
      var count = {valueOf:function(){order += 'l'; return 1;}};
      check(method.call({toString:function(){order += 'r'; return 'abcd';}}, start, count) === 'c',
        'generic receiver and expected result');
      check(order === 'rsl', 'receiver conversion precedes ordered argument conversion');

      var threw = false;
      try { method.call(null, {valueOf:function(){order += 'x'; return 0;}}); }
      catch (error) { threw = error instanceof TypeError; }
      check(threw && order === 'rsl', 'null receiver throws before argument coercion');
      threw = false;
      try { method.call(Symbol('x')); } catch (error) { threw = error instanceof TypeError; }
      check(threw, 'symbol receiver rejects abstract ToString');
      print('String.substr ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "String.substr ok\n"
    );
}
