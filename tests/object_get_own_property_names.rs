use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn get_own_property_names_includes_all_own_string_keys() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error(message); }
      function throwsTypeError(fn) {
        try { fn(); } catch (error) { return error instanceof TypeError; }
        return false;
      }
      var getNames = Object.getOwnPropertyNames;
      check(getNames.name === 'getOwnPropertyNames' && getNames.length === 1, 'builtin metadata');
      check(throwsTypeError(function() { new getNames({}); }), 'not constructible');
      check(throwsTypeError(function() { getNames(null); }), 'null is rejected');
      check(throwsTypeError(function() { getNames(undefined); }), 'undefined is rejected');
      check(getNames(true).length === 0 && getNames(1).length === 0 && getNames(Symbol()).length === 0,
        'primitive wrappers with no own string keys');
      check(getNames('').join(',') === 'length', 'string primitive is boxed');
      check(getNames('abc').join(',') === '0,1,2,length', 'string indices and length');
      var symbol = Symbol('hidden');
      var object = {};
      object.first = 1;
      Object.defineProperty(object, 'hidden', { value: 2, enumerable: false });
      object.last = 3;
      object[symbol] = 4;
      check(getNames(object).join(',') === 'first,hidden,last', 'non-enumerable own strings in insertion order, symbols omitted');
      var indexed = {};
      indexed.z = 0; indexed[10] = 10; indexed[2] = 2; indexed.a = 1;
      check(getNames(indexed).join(',') === '2,10,z,a', 'integer keys precede strings');
      print('getOwnPropertyNames ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "getOwnPropertyNames ok\n"
    );
}
