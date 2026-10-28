use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn any_resolves_first_fulfillment_and_aggregates_rejections_in_input_order() {
    let source = r#"
      function check(ok, label) { if (!ok) throw new Error('Promise.any: ' + label); }
      var method = Promise.any;
      check(typeof method === 'function' && method.name === 'any' && method.length === 1, 'metadata');
      var descriptor = Object.getOwnPropertyDescriptor(Promise, 'any');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'method descriptor');
      check(!Object.prototype.hasOwnProperty.call(method, 'prototype') &&
            Object.getOwnPropertyNames(method).join(',') === 'length,name', 'builtin function properties');
      var methodLength = Object.getOwnPropertyDescriptor(method, 'length');
      var methodName = Object.getOwnPropertyDescriptor(method, 'name');
      check(methodLength.value === 1 && !methodLength.writable && !methodLength.enumerable && methodLength.configurable &&
            methodName.value === 'any' && !methodName.writable && !methodName.enumerable && methodName.configurable,
            'builtin method property attributes');
      // Resolver metadata must erase a source-inferred name even when a
      // function's metadata map was materialized first.
      var reflectedResolver = function inferredResolver(reason) {};
      var originalName = Object.getOwnPropertyDescriptor(reflectedResolver, 'name');
      __es.promise_resolver(reflectedResolver);
      var reflectedName = Object.getOwnPropertyDescriptor(reflectedResolver, 'name');
      var reflectedLength = Object.getOwnPropertyDescriptor(reflectedResolver, 'length');
      check(reflectedName.value === '' && reflectedName.writable === originalName.writable &&
            reflectedName.enumerable === originalName.enumerable && reflectedName.configurable === originalName.configurable &&
            reflectedLength.value === 1 && !reflectedLength.writable && !reflectedLength.enumerable && reflectedLength.configurable &&
            Object.getOwnPropertyNames(reflectedResolver).join(',') === 'length,name' &&
            !Object.prototype.hasOwnProperty.call(reflectedResolver, 'prototype'),
            'resolver clears inferred name while preserving metadata descriptors');
      var methodConstructed = false;
      try { new method([]); } catch (error) { methodConstructed = error instanceof TypeError; }
      check(methodConstructed, 'static method is not a constructor');

      var resolveGetterError = {}, gotResolveError, getterReads = 0, iteratorReads = 0, resolveGetterIterable = {};
      function GetterFailure(executor) {
        executor(function () {}, function (error) { gotResolveError = error; });
      }
      Object.defineProperty(GetterFailure, 'resolve', { get: function () { getterReads++; throw resolveGetterError; } });
      Object.defineProperty(resolveGetterIterable, Symbol.iterator, { get: function () {
        iteratorReads++;
        return function () { return { next: function () { return { done: true }; } }; };
      }});
      method.call(GetterFailure, resolveGetterIterable);
      check(gotResolveError === resolveGetterError && getterReads === 1 && iteratorReads === 0,
            'resolve getter error rejects before iterator access');

      var finished = 0;
      function done() { if (++finished === 5) print('Promise.any ok'); }
      Promise.any([Promise.reject('first rejection'), Promise.resolve('winner'), 3]).then(function (value) {
        check(value === 'winner', 'first fulfillment'); done();
      }, function () { throw new Error('expected fulfillment'); });

      var rejectFirst, rejectSecond;
      var pendingFirst = new Promise(function (resolve, reject) { rejectFirst = reject; });
      var pendingSecond = new Promise(function (resolve, reject) { rejectSecond = reject; });
      Promise.any([pendingFirst, pendingSecond]).then(function () {
        throw new Error('expected AggregateError');
      }, function (error) {
        check(error instanceof AggregateError && error.errors.length === 2 &&
              error.errors[0] === 'first' && error.errors[1] === 'second', 'ordered AggregateError.errors');
        var errorDescriptor = Object.getOwnPropertyDescriptor(error, 'errors');
        check(errorDescriptor.writable && !errorDescriptor.enumerable && errorDescriptor.configurable,
              'AggregateError errors descriptor');
        done();
      });
      rejectSecond('second'); rejectFirst('first');

      var resolveGets = 0, resolveCalls = 0, customResolveFunction, customValue, customError, rejectElements = [];
      function Custom(executor) {
        customResolveFunction = function (value) { customValue = value; };
        executor(customResolveFunction, function (error) { customError = error; });
      }
      Object.defineProperty(Custom, 'resolve', { get: function () {
        resolveGets++;
        return function (value) {
          check(this === Custom, 'resolve receiver');
          resolveCalls++;
          return { then: function (onFulfilled, onRejected) {
            check(onFulfilled === customResolveFunction, 'capability resolve passed directly');
            rejectElements.push(onRejected);
            onRejected(value); onRejected('duplicate');
          } };
        };
      }});
      var custom = method.call(Custom, ['a', 'b']);
      check(custom instanceof Custom && resolveGets === 1 && resolveCalls === 2,
            'generic capability and captured resolve');
      check(customError instanceof AggregateError && customError.errors.join(',') === 'a,b',
            'custom constructor rejection');
      check(customValue === undefined, 'custom capability resolve remains unused after all rejections');
      var rejectElement = rejectElements[0], rejectConstructed = false;
      check(rejectElement.length === 1 && rejectElement.name === '' &&
            Object.getOwnPropertyNames(rejectElement).join(',') === 'length,name' &&
            !Object.prototype.hasOwnProperty.call(rejectElement, 'prototype') && Object.isExtensible(rejectElement),
            'reject element builtin metadata');
      var rejectLength = Object.getOwnPropertyDescriptor(rejectElement, 'length');
      var rejectName = Object.getOwnPropertyDescriptor(rejectElement, 'name');
      check(rejectLength.value === 1 && !rejectLength.writable && !rejectLength.enumerable && rejectLength.configurable &&
            rejectName.value === '' && !rejectName.writable && !rejectName.enumerable && rejectName.configurable,
            'reject element property attributes');
      try { new rejectElement(); } catch (error) { rejectConstructed = error instanceof TypeError; }
      check(rejectConstructed, 'reject element is not a constructor');

      method.call(Promise, []).then(function () { throw new Error('expected empty AggregateError'); }, function (error) {
        check(error instanceof AggregateError && error.errors.length === 0, 'empty iterable'); done();
      });

      var closed = 0, marker = {}, iterator = {
        next: function () { return { value: 1, done: false }; },
        return: function () { closed++; return {}; }
      };
      var iterable = {}; iterable[Symbol.iterator] = function () { return iterator; };
      var originalResolve = Promise.resolve;
      Promise.resolve = function () { throw marker; };
      var failed = method.call(Promise, iterable);
      Promise.resolve = originalResolve;
      failed.then(function () { throw new Error('expected rejection'); }, function (error) {
        check(error === marker && closed === 1, 'resolve error closes iterator'); done();
      });

      var thenClosed = 0, thenMarker = {}, input = new Promise(function () {}), thenIterator = {
        next: function () { return { value: input, done: false }; },
        return: function () { thenClosed++; return {}; }
      };
      var thenIterable = {}; thenIterable[Symbol.iterator] = function () { return thenIterator; };
      Object.defineProperty(input, 'then', { get: function () { throw thenMarker; } });
      method.call(Promise, thenIterable).then(function () { throw new Error('expected rejection'); }, function (error) {
        check(error === thenMarker && thenClosed === 1, 'then getter closes iterator'); done();
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise.any ok\n"
    );
}
