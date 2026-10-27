use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn all_settled_tracks_each_input_and_uses_generic_constructor_protocol() {
    let source = r#"
      function check(ok, label) { if (!ok) throw new Error('Promise.allSettled: ' + label); }
      var method = Promise.allSettled;
      check(typeof method === 'function' && method.name === 'allSettled' && method.length === 1, 'metadata');
      var descriptor = Object.getOwnPropertyDescriptor(Promise, 'allSettled');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'property descriptor');
      check(!Object.prototype.hasOwnProperty.call(method, 'prototype') &&
            Object.getOwnPropertyNames(method).join(',') === 'length,name', 'builtin function properties');
      var methodConstructed = false;
      try { new method(function () {}); } catch (error) { methodConstructed = error instanceof TypeError; }
      check(methodConstructed, 'static method is not a constructor');
      check(method.call(Promise, [Promise.resolve(1), Promise.reject('bad'), 3]) instanceof Promise, 'result promise');

      var finished = 0;
      function done() { if (++finished === 8) print('Promise.allSettled ok'); }
      Promise.allSettled([Promise.resolve(1), Promise.reject('bad'), 3]).then(function (results) {
        check(results.length === 3, 'result length');
        check(results[0].status === 'fulfilled' && results[0].value === 1, 'fulfilled result');
        check(results[1].status === 'rejected' && results[1].reason === 'bad', 'rejected result');
        check(results[2].status === 'fulfilled' && results[2].value === 3, 'plain value');
        check(Object.keys(results[0]).join(',') === 'status,value' && !('reason' in results[0]), 'fulfilled shape');
        check(Object.keys(results[1]).join(',') === 'status,reason' && !('value' in results[1]), 'rejected shape');
        done();
      });
      var fulfillFirst, rejectSecond;
      var pendingFirst = new Promise(function (resolve) { fulfillFirst = resolve; });
      var pendingSecond = new Promise(function (resolve, reject) { rejectSecond = reject; });
      Promise.allSettled([pendingFirst, pendingSecond]).then(function (results) {
        check(results[0].status === 'fulfilled' && results[0].value === 'first' &&
              results[1].status === 'rejected' && results[1].reason === 'second', 'input order');
        done();
      });
      rejectSecond('second'); fulfillFirst('first');

      var resolveGets = 0, resolveCalls = 0, customResult, elementCallbacks = [];
      function Custom(executor) {
        this.tag = 'custom';
        executor(function (value) { customResult = value; }, function (error) { throw error; });
      }
      Object.defineProperty(Custom, 'resolve', { get: function () {
        resolveGets++;
        return function (value) {
          check(this === Custom, 'resolve receiver');
          resolveCalls++;
          return { then: function (ok, bad) {
          elementCallbacks.push(ok, bad); ok(value); bad('ignored'); ok('ignored again');
          } };
        };
      }});
      var custom = method.call(Custom, [7, 8]);
      check(custom instanceof Custom && custom.tag === 'custom' && resolveGets === 1 && resolveCalls === 2,
            'generic constructor and per-element resolve lookup');
      check(customResult.length === 2 && customResult[0].status === 'fulfilled' && customResult[0].value === 7 &&
            customResult[1].status === 'fulfilled' && customResult[1].value === 8, 'already-called guards');
      var resolveElement = elementCallbacks[0], rejectElement = elementCallbacks[1], constructFailed = false;
      check(resolveElement.length === 1 && resolveElement.name === '' && rejectElement.length === 1 && rejectElement.name === '', 'element callback metadata');
      check(!Object.prototype.hasOwnProperty.call(resolveElement, 'prototype') &&
            !Object.prototype.hasOwnProperty.call(rejectElement, 'prototype') &&
            Object.keys(resolveElement).length === 0 && Object.isExtensible(resolveElement) &&
            Object.isExtensible(rejectElement), 'element callback properties');
      check(Object.getOwnPropertyNames(resolveElement).join(',') === 'length,name', 'element callback property order');
      var resolveLength = Object.getOwnPropertyDescriptor(resolveElement, 'length');
      var resolveName = Object.getOwnPropertyDescriptor(resolveElement, 'name');
      check(resolveLength.value === 1 && !resolveLength.writable && !resolveLength.enumerable && resolveLength.configurable &&
            resolveName.value === '' && !resolveName.writable && !resolveName.enumerable && resolveName.configurable,
            'element callback builtin property attributes');
      try { new resolveElement(); } catch (error) { constructFailed = error instanceof TypeError; }
      check(constructFailed, 'element callbacks are not constructors');
      resolveElement('late'); rejectElement('late');
      check(customResult[0].value === 7 && customResult[0].status === 'fulfilled', 'late element callbacks are ignored');

      var closed = 0, iterator = {
        next: function () { return { value: 1, done: false }; },
        return: function () { closed++; return {}; }
      };
      var iterable = {}; iterable[Symbol.iterator] = function () { return iterator; };
      var originalResolve = Promise.resolve, marker = {};
      Promise.resolve = function () { throw marker; };
      var failed = method.call(Promise, iterable);
      Promise.resolve = originalResolve;
      failed.then(function () { throw new Error('expected rejection'); }, function (error) {
        check(error === marker && closed === 1, 'iterator close and aggregate rejection');
        done();
      });

      var resolveGetterMarker = {}, iteratorReads = 0, resolveGetterIterable = {};
      Object.defineProperty(resolveGetterIterable, Symbol.iterator, { get: function () {
        iteratorReads++;
        return function () { return { next: function () { return { done: true }; } }; };
      }});
      Object.defineProperty(Promise, 'resolve', { configurable: true, get: function () { throw resolveGetterMarker; } });
      var resolveGetterFailed = method.call(Promise, resolveGetterIterable);
      Object.defineProperty(Promise, 'resolve', { value: originalResolve, writable: true, configurable: true });
      resolveGetterFailed.then(function () { throw new Error('expected rejection'); }, function (error) {
        check(error === resolveGetterMarker && iteratorReads === 0, 'resolve getter error rejects before iterator access');
        done();
      });

      var thenClosed = 0, thenMarker = {}, thenPromise = new Promise(function () {}), thenIterator = {
        next: function () { return { value: thenPromise, done: false }; },
        return: function () { thenClosed++; return {}; }
      };
      var thenIterable = {}; thenIterable[Symbol.iterator] = function () { return thenIterator; };
      Object.defineProperty(thenPromise, 'then', { get: function () { throw thenMarker; } });
      var thenFailed = method.call(Promise, thenIterable);
      thenFailed.then(function () { throw new Error('expected rejection'); }, function (error) {
        check(error === thenMarker && thenClosed === 1, 'then getter closes iterator and rejects aggregate');
        done();
      });

      method.call(Promise, []).then(function (empty) {
        check(empty.length === 0, 'empty iterable'); done();
      });
      method.call(Promise, null).then(function () { throw new Error('expected rejection'); }, function (error) {
        check(error instanceof TypeError, 'invalid iterable rejection'); done();
      });
      var setterCalls = 0;
      Object.defineProperty(Array.prototype, '0', { configurable: true, set: function () { setterCalls++; } });
      Promise.allSettled([Promise.resolve('safe')]).then(function (values) {
        delete Array.prototype[0];
        check(setterCalls === 0 && Object.prototype.hasOwnProperty.call(values, '0') &&
              values[0].status === 'fulfilled', 'result creation bypasses inherited array setters');
        done();
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Promise.allSettled ok\n"
    );
}
