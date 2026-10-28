use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_flatmap_observes_species_callback_and_flattening_semantics() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Array.flatMap: ' + message); }
      function throwsTypeError(callback) { try { callback(); } catch (error) { return error instanceof TypeError; } return false; }
      var flatMap = Array.prototype.flatMap;
      check(flatMap.name === 'flatMap', 'builtin name metadata');
      check(flatMap.length === 1, 'builtin length metadata');
      check(!Object.prototype.hasOwnProperty.call(flatMap, 'prototype'), 'nonconstructible method has no prototype');
      check(throwsTypeError(function () { new flatMap(); }) &&
        throwsTypeError(function () { flatMap.call(null, function () {}); }), 'constructor and null receiver rejected');
      var invalidOrder = '';
      var invalidSource = { get length() { invalidOrder += 'l'; return 0; } };
      check(throwsTypeError(function () { flatMap.call(invalidSource, null); }) && invalidOrder === 'l',
        'length is read before mapper validation');

      var receiver = {}, callbackLog = [], callbackSource = [1, 2, 3];
      var mapped = callbackSource.flatMap(function (value, index, source) {
        check(this === receiver && source === callbackSource, 'callback receiver and source');
        callbackLog.push(value + ':' + index);
        return index === 1 ? [value, [value + 10]] : value;
      }, receiver);
      check(callbackLog.join(',') === '1:0,2:1,3:2' && mapped.length === 4 &&
        mapped[0] === 1 && mapped[1] === 2 && Array.isArray(mapped[2]) && mapped[2][0] === 12 && mapped[3] === 3,
        'maps in order and flattens exactly one level');

      var source = [10, , 30];
      Array.prototype[1] = 20;
      var sparseSeen = [];
      var inherited = flatMap.call(source, function (value, index, original) {
        sparseSeen.push(index);
        check(original === source, 'third callback argument is original source');
        return [value];
      });
      delete Array.prototype[1];
      check(sparseSeen.join(',') === '0,1,2' && inherited.join(',') === '10,20,30',
        'holes skip absent entries but include inherited indexed properties');

      var speciesResult, speciesLength;
      function Species(length) { speciesLength = length; speciesResult = []; return speciesResult; }
      var speciesSource = [1, 2];
      speciesSource.constructor = { [Symbol.species]: Species };
      check(flatMap.call(speciesSource, function (value) { return [value, value * 2]; }) === speciesResult &&
        speciesLength === 0 && speciesResult.join(',') === '1,2,2,4', 'species receives zero and its result is used');

      var inheritedSetterCalls = 0, exposedSpeciesTarget;
      var speciesPrototype = {};
      Object.defineProperty(speciesPrototype, '0', { configurable: true, set: function () { inheritedSetterCalls++; } });
      function ExposedSpecies() { exposedSpeciesTarget = Object.create(speciesPrototype); return exposedSpeciesTarget; }
      speciesSource.constructor = { [Symbol.species]: ExposedSpecies };
      var exposedResult = flatMap.call(speciesSource, function (value) {
        exposedSpeciesTarget.touchedByCallback = true;
        return [value];
      });
      check(exposedResult === exposedSpeciesTarget && exposedResult[0] === 1 && exposedResult[1] === 2 &&
        exposedResult.touchedByCallback && inheritedSetterCalls === 0,
        'custom species remains observable and uses setter-safe property definitions');

      if (typeof Proxy === 'function') {
        var reentrantValue, proxyTarget = new Proxy({}, { defineProperty: function (target, key, descriptor) {
          [9].flatMap(function (value) { return [value]; });
          reentrantValue = descriptor.value;
          return Reflect.defineProperty(target, key, descriptor);
        }});
        function ProxySpecies() { return proxyTarget; }
        var proxySource = [4];
        proxySource.constructor = { [Symbol.species]: ProxySpecies };
        check(flatMap.call(proxySource, function (value) { return [value]; }) === proxyTarget && reentrantValue === 4,
          'custom species proxy writes stay reentrant and retain the outer value');
      }

      var setterCalls = 0, prior = Object.getOwnPropertyDescriptor(Array.prototype, '0');
      try {
        Object.defineProperty(Array.prototype, '0', { configurable: true, set: function () { setterCalls++; } });
        var noSetter = [1, 2].flatMap(function (value) { return [value]; });
        check(noSetter[0] === 1 && noSetter[1] === 2 && setterCalls === 0, 'target writes create own data properties');
      } finally {
        if (prior) Object.defineProperty(Array.prototype, '0', prior); else delete Array.prototype[0];
      }

      var nested = 0;
      var outer = [1, 2].flatMap(function (value) {
        if (!nested++) check([value].flatMap(function (item) { return [item, item + 1]; }).length === 2,
          'nested flatMap completes');
        return [value];
      });
      check(outer.join(',') === '1,2', 'reentrant callbacks preserve outer traversal');

      var savedObject = Object, savedIsArray = Array.isArray, savedDefine = Object.defineProperty;
      var savedCall3 = __es.call3, savedFloor = Math.floor, savedCeil = Math.ceil;
      try {
        Object = function () { throw new Error('mutated Object called'); };
        Array.isArray = function () { throw new Error('mutated isArray called'); };
        Object.defineProperty = function () { throw new Error('mutated defineProperty called'); };
        __es.call3 = function () { throw new Error('mutated call3 called'); };
        Math.floor = Math.ceil = function () { throw new Error('mutated Math called'); };
        var safe = flatMap.call([1, 2], function (value) { return [value]; });
        check(safe.join(',') === '1,2', 'captured intrinsics survive guest mutation');
      } finally {
        Object = savedObject;
        Array.isArray = savedIsArray;
        Object.defineProperty = savedDefine;
        __es.call3 = savedCall3;
        Math.floor = savedFloor;
        Math.ceil = savedCeil;
      }
      check(Array.prototype.propertyIsEnumerable('flatMap') === false &&
        Object.prototype.hasOwnProperty.call(Array.prototype[Symbol.unscopables], 'flatMap'), 'prototype descriptor and unscopables');
      print('Array.flatMap ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Array.flatMap ok\n"
    );
}
