use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn promise_then_uses_captured_object_create() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('Promise Object.create: ' + label); }
      var originalObject = Object;
      var promise, creationError;
      Object = function () { throw new Error('mutable Object constructor called'); };
      try {
        promise = Promise.resolve(1).then(function (value) { return value + 1; });
      } catch (error) {
        creationError = error;
      }
      Object = originalObject;
      check(creationError === undefined, 'then does not read mutable Object.create');
      promise.then(function (value) {
        check(value === 2, 'reaction promise fulfills');
        print('Promise Object.create ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise Object.create ok\n"
    );
}
