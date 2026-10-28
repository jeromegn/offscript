use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_flat_preserves_sparse_generic_species_and_property_semantics() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('Array.flat: ' + label); }
      var flat = Array.prototype.flat;
      function throwsTypeError(callback) { try { callback(); } catch (error) { return error instanceof TypeError; } return false; }
      check(flat.length === 0 && flat.name === 'flat', 'builtin metadata');
      check(!Object.prototype.hasOwnProperty.call(flat, 'prototype'), 'nonconstructible builtin has no prototype');
      check(throwsTypeError(function () { new flat(); }), 'constructor call rejected');
      check(throwsTypeError(function () { flat.call(null); }) &&
        throwsTypeError(function () { flat.call(undefined); }), 'nullish receivers throw');
      var nested = [1, , [2, , [3]], 4];
      var one = nested.flat();
      check(one.length === 4 && one[0] === 1 && one[1] === 2 && Array.isArray(one[2]) && one[2][0] === 3 && one[3] === 4,
        'default depth and nested sparse arrays');
      var all = nested.flat(Infinity);
      check(all.length === 4 && all.join(',') === '1,2,3,4', 'infinite depth');
      check([1, [2]].flat(-1).length === 2, 'negative depth');
      var arrayLike = {0: [1, [2]], 2: 3, length: 3};
      var generic = flat.call(arrayLike, 2);
      check(Array.isArray(generic) && generic.join(',') === '1,2,3', 'generic source and holes');
      var speciesResult;
      function Custom(length) { this.createdWith = length; speciesResult = this; }
      var speciesSource = [[8]];
      speciesSource.constructor = { [Symbol.species]: Custom };
      check(flat.call(speciesSource).length === undefined, 'species result is returned');
      check(speciesResult.createdWith === 0 && speciesResult[0] === 8, 'species creation');
      if (typeof Proxy === 'function') {
        var reentrantDescriptorValue;
        var proxyTarget = new Proxy({}, { defineProperty: function (target, key, descriptor) {
          [9].flat();
          reentrantDescriptorValue = descriptor.value;
          return true;
        }});
        var reentrantSource = [4];
        reentrantSource.constructor = { [Symbol.species]: function () { return proxyTarget; } };
        flat.call(reentrantSource);
        check(reentrantDescriptorValue === 4, 'nested flat during a species proxy write preserves the outer descriptor');
      }
      var setterCalls = 0, prior = Object.getOwnPropertyDescriptor(Array.prototype, '0');
      try {
        Object.defineProperty(Array.prototype, '0', { configurable: true, set: function () { setterCalls++; } });
        var result = [1, [2]].flat();
        check(result[0] === 1 && result[1] === 2 && setterCalls === 0, 'data properties bypass inherited setters');
      } finally {
        if (prior) Object.defineProperty(Array.prototype, '0', prior); else delete Array.prototype[0];
      }
      var coercions = 0;
      [1, [2]].flat({ valueOf: function () { coercions++; return 1; } });
      check(coercions === 1, 'depth converted once');
      var savedObject = Object, savedFloor = Math.floor, savedCeil = Math.ceil;
      try {
        Object = function () { throw new Error('mutated Object called'); };
        Math.floor = Math.ceil = function () { throw new Error('mutated Math called'); };
        var stable = flat.call([1, [2]], { valueOf: function () { return 1.8; } });
        check(stable.length === 2 && stable[0] === 1 && stable[1] === 2,
          'captured Object and Math intrinsics survive global mutation');
      } finally {
        Object = savedObject;
        Math.floor = savedFloor;
        Math.ceil = savedCeil;
      }
      var priorFlatObject = globalThis.__fsFlatObject;
      var priorFlatFloor = globalThis.__fsFlatFloor;
      var priorFlatIsObject = globalThis.__fsFlatIsObject;
      var priorFlatDescriptor = globalThis.__fsFlatDataDescriptor;
      try {
        globalThis.__fsFlatObject = function () { throw new Error('leaked flat Object'); };
        globalThis.__fsFlatFloor = function () { throw new Error('leaked flat floor'); };
        globalThis.__fsFlatIsObject = function () { throw new Error('leaked flat object check'); };
        globalThis.__fsFlatDataDescriptor = { value: 'corrupted' };
        var isolated = flat.call([1, [2]], 1.8);
        check(isolated.length === 2 && isolated[0] === 1 && isolated[1] === 2,
          'flat helpers and descriptor are private closure state');
      } finally {
        if (priorFlatObject === undefined) delete globalThis.__fsFlatObject; else globalThis.__fsFlatObject = priorFlatObject;
        if (priorFlatFloor === undefined) delete globalThis.__fsFlatFloor; else globalThis.__fsFlatFloor = priorFlatFloor;
        if (priorFlatIsObject === undefined) delete globalThis.__fsFlatIsObject; else globalThis.__fsFlatIsObject = priorFlatIsObject;
        if (priorFlatDescriptor === undefined) delete globalThis.__fsFlatDataDescriptor; else globalThis.__fsFlatDataDescriptor = priorFlatDescriptor;
      }
      var IntrinsicTypeError = TypeError;
      var invalidSpecies = [];
      invalidSpecies.constructor = { [Symbol.species]: 1 };
      var intrinsicErrorThrown = false;
      try {
        TypeError = function ReplacedTypeError() {};
        flat.call(invalidSpecies);
      } catch (error) { intrinsicErrorThrown = error instanceof IntrinsicTypeError; }
      finally { TypeError = IntrinsicTypeError; }
      check(intrinsicErrorThrown, 'species errors use captured TypeError intrinsic');
      print('Array.flat ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Array.flat ok\n"
    );
}
