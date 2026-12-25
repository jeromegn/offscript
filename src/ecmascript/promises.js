// Promise states, reactions and the microtask queue are native (the promise
// core in vendor/jawsm/src/wasm.rs); this file keeps the public API and the
// observable slow paths. Every helper is local to the closure below, so none
// is a binding of the global scope or a property of globalThis. The microtask
// checkpoint `__fsDrain` is declared by the runtime (ecmascript::install).
// The global Promise is assigned with `var`, not declared as a function: the
// runtime preinstalls it as a built-in data property (writable, configurable,
// not enumerable), which a var keeps and a function declaration would
// redefine as enumerable and non-configurable (CreateGlobalFunctionBinding).
var Promise = (function () {
  // Promise reactions always run at a microtask checkpoint, including adoption.
  function Promise(executor) {
    if (!new.target) throw new TypeError('Promise constructor requires new');
    if (typeof executor !== 'function') throw new TypeError('Promise executor');
    // Brands this and calls the executor with native resolving functions:
    // anonymous built-ins of length 1 without [[Construct]].
    __es.promise_construct(this, executor);
  }
  // Keep the intrinsic identity independent of the mutable global binding.
  var __fsIntrinsicPromise = Promise;
  __es.promise_constructor(Promise);
  // The global Promise is this function: its name is "Promise" and its
  // prototype property is non-writable, as the Promise constructor requires.
  Object.defineProperty(Promise, 'name', {value: 'Promise', configurable: true});
  Object.defineProperty(Promise, 'prototype', {writable: false});
  var __fsSpeciesGetter = function () { 'use strict'; return this; };
  __es.promise_static_builtin(__fsSpeciesGetter);
  Object.defineProperty(__fsSpeciesGetter, 'length', {value: 0, configurable: true});
  Object.defineProperty(__fsSpeciesGetter, 'name', {value: 'get [Symbol.species]', configurable: true});
  Object.defineProperty(Promise, Symbol.species, {configurable: true, get: __fsSpeciesGetter});
  // Internal capabilities do not need an executor or two resolver closures.
  function __fsNewPromise() { return __es.promise_new(); }
  function __fsSettle(p, state, value) {
    if (state === 2) __es.promise_reject(p, value); else __es.promise_fulfill(p, value);
  }
  function __fsAdopt(p, value) { __es.promise_resolve(p, value); }
  // The intrinsic @@species; see __fsIteratorSymbol in iterables.js.
  var __fsSpeciesSymbol = Symbol.species;
  function __fsSpeciesConstructor(promise) {
    var C = promise.constructor;
    if (C === undefined) return __fsIntrinsicPromise;
    if (C === null || (typeof C !== 'object' && typeof C !== 'function'))
      throw new TypeError('Promise constructor must be an object');
    var S = C[__fsSpeciesSymbol];
    if (S === null || S === undefined) return __fsIntrinsicPromise;
    if (!__es.is_constructor(S)) throw new TypeError('Promise species must be a constructor');
    return S;
  }
  // Promise.prototype.then is native. Its fast path applies while the promise
  // protector holds; otherwise the species constructor decides here.
  function __fsThenSlow(promise, ok, bad) {
    var C = __fsSpeciesConstructor(promise);
    if (C === __fsIntrinsicPromise) {
      var child = __es.promise_new();
      __es.promise_perform_then(promise, ok, bad, child, undefined, undefined);
      return child;
    }
    var capability = __fsPromiseCapability(C);
    __es.promise_perform_then(promise, ok, bad, capability.promise, capability.resolve, capability.reject);
    return capability.promise;
  }
  var __fsThen = __es.promise_then;
  __es.promise_static_builtin(__fsThen);
  Object.defineProperty(__fsThen, 'length', {value: 2, configurable: true});
  Object.defineProperty(__fsThen, 'name', {value: 'then', configurable: true});
  Object.defineProperty(Promise.prototype, 'then', {writable: true, configurable: true, value: __fsThen});
  var __fsCatch = function (onRejected) {
    'use strict';
    return this.then(undefined, onRejected);
  };
  __es.promise_static_builtin(__fsCatch);
  Object.defineProperty(__fsCatch, 'length', {value: 1, configurable: true});
  Object.defineProperty(__fsCatch, 'name', {value: 'catch', configurable: true});
  Object.defineProperty(Promise.prototype, 'catch', {writable: true, configurable: true, value: __fsCatch});
  function __fsPromiseResolveForFinally(C, value) {
    // PromiseResolve is an abstract operation: it checks Promise identity and
    // otherwise creates a capability. It does not read the constructor's
    // public `resolve` property.
    return __es.call1(__fsPromiseResolve, C, value);
  }
  function __fsFinallyZeroCallback(fn) {
    __es.promise_finally_zero_callback(fn);
    return fn;
  }
  function __fsFinallyCallback(fn) {
    __es.promise_resolver(fn);
    return fn;
  }
  __es.promise_finally_slow(
    function (promise, value) {
      return promise.then(__fsFinallyZeroCallback(function () { return value; }));
    },
    function (promise, reason) {
      return promise.then(__fsFinallyZeroCallback(function () { throw reason; }));
    });
  var __fsFinally = function (onFinally) {
    'use strict';
    // Native while no lookup below can be observed. Otherwise nothing has
    // happened yet, and the general steps run.
    if (typeof onFinally === 'function') {
      var child = __es.promise_finally(this, onFinally);
      if (child !== undefined) return child;
    }
    if (this === null || (typeof this !== 'object' && typeof this !== 'function'))
      throw new TypeError('Promise.prototype.finally called on non-object');
    var C = __fsSpeciesConstructor(this);
    if (typeof onFinally !== 'function') return this.then(onFinally, onFinally);
    var thenFinally = __fsFinallyCallback(function (value) {
      var result = __es.call0(onFinally, undefined);
      var promise = __fsPromiseResolveForFinally(C, result);
      return promise.then(__fsFinallyZeroCallback(function () { return value; }));
    });
    var catchFinally = __fsFinallyCallback(function (reason) {
      var result = __es.call0(onFinally, undefined);
      var promise = __fsPromiseResolveForFinally(C, result);
      return promise.then(__fsFinallyZeroCallback(function () { throw reason; }));
    });
    return this.then(thenFinally, catchFinally);
  };
  __es.promise_static_builtin(__fsFinally);
  Object.defineProperty(__fsFinally, 'length', {value: 1, configurable: true});
  Object.defineProperty(__fsFinally, 'name', {value: 'finally', configurable: true});
  Object.defineProperty(Promise.prototype, 'finally', {writable: true, configurable: true, value: __fsFinally});
  var __fsPromiseResolve = function resolve(value) {
    'use strict';
    var C = this;
    if (C === null || (typeof C !== 'object' && typeof C !== 'function'))
      throw new TypeError('Promise.resolve receiver must be an object');
    if (C === __fsIntrinsicPromise) return __es.promise_resolve_intrinsic(value);
    if (__es.is_promise_object(value)) {
      var xConstructor = value.constructor;
      if (xConstructor === C) return value;
    }
    var capability = __fsPromiseCapability(C);
    __es.call1(capability.resolve, undefined, value);
    return capability.promise;
  };
  __es.promise_static_builtin(__fsPromiseResolve);
  Object.defineProperty(__fsPromiseResolve, 'length', {value: 1, configurable: true});
  Object.defineProperty(__fsPromiseResolve, 'name', {value: 'resolve', configurable: true});
  Object.defineProperty(Promise, 'resolve', {writable: true, configurable: true, value: __fsPromiseResolve});
  // Create the result through the receiver, including user-defined constructors.
  // Resolve and reject are captured once, just as NewPromiseCapability does.
  function __fsPromiseCapability(C) {
    var resolve, reject;
    var executor = function (accept, fail) {
      if (resolve !== undefined || reject !== undefined)
        throw new TypeError('Promise capability executor called twice');
      resolve = accept; reject = fail;
    };
    // GetCapabilitiesExecutor: length 2, empty name, no [[Construct]] or prototype.
    __es.promise_capability_executor(executor);
    var promise = new C(executor);
    if (typeof resolve !== 'function' || typeof reject !== 'function')
      throw new TypeError('Promise capability requires callable resolvers');
    return {promise: promise, resolve: resolve, reject: reject};
  }
  // Preserve the common intrinsic path without allocating a capability record or
  // executor closures. Custom constructors still receive the standard executor.
  Object.defineProperty(Promise, 'reject', {writable: true, configurable: true,
    value: function reject(reason) {
      'use strict';
      if (this === __fsIntrinsicPromise) {
        var p = __es.promise_new(); __es.promise_reject(p, reason); return p;
      }
      var capability = __fsPromiseCapability(this);
      __es.call1(capability.reject, undefined, reason);
      return capability.promise;
    }
  });
  Object.defineProperty(Promise, 'withResolvers', {writable: true, configurable: true,
    value: function withResolvers() {
      'use strict';
      return __fsPromiseCapability(this);
    }
  });
  var __fsPromiseTry = function (callback) {
    'use strict';
    var C = this;
    if (C === null || (typeof C !== 'object' && typeof C !== 'function'))
      throw new TypeError('Promise.try receiver must be an object');
    var value, rejected = false, reason;
    try {
      value = __es.promise_try_call(callback, undefined, arguments);
    } catch (error) {
      rejected = true;
      reason = error;
    }
    if (rejected) {
      var capability = __fsPromiseCapability(C);
      __es.call1(capability.reject, undefined, reason);
      return capability.promise;
    }
    return __es.call1(__fsPromiseResolve, C, value);
  };
  Object.defineProperty(Promise, 'try', {writable: true, configurable: true,
    value: __fsPromiseTry
  });
  __es.promise_static_builtin(Promise.reject);
  __es.promise_static_builtin(Promise.withResolvers);
  __es.promise_static_builtin(__fsPromiseTry);
  // These functions are installed once, so explicitly attach their builtin
  // metadata without adding work to individual calls or promise instances.
  Object.defineProperty(Promise.reject, 'length', {value: 1, configurable: true});
  Object.defineProperty(Promise.reject, 'name', {value: 'reject', configurable: true});
  Object.defineProperty(Promise.withResolvers, 'length', {value: 0, configurable: true});
  Object.defineProperty(Promise.withResolvers, 'name', {value: 'withResolvers', configurable: true});
  Object.defineProperty(__fsPromiseTry, 'length', {value: 1, configurable: true});
  Object.defineProperty(__fsPromiseTry, 'name', {value: 'try', configurable: true});
  function __fsPromiseResolveMethod(C) {
    var method = C.resolve;
    if (typeof method !== 'function') throw new TypeError('Promise resolve must be callable');
    return method;
  }
  // AggregateError normally copies its input iterable. Promise.any already owns
  // an ordered errors array, so pass a private empty iterable and install that
  // array directly to avoid a second O(n) copy after all inputs reject.
  var __fsMakeAggregateError = (function () {
    var Constructor = AggregateError;
    var done = {done: true};
    var iterator = {next: function () { return done; }};
    var emptyIterable = {};
    emptyIterable[Symbol.iterator] = function () { return iterator; };
    return function (errors) {
      var error = new Constructor(emptyIterable);
      error.errors = errors;
      return error;
    };
  })();
  Object.defineProperty(Promise, 'all', {writable: true, configurable: true,
    value: function all(iterable) {
      'use strict';
      var C = this, capability = __fsPromiseCapability(C);
      try {
        var resolve = __fsPromiseResolveMethod(C), result = [], remaining = 1, index = 0;
        function watch(value) {
          var i = index++, called = false;
          __es.define_array_data_property(result, i, undefined); remaining++;
          var next = __es.call1(resolve, C, value);
          var onFulfilled = function (v) {
            if (called) return;
            called = true; __es.define_array_data_property(result, i, v);
            if (--remaining === 0) __es.call1(capability.resolve, undefined, result);
          };
          // Resolve element functions are built-ins: length 1, empty name, no [[Construct]].
          __es.promise_resolver(onFulfilled);
          next.then(onFulfilled, capability.reject);
        }
        __es.each(iterable, watch);
        if (--remaining === 0) __es.call1(capability.resolve, undefined, result);
      } catch (e) { __es.call1(capability.reject, undefined, e); }
      return capability.promise;
    }
  });
  Object.defineProperty(Promise, 'allSettled', {writable: true, configurable: true,
    value: function allSettled(iterable) {
      'use strict';
      var C = this, capability = __fsPromiseCapability(C);
      try {
        var resolve = __fsPromiseResolveMethod(C), result = [], remaining = 1, index = 0;
        function watch(value) {
          var i = index++, called = false;
          remaining++;
          var next = __es.call1(resolve, C, value);
          var onFulfilled = function (v) {
            if (called) return;
            called = true; __es.define_array_data_property(result, i, {status: 'fulfilled', value: v});
            if (--remaining === 0) __es.call1(capability.resolve, undefined, result);
          };
          var onRejected = function (reason) {
            if (called) return;
            called = true; __es.define_array_data_property(result, i, {status: 'rejected', reason: reason});
            if (--remaining === 0) __es.call1(capability.resolve, undefined, result);
          };
          // Promise.allSettled's element callbacks are builtins: length 1,
          // empty name, and no [[Construct]]. Metadata stays lazy until read.
          __es.promise_resolver(onFulfilled); __es.promise_resolver(onRejected);
          next.then(onFulfilled, onRejected);
        }
        __es.each(iterable, watch);
        if (--remaining === 0) __es.call1(capability.resolve, undefined, result);
      } catch (e) { __es.call1(capability.reject, undefined, e); }
      return capability.promise;
    }
  });
  Object.defineProperty(Promise, 'any', {writable: true, configurable: true,
    value: function any(iterable) {
      'use strict';
      var C = this, capability = __fsPromiseCapability(C);
      try {
        var resolve = __fsPromiseResolveMethod(C), errors = [], remaining = 1, index = 0;
        function watch(value) {
          var i = index++, called = false;
          remaining++;
          var next = __es.call1(resolve, C, value);
          var rejectElement = function (reason) {
            if (called) return;
            called = true;
            __es.define_array_data_property(errors, i, reason);
            if (--remaining === 0) __es.call1(capability.reject, undefined, __fsMakeAggregateError(errors));
          };
          __es.promise_resolver(rejectElement);
          next.then(capability.resolve, rejectElement);
        }
        __es.each(iterable, watch);
        if (--remaining === 0) __es.call1(capability.reject, undefined, __fsMakeAggregateError(errors));
      } catch (e) { __es.call1(capability.reject, undefined, e); }
      return capability.promise;
    }
  });
  Object.defineProperty(Promise, 'race', {writable: true, configurable: true,
    value: function race(iterable) {
      'use strict';
      var C = this, capability = __fsPromiseCapability(C);
      try {
        var resolve = __fsPromiseResolveMethod(C);
        __es.each(iterable, function (value) {
          var next = __es.call1(resolve, C, value);
          next.then(capability.resolve, capability.reject);
        });
      } catch (e) { __es.call1(capability.reject, undefined, e); }
      return capability.promise;
    }
  });
  // Promise combinators are static builtins: they expose function metadata but
  // must not acquire an ordinary function's [[Construct]] behavior.
  __es.promise_static_builtin(Promise.all);
  __es.promise_static_builtin(Promise.allSettled);
  Object.defineProperty(Promise.allSettled, 'length', {value: 1, configurable: true});
  Object.defineProperty(Promise.allSettled, 'name', {value: 'allSettled', configurable: true});
  __es.promise_static_builtin(Promise.any);
  Object.defineProperty(Promise.any, 'length', {value: 1, configurable: true});
  Object.defineProperty(Promise.any, 'name', {value: 'any', configurable: true});
  __es.promise_static_builtin(Promise.race);
  __es.promise_prototype(Promise.prototype);
  Object.defineProperty(Promise.prototype, Symbol.toStringTag, {value: 'Promise', configurable: true});

  // queueMicrotask (HTML 8.7) shares the microtask queue with promise jobs;
  // an exception thrown by its callback is reported and the drain continues.
  (function () {
    var queueMicrotask = __es.queue_microtask;
    __es.promise_static_builtin(queueMicrotask);
    Object.defineProperty(queueMicrotask, 'length', {value: 1, configurable: true});
    Object.defineProperty(queueMicrotask, 'name', {value: 'queueMicrotask', configurable: true});
    Object.defineProperty(globalThis, 'queueMicrotask', {writable: true, enumerable: true, configurable: true, value: queueMicrotask});
  })();
  // Pin the protector's cells now that the intrinsics are complete.
  __es.promise_protect(__fsThen, __fsSpeciesGetter, __fsThenSlow);
  return Promise;
})();
