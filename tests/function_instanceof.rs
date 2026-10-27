use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn functions_are_instances_of_function_across_function_kinds() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      function ordinary() {}
      var arrow = () => {};
      var asyncArrow = async () => {};
      var bound = ordinary.bind(null);
      var methodObject = {method() {}};
      check(ordinary instanceof Function, 'ordinary function');
      check(arrow instanceof Function, 'arrow function');
      check(asyncArrow instanceof Function, 'async arrow function');
      check(bound instanceof Function, 'bound function');
      check(methodObject.method instanceof Function, 'method function');
      check(Promise.prototype.then instanceof Function, 'Promise.then builtin');
      check(Promise.prototype.catch instanceof Function, 'Promise.catch builtin');
      check(Function instanceof Function, 'Function constructor');
      check(!(Function.prototype instanceof Function), 'Function.prototype own prototype');
      print('function instanceof Function ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "function instanceof Function ok\n"
    );
}
