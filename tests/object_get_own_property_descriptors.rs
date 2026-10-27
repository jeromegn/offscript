use ferroscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn object_get_own_property_descriptors_reflects_all_own_keys() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('Object.getOwnPropertyDescriptors: ' + label); }
      function throwsTypeError(fn) { try { fn(); } catch (error) { return error instanceof TypeError; } return false; }

      var method = Object.getOwnPropertyDescriptors;
      check(typeof method === 'function', 'exists');
      check(method.name === 'getOwnPropertyDescriptors' && method.length === 1, 'metadata');
      check(!Object.prototype.hasOwnProperty.call(method, 'prototype'), 'not constructible');
      var methodDescriptor = Object.getOwnPropertyDescriptor(Object, 'getOwnPropertyDescriptors');
      check(methodDescriptor.writable && !methodDescriptor.enumerable && methodDescriptor.configurable, 'method descriptor');
      check(throwsTypeError(function () { new method({}); }), 'constructor rejection');
      check(throwsTypeError(function () { method(null); }) && throwsTypeError(function () { method(undefined); }), 'nullish arguments');

      var symbol = Symbol('descriptor-key'), reads = 0, inherited = { inherited: 1 };
      var target = Object.create(inherited);
      target[10] = 'ten'; target[2] = 'two'; target.visible = 3;
      Object.defineProperty(target, 'hidden', { value: 4, enumerable: false, writable: false, configurable: true });
      Object.defineProperty(target, 'accessor', { get: function () { reads++; return 5; }, enumerable: true, configurable: false });
      target[symbol] = 6;
      Object.defineProperty(target, '__proto__', { value: 7, enumerable: true, configurable: true });

      var descriptors = method(target);
      check(reads === 0, 'does not invoke accessors');
      check(Object.getPrototypeOf(descriptors) === Object.prototype, 'ordinary result');
      check(Object.keys(descriptors).join(',') === '2,10,visible,hidden,accessor,__proto__', 'string key ordering and coverage');
      check(!Object.prototype.hasOwnProperty.call(descriptors, 'inherited'), 'excludes inherited keys');
      check(descriptors[2].value === 'two' && descriptors[2].writable && descriptors[2].enumerable && descriptors[2].configurable, 'data descriptor');
      check(descriptors.hidden.value === 4 && !descriptors.hidden.enumerable && !descriptors.hidden.writable, 'non-enumerable descriptor');
      check(descriptors.accessor.get === Object.getOwnPropertyDescriptor(target, 'accessor').get && descriptors.accessor.enumerable && !descriptors.accessor.configurable, 'accessor descriptor');
      check(descriptors[symbol].value === 6 && descriptors[symbol].enumerable, 'symbol descriptor');
      check(Object.prototype.hasOwnProperty.call(descriptors, '__proto__') && descriptors.__proto__.value === 7, 'safe __proto__ property');
      check(Object.keys(descriptors.accessor).join(',') === 'get,set,enumerable,configurable', 'accessor descriptor shape');

      var stringDescriptors = method('ab');
      check(stringDescriptors[0].value === 'a' && stringDescriptors[1].value === 'b', 'boxed string index descriptors');
      check(stringDescriptors.length.value === 2 && !stringDescriptors.length.enumerable, 'boxed string length descriptor');
      check(Object.keys(method(3)).length === 0, 'number primitive has no own keys');

      var array = [8, 9];
      Object.defineProperty(array, 'length', { writable: false });
      var arrayDescriptors = method(array);
      check(arrayDescriptors[0].value === 8 && arrayDescriptors[1].value === 9, 'dense array element descriptors');
      check(arrayDescriptors.length.value === 2 && !arrayDescriptors.length.writable && !arrayDescriptors.length.enumerable && !arrayDescriptors.length.configurable,
        'array length descriptor');

      var typed = new Uint8Array([12, 34]);
      var typedSymbol = Symbol('typed-key');
      typed[typedSymbol] = 56;
      var typedDescriptors = method(typed);
      check(typedDescriptors[0].value === 12 && typedDescriptors[1].value === 34, 'typed array indexed descriptors');
      check(typedDescriptors[0].writable && typedDescriptors[0].enumerable && typedDescriptors[0].configurable,
        'typed array index attributes');
      check(typedDescriptors[typedSymbol].value === 56 && typedDescriptors[typedSymbol].enumerable,
        'typed array own symbol descriptor');
      check(!Object.prototype.hasOwnProperty.call(typedDescriptors, 'length'), 'typed array length is inherited');

      print('Object.getOwnPropertyDescriptors ok');
    "#;
    for optimized in [false, true] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_lookups: optimized,
                optimize_call_arguments: optimized,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "Object.getOwnPropertyDescriptors ok\n",
            "optimized={optimized}"
        );
    }
}
