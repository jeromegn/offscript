use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn get_own_property_symbols_lists_only_own_symbols_in_insertion_order() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var first = Symbol(), second = Symbol('method'), hidden = Symbol('hidden');
      var inherited = Symbol('inherited');
      var prototype = {}; prototype[inherited] = 'prototype';
      var object = {
        a() { return 'A'; },
        [first]() { return 'B'; },
        c() { return 'C'; },
        [second]() { return 'D'; }
      };
      Object.setPrototypeOf(object, prototype);
      check(object.a() === 'A' && object[first]() === 'B' && object.c() === 'C' && object[second]() === 'D', 'computed symbol methods remain callable');
      Object.defineProperty(object, hidden, { value: 1, enumerable: false });
      var symbols = Object.getOwnPropertySymbols(object);
      check(symbols.length === 3, 'non-enumerable own symbols are included');
      check(symbols[0] === first && symbols[1] === second && symbols[2] === hidden, 'symbol keys preserve insertion order');
      check(Object.getOwnPropertyNames(object).join(',') === 'a,c', 'string own keys exclude symbols');
      check(Object.getOwnPropertySymbols(Object.create(object)).length === 0, 'inherited symbols are excluded');
      check(Object.getOwnPropertySymbols('abc').length === 0, 'string wrapper contributes no symbol keys');
      var ordered = {}, a = Symbol('a'), b = Symbol('b'), c = Symbol('c');
      ordered[a] = 1; ordered[b] = 2; ordered[c] = 3;
      delete ordered[b]; ordered[b] = 4;
      var reordered = Object.getOwnPropertySymbols(ordered);
      check(reordered.length === 3 && reordered[0] === a && reordered[1] === c && reordered[2] === b,
        'deleting and reinserting a symbol moves it to the end');
      check(Object.getOwnPropertySymbols(function lazy() {}).length === 0,
        'enumerating symbols on a function with lazy properties is empty');
      var constructorRejected = false;
      try { new Object.getOwnPropertySymbols({}); } catch (error) { constructorRejected = error instanceof TypeError; }
      check(constructorRejected, 'getOwnPropertySymbols is not constructible');
      check(Object.getOwnPropertySymbols.name === 'getOwnPropertySymbols', 'builtin name');
      print('getOwnPropertySymbols ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "getOwnPropertySymbols ok\n"
    );
}
