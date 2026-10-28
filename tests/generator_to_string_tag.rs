use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn generator_prototype_has_standard_to_string_tag() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      function* values() { yield 1; }
      var iterator = values();
      var generatorPrototype = Object.getPrototypeOf(Object.getPrototypeOf(iterator));
      var tag = Object.getOwnPropertyDescriptor(generatorPrototype, Symbol.toStringTag);
      check(tag.value === 'Generator', 'generator prototype tag value');
      check(tag.writable === false && tag.enumerable === false && tag.configurable === true,
        'generator prototype tag descriptor');
      check(Object.prototype.toString.call(iterator) === '[object Generator]',
        'generator objects use the standard object tag');
      console.log('generator toStringTag ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator toStringTag ok\n"
    );
}
