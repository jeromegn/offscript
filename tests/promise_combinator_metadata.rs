use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn promise_all_and_race_are_nonconstructible_static_builtins() {
    let source = r#"
      var methods = [Promise.all, Promise.race];
      var names = ['all', 'race'];
      for (var i = 0; i < methods.length; i++) {
        var method = methods[i], name = names[i];
        if (method.name !== name || method.length !== 1 ||
            Object.getOwnPropertyNames(method).join(',') !== 'length,name' ||
            Object.prototype.hasOwnProperty.call(method, 'prototype'))
          throw new Error(name + ' metadata');
        var length = Object.getOwnPropertyDescriptor(method, 'length');
        var nameDescriptor = Object.getOwnPropertyDescriptor(method, 'name');
        if (length.value !== 1 || length.writable || length.enumerable || !length.configurable ||
            nameDescriptor.value !== name || nameDescriptor.writable || nameDescriptor.enumerable || !nameDescriptor.configurable)
          throw new Error(name + ' descriptors');
        var error;
        try { new method(); } catch (e) { error = e; }
        if (!(error instanceof TypeError)) throw new Error(name + ' is constructible');
      }
      print('Promise combinator metadata ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise combinator metadata ok\n"
    );
}

#[test]
fn promise_all_result_ignores_inherited_numeric_setters() {
    let source = r#"
      var writes = 0, saved0 = Object.getOwnPropertyDescriptor(Array.prototype, '0');
      var saved1 = Object.getOwnPropertyDescriptor(Array.prototype, '1');
      Object.defineProperty(Array.prototype, '0', {configurable: true, set: function () { writes++; }});
      Object.defineProperty(Array.prototype, '1', {configurable: true, set: function () { writes++; }});
      Promise.all([Promise.resolve('first'), Promise.resolve('second')]).then(function (values) {
        if (writes !== 0 || values.length !== 2 || values[0] !== 'first' || values[1] !== 'second' ||
            !Object.prototype.hasOwnProperty.call(values, '0') || !Object.prototype.hasOwnProperty.call(values, '1'))
          throw new Error('Promise.all used inherited array setters');
        if (saved0) Object.defineProperty(Array.prototype, '0', saved0); else delete Array.prototype[0];
        if (saved1) Object.defineProperty(Array.prototype, '1', saved1); else delete Array.prototype[1];
        print('Promise.all result properties ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise.all result properties ok\n"
    );
}
