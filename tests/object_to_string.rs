use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn object_to_string_argument_brand_and_builtin_metadata() {
    let source = r#"
      function check(ok, label) { if (!ok) throw new Error(label); }
      var method = Object.prototype.toString;
      function getArguments() { return arguments; }
      var args = getArguments(1, 2);
      check(method.call(args) === '[object Arguments]', 'arguments brand');
      args[Symbol.toStringTag] = 'Custom' + 'Arguments';
      check(method.call(args) === '[object CustomArguments]', 'arguments tag override');
      var desc = Object.getOwnPropertyDescriptor(Object.prototype, 'toString');
      check(desc.value === method && desc.writable && !desc.enumerable && desc.configurable, 'method descriptor');
      check(method.name === 'toString' && method.length === 0, 'function metadata');
      var name = Object.getOwnPropertyDescriptor(method, 'name');
      var length = Object.getOwnPropertyDescriptor(method, 'length');
      check(name.value === 'toString' && !name.writable && !name.enumerable && name.configurable, 'name descriptor');
      check(length.value === 0 && !length.writable && !length.enumerable && length.configurable, 'length descriptor');
      check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), 'nonconstructible');
      var constructThrows = false;
      try { new method(); } catch (e) { constructThrows = e instanceof TypeError; }
      check(constructThrows, 'constructor rejection');
      print('object toString ok');
    "#;
    for optimize_lookups in [true, false] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions { optimize_lookups, ..Default::default() },
        )
        .unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "object toString ok\n");
    }
}
