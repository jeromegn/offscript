use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn reflect_own_keys_returns_ordered_string_and_symbol_keys() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var firstSymbol = Symbol('first');
      var secondSymbol = Symbol('second');
      var object = { 2: 'two', 1: 'one', name: 'value' };
      Object.defineProperty(object, 'hidden', { value: 7, enumerable: false });
      object[firstSymbol] = 1;
      object[secondSymbol] = 2;

      var keys = Reflect.ownKeys(object);
      check(keys.length === 6, 'all own keys are returned');
      check(keys[0] === '1' && keys[1] === '2', 'array-index keys come first in numeric order');
      check(keys[2] === 'name' && keys[3] === 'hidden', 'remaining string keys preserve insertion order');
      check(keys[4] === firstSymbol && keys[5] === secondSymbol, 'symbols follow strings in insertion order');

      var arrayKeys = Reflect.ownKeys([10, 20]);
      check(arrayKeys.length === 3 && arrayKeys[0] === '0' && arrayKeys[1] === '1' && arrayKeys[2] === 'length', 'array indices and length are included');

      var boxedStringKeys = Reflect.ownKeys(new String('ab'));
      check(boxedStringKeys.length === 3 && boxedStringKeys[0] === '0' && boxedStringKeys[1] === '1' && boxedStringKeys[2] === 'length', 'string wrapper indices and length are included');

      var byteViewKeys = Reflect.ownKeys(new Uint8Array([3, 4]));
      check(byteViewKeys.length === 2 && byteViewKeys[0] === '0' && byteViewKeys[1] === '1', 'Uint8Array indexed keys are included');
      var wideViewKeys = Reflect.ownKeys(new Uint16Array([5, 6]));
      check(wideViewKeys.length === 2 && wideViewKeys[0] === '0' && wideViewKeys[1] === '1', 'other typed-array views use their shared indexed-key path');

      var originalKeys = Object.keys;
      var originalNames = Object.getOwnPropertyNames;
      var originalSymbols = Object.getOwnPropertySymbols;
      Object.keys = function () { throw new Error('poisoned Object.keys'); };
      Object.getOwnPropertyNames = function () { throw new Error('poisoned getOwnPropertyNames'); };
      Object.getOwnPropertySymbols = function () { throw new Error('poisoned getOwnPropertySymbols'); };
      var poisonSafe = false;
      try {
        var poisonResult = Reflect.ownKeys(object);
        poisonSafe = poisonResult.length === 6 && poisonResult[4] === firstSymbol;
      } finally {
        Object.keys = originalKeys;
        Object.getOwnPropertyNames = originalNames;
        Object.getOwnPropertySymbols = originalSymbols;
      }
      check(poisonSafe, 'own key collection uses internal operations');

      var invalidTarget = false;
      try { Reflect.ownKeys(1); } catch (error) { invalidTarget = error.name === 'TypeError'; }
      check(invalidTarget, 'Reflect.ownKeys rejects primitive targets');
      var missingTarget = false;
      try { Reflect.ownKeys(); } catch (error) { missingTarget = error.name === 'TypeError'; }
      check(missingTarget, 'Reflect.ownKeys rejects a missing target');

      var descriptor = Object.getOwnPropertyDescriptor(Reflect, 'ownKeys');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'Reflect.ownKeys property descriptor');
      check(Reflect.ownKeys.name === 'ownKeys' && Reflect.ownKeys.length === 1, 'Reflect.ownKeys function metadata');
      var constructorRejected = false;
      try { new Reflect.ownKeys(object); } catch (error) { constructorRejected = error.name === 'TypeError'; }
      check(constructorRejected, 'Reflect.ownKeys is not constructible');

      console.log('Reflect.ownKeys ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Reflect.ownKeys ok\n"
    );
}
