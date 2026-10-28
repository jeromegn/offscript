use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_with_follows_generic_copying_semantics() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('Array.with: ' + label); }
      var withValue = Array.prototype.with;
      check(withValue.length === 2 && withValue.name === 'with', 'builtin metadata');
      check(!Object.prototype.hasOwnProperty.call(withValue, 'prototype'), 'with nonconstructible');
      function throwsType(callback) { try { callback(); } catch (error) { return error instanceof TypeError; } return false; }
      check(throwsType(function () { new withValue(0, 1); }), 'builtin method rejects construction');
      var sparse = [1, , 3];
      var replaced = sparse.with(-1, 9);
      check(replaced.length === 3 && replaced[0] === 1 && replaced[1] === undefined && replaced[2] === 9,
        'with supports negative indices and materializes holes');
      check(sparse[2] === 3 && !Object.prototype.hasOwnProperty.call(sparse, '1'), 'source is unchanged');
      var speciesCalls = 0;
      var speciesSource = [4, 5];
      speciesSource.constructor = {get [Symbol.species]() { speciesCalls++; throw new Error('species consulted'); }};
      check(speciesSource.with(0, 8).join(',') === '8,5' && speciesCalls === 0, 'with ignores species');
      var SavedArray = Array;
      var SavedToObject = JAWSM.ToObject, SavedLengthOfArrayLike = JAWSM.LengthOfArrayLike;
      var SavedDefineArrayDataProperty = __es.define_array_data_property;
      try {
        Array = function () { throw new Error('mutated Array constructor called'); };
        JAWSM.ToObject = JAWSM.LengthOfArrayLike = __es.define_array_data_property = function () {
          throw new Error('mutated runtime helper called');
        };
        var withWhileMutated = [6, 7].with(1, 9);
        check(SavedArray.isArray(withWhileMutated) && withWhileMutated.length === 2 &&
          withWhileMutated[0] === 6 && withWhileMutated[1] === 9,
          'with uses captured Array and runtime helpers');
      } finally {
        Array = SavedArray;
        JAWSM.ToObject = SavedToObject;
        JAWSM.LengthOfArrayLike = SavedLengthOfArrayLike;
        __es.define_array_data_property = SavedDefineArrayDataProperty;
      }
      var reads = [];
      var generic = {get length() { reads.push('length'); return 3; }, get 0() { reads.push(0); return 'a'; }, get 1() { reads.push(1); return 'b'; }, get 2() { reads.push(2); return 'c'; }};
      var genericWith = withValue.call(generic, {valueOf: function () { reads.push('index'); return 1.9; }}, 'x');
      check(genericWith.join('') === 'axc' && reads.join(',') === 'length,index,0,2', 'with reads length before index coercion and skips replaced source index');
      check([1, 2].with(-0, 8)[0] === 8 && [1, 2].with(NaN, 7)[0] === 7, 'negative zero and NaN indices');
      function throwsRange(callback) { try { callback(); } catch (error) { return error instanceof RangeError; } return false; }
      check(throwsRange(function () { [1].with(1, 2); }) && throwsRange(function () { [1].with(-2, 2); }), 'out of range throws');
      check(throwsType(function () { withValue.call(undefined, 0, 1); }), 'nullish receiver throws');
      var setterCalls = 0, prior = Object.getOwnPropertyDescriptor(Array.prototype, '0');
      try {
        Object.defineProperty(Array.prototype, '0', {configurable: true, set: function () { setterCalls++; }});
        var setterSafe = [1, 2].with(1, 3);
        check(setterSafe[0] === 1 && setterSafe[1] === 3 && setterCalls === 0, 'fresh writes bypass inherited setters');
      } finally {
        if (prior) Object.defineProperty(Array.prototype, '0', prior); else delete Array.prototype[0];
      }
      console.log('array with ok');
    "#;
    let artifact = compile_javascript(source).expect("compile JavaScript");
    assert_eq!(execute_javascript(&artifact.wasm).expect("execute JavaScript"), "array with ok\n");
}
