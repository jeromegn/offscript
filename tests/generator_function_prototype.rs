use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn generator_function_and_generator_prototype_intrinsics() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      function* first() { yield 1; }
      function* second() { yield 2; }

      var generatorFunctionPrototype = Object.getPrototypeOf(first);
      var generatorPrototype = generatorFunctionPrototype.prototype;
      check(generatorFunctionPrototype === Object.getPrototypeOf(second),
        'generator functions share their intrinsic prototype');
      check(generatorFunctionPrototype !== Function.prototype &&
        Object.getPrototypeOf(generatorFunctionPrototype) === Function.prototype,
        'generator function prototype inherits from Function.prototype');
      check(generatorPrototype === Object.getPrototypeOf(first.prototype),
        'generator function prototype exposes the shared generator prototype');
      check(Object.getPrototypeOf(first.prototype) === generatorPrototype,
        'each generator function prototype inherits from GeneratorPrototype');
      check(Object.getPrototypeOf(first()) === first.prototype,
        'generator instances use their function prototype');
      check(generatorPrototype.constructor === generatorFunctionPrototype,
        'GeneratorPrototype constructor points to GeneratorFunction.prototype');

      var constructorDescriptor = Object.getOwnPropertyDescriptor(
        generatorFunctionPrototype, 'constructor');
      var prototypeDescriptor = Object.getOwnPropertyDescriptor(
        generatorFunctionPrototype, 'prototype');
      var generatorConstructorDescriptor = Object.getOwnPropertyDescriptor(
        generatorPrototype, 'constructor');
      var generatorFunctionConstructor = constructorDescriptor.value;
      var generatorFunctionPrototypeDescriptor = Object.getOwnPropertyDescriptor(
        generatorFunctionConstructor, 'prototype');
      check(constructorDescriptor.value.prototype === generatorFunctionPrototype &&
        constructorDescriptor.writable === false &&
        constructorDescriptor.enumerable === false &&
        constructorDescriptor.configurable === true,
        'GeneratorFunction constructor descriptor');
      check(prototypeDescriptor.value === generatorPrototype &&
        prototypeDescriptor.writable === false &&
        prototypeDescriptor.enumerable === false &&
        prototypeDescriptor.configurable === true,
        'GeneratorFunction.prototype descriptor');
      check(generatorConstructorDescriptor.value === generatorFunctionPrototype &&
        generatorConstructorDescriptor.writable === false &&
        generatorConstructorDescriptor.enumerable === false &&
        generatorConstructorDescriptor.configurable === true,
        'GeneratorPrototype.constructor descriptor');
      check(generatorFunctionConstructor.name === 'GeneratorFunction' &&
        generatorFunctionConstructor.length === 1 &&
        generatorFunctionPrototypeDescriptor.value === generatorFunctionPrototype &&
        generatorFunctionPrototypeDescriptor.writable === false &&
        generatorFunctionPrototypeDescriptor.enumerable === false &&
        generatorFunctionPrototypeDescriptor.configurable === false,
        'GeneratorFunction constructor metadata and prototype descriptor');
      var returnDescriptor = Object.getOwnPropertyDescriptor(generatorPrototype, 'return');
      var throwDescriptor = Object.getOwnPropertyDescriptor(generatorPrototype, 'throw');
      check(returnDescriptor.writable === true && returnDescriptor.enumerable === false &&
        returnDescriptor.configurable === true, 'return descriptor');
      check(throwDescriptor.writable === true && throwDescriptor.enumerable === false &&
        throwDescriptor.configurable === true, 'throw descriptor');
      check(returnDescriptor.value.name === 'return' && throwDescriptor.value.length === 1,
        'return and throw function metadata');
      check(!Object.prototype.hasOwnProperty.call(first.prototype, 'constructor'),
        'generator function prototype does not own a constructor');
      var ownPrototypeDescriptor = Object.getOwnPropertyDescriptor(first, 'prototype');
      check(ownPrototypeDescriptor.writable === true &&
        ownPrototypeDescriptor.enumerable === false &&
        ownPrototypeDescriptor.configurable === false,
        'generator function own prototype descriptor');

      var originalReturn = generatorPrototype.return;
      var calls = 0;
      generatorPrototype.return = function(value) { calls++; return { value: value, done: true }; };
      var customReturn = first().return(9);
      check(calls === 1 && customReturn.value === 9 && customReturn.done,
        'mutating shared GeneratorPrototype method is observed');
      generatorPrototype.return = originalReturn;

      var replacementPrototype = { marker: 42 };
      first.prototype = replacementPrototype;
      check(Object.getPrototypeOf(first()) === replacementPrototype,
        'reassigned function prototype applies to new generators');
      first.prototype = 1;
      check(Object.getPrototypeOf(first()) === generatorPrototype,
        'non-object function prototype falls back to GeneratorPrototype');

      var nested;
      function* inner() { yield 'inner'; }
      function* outer(value = inner()) { nested = value; yield 'outer'; }
      var innerPrototype = Object.create(generatorPrototype);
      var outerPrototype = Object.create(generatorPrototype);
      inner.prototype = innerPrototype;
      outer.prototype = outerPrototype;
      var outerIterator = outer();
      outerIterator.next();
      check(Object.getPrototypeOf(outerIterator) === outerPrototype &&
        Object.getPrototypeOf(nested) === innerPrototype,
        'nested generator invocation restores the outer prototype context');
      console.log('generator function prototype intrinsics ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator function prototype intrinsics ok\n"
    );
}
