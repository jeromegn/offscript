use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn reflect_get_prototype_of_validates_and_returns_internal_prototype() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }

      var prototype = { inherited: 17 };
      var object = Object.create(prototype);
      check(Reflect.getPrototypeOf(object) === prototype, 'returns the current object prototype');
      check(Reflect.getPrototypeOf(object).inherited === 17, 'prototype chain remains observable');
      check(Reflect.getPrototypeOf(Object.create(null)) === null, 'exposes a null prototype');
      check(Reflect.getPrototypeOf([]) === Object.getPrototypeOf([]), 'handles arrays');
      function F() {}
      check(Reflect.getPrototypeOf(F) === Object.getPrototypeOf(F), 'handles functions');
      check(Reflect.getPrototypeOf(Promise.resolve(1)) === Promise.prototype, 'handles promises');
      check(Reflect.getPrototypeOf(new Number(1)) === Number.prototype, 'handles boxed primitives');
      check(Reflect.getPrototypeOf(Object(1n)) === BigInt.prototype, 'handles boxed BigInts');
      check(Reflect.getPrototypeOf(globalThis) === Object.getPrototypeOf(globalThis), 'handles globalThis');
      var replacement = {};
      check(Reflect.setPrototypeOf(object, replacement) &&
        Reflect.getPrototypeOf(object) === replacement, 'observes prototype changes');

      var values = [undefined, null, 1, 'x', true, Symbol('s')];
      for (var i = 0; i < values.length; i++) {
        var rejected = false;
        try { Reflect.getPrototypeOf(values[i]); }
        catch (error) { rejected = error instanceof TypeError; }
        check(rejected, 'rejects primitive targets');
      }
      var missingRejected = false;
      try { Reflect.getPrototypeOf(); }
      catch (error) { missingRejected = error instanceof TypeError; }
      check(missingRejected, 'rejects a missing target');

      var descriptor = Object.getOwnPropertyDescriptor(Reflect, 'getPrototypeOf');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable,
        'has the Reflect builtin descriptor');
      check(Reflect.getPrototypeOf.name === 'getPrototypeOf' && Reflect.getPrototypeOf.length === 1,
        'has builtin name and length');
      var constructRejected = false;
      try { new Reflect.getPrototypeOf(object); }
      catch (error) { constructRejected = error instanceof TypeError; }
      check(constructRejected, 'is not constructible');

      print('Reflect.getPrototypeOf ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Reflect.getPrototypeOf ok\n"
    );
}
