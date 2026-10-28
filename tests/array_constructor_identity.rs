use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn ordinary_arrays_inherit_the_global_array_constructor() {
    let source = r#"
      function check(ok, message) { if (!ok) throw new Error('Array constructor: ' + message); }
      function withRest(...items) { return items; }
      var literal = [1, 2];
      var emptyLiteral = [];
      var rest = withRest(3, 4);
      var called = Array(5, 6);
      var constructed = new Array(7, 8);
      var from = Array.from([9]);

      check(Array.isArray(rest), 'rest parameter creates an array');
      check(literal.constructor === Array && emptyLiteral.constructor === Array, 'array literals');
      check(rest.constructor === Array, 'rest parameter array');
      check(called.constructor === Array && constructed.constructor === Array, 'Array call and construction');
      check(from.constructor === Array, 'Array.from result');
      check(Object.getPrototypeOf(rest) === Array.prototype && Object.getPrototypeOf(literal) === Array.prototype,
            'arrays use Array.prototype');

      var descriptor = Object.getOwnPropertyDescriptor(Array.prototype, 'constructor');
      check(descriptor.value === Array && descriptor.writable && !descriptor.enumerable && descriptor.configurable,
            'Array.prototype constructor descriptor');
      print('Array constructor identity ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Array constructor identity ok\n"
    );
}
