var __fsOwner = 0, __fsJobs = [], __fsJobIndex = 0;
// FinalizationRegistry cleanup jobs (src/collections.js): set by the first register.
var __fsFinalizing = false, __fsFinalizationPoll = null;
var __fsObjectCreate = Object.create;
// Flat records avoid an Array/property map for each microtask. Reactions use
// a shared runner instead of allocating a new closure around each record.
function __fsQueue(fn, value, owner) {
  __es.array_push3_data(__fsJobs, owner === undefined ? __fsOwner : owner, fn, value);
}
function __fsDrain() {
  var turns = 0;
  while (true) {
    __es.await_jobs();
    if (__fsJobIndex === __fsJobs.length) {
      if (__fsFinalizing && __fsFinalizationPoll()) continue;
      break;
    }
    if (++turns > 100000) throw new Error('Microtask budget exceeded');
    var at = __fsJobIndex, owner = __fsJobs[at], fn = __fsJobs[at + 1], value = __fsJobs[at + 2];
    __fsJobIndex += 3;
    __fsJobs[at] = null; __fsJobs[at + 1] = null; __fsJobs[at + 2] = null;
    __fsOwner = owner; fn(value);
  }
  __fsJobs = []; __fsJobIndex = 0; __fsOwner = 0;
}
// Promise reactions always run at a microtask checkpoint, including adoption.
function Promise(executor) {
  if (!new.target) throw new TypeError('Promise constructor requires new');
  if (typeof executor !== 'function') throw new TypeError('Promise executor');
  __es.mark_promise_object(this);
  this._state = 0; this._value = undefined; this._reactions = null;
  var self = this, called = false;
  function resolve(value) { if (!called) { called = true; __fsAdopt(self, value); } }
  function reject(error) { if (!called) { called = true; __fsSettle(self, 2, error); } }
  // Resolving functions are builtins without [[Construct]]. Their property
  // descriptors are materialized by the runtime only if observed.
  __es.promise_resolver(resolve); __es.promise_resolver(reject);
  try { executor(resolve, reject); } catch (e) { reject(e); }
}
// Keep the intrinsic identity independent of the mutable global binding.
var __fsIntrinsicPromise = Promise;
__es.promise_constructor(Promise);
// The global Promise is this declaration: its name is "Promise" and its
// prototype property is non-writable, as the Promise constructor requires.
Object.defineProperty(Promise, 'name', {value: 'Promise', configurable: true});
Object.defineProperty(Promise, 'prototype', {writable: false});
var __fsSpeciesGetter = function () { 'use strict'; return this; };
__es.promise_static_builtin(__fsSpeciesGetter);
Object.defineProperty(__fsSpeciesGetter, 'length', {value: 0, configurable: true});
Object.defineProperty(__fsSpeciesGetter, 'name', {value: 'get [Symbol.species]', configurable: true});
Object.defineProperty(Promise, Symbol.species, {configurable: true, get: __fsSpeciesGetter});
// Internal capabilities do not need an executor or two resolver closures.
// Allocate reaction storage only when a pending promise actually gets a subscriber.
function __fsNewPromise() {
  var p = __fsObjectCreate(__fsIntrinsicPromise.prototype);
  __es.mark_promise_object(p);
  p._state = 0; p._value = undefined; p._reactions = null;
  return p;
}
function __fsSettle(p, state, value) {
  if (p._state) return;
  p._state = state; p._value = value;
  var reactions = p._reactions; p._reactions = null;
  if (reactions) for (var i = 0; i < reactions.length; i++) __fsReaction(p, reactions[i]);
}
function __fsAdopt(p, value) {
  if (p === value) { __fsSettle(p, 2, new TypeError('Promise cycle')); return; }
  if (value !== null && (typeof value === 'object' || typeof value === 'function')) {
    var then;
    try { then = value.then; } catch (e) { __fsSettle(p, 2, e); return; }
    if (typeof then === 'function') {
      __fsQueue(function () {
        var called = false;
        var resolveThenable = function (v) { if (!called) { called = true; __fsAdopt(p, v); } };
        var rejectThenable = function (e) { if (!called) { called = true; __fsSettle(p, 2, e); } };
        // PromiseResolveThenableJob passes the Promise Resolve Functions to
        // the thenable. Besides their call-once behavior, these are builtins:
        // they are anonymous, length 1 and cannot be constructed.
        __es.promise_resolver(resolveThenable);
        __es.promise_resolver(rejectThenable);
        try { __es.call2(then, value, resolveThenable, rejectThenable);
        } catch (e) { if (!called) __fsSettle(p, 2, e); }
      }); return;
    }
  }
  __fsSettle(p, 1, value);
}
function __fsReaction(p, r) {
  if (r.length > 4) r[4] = p;
  else __es.define_array_data_property(r, 4, p);
  __fsQueue(__fsRunReaction, r, r[3]);
}
function __fsRunReaction(r) {
  var p = r[4], child = r[2], fn = p._state === 1 ? r[0] : r[1];
  // Await uses PerformPromiseThen with no result capability. Its continuation
  // callback must not create a child promise or consult the promise species.
  if (r.length > 5 && r[5] === 1) {
    if (typeof fn === 'function') {
      try { __es.call1(fn, undefined, p._value); } catch (e) {}
    }
    return;
  }
  var custom = r.length > 5, resolve = custom ? r[5] : null, reject = custom ? r[6] : null;
  if (typeof fn !== 'function') {
    if (resolve === null) {
      if (p._state === 1) __fsAdopt(child, p._value); else __fsSettle(child, 2, p._value);
    } else __es.call1(p._state === 1 ? resolve : reject, undefined, p._value);
    return;
  }
  var value;
  try {
    value = fn(p._value);
  } catch (e) {
    if (resolve === null) __fsSettle(child, 2, e);
    else __es.call1(reject, undefined, e);
    return;
  }
  if (resolve === null) __fsAdopt(child, value);
  else __es.call1(resolve, undefined, value);
}
// The intrinsic @@species; see __fsIteratorSymbol in iterables.js.
const __fsSpeciesSymbol = Symbol.species;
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
var __fsThen = function then(ok, bad) {
  if (!__es.is_promise_object(this)) throw new TypeError('Promise.prototype.then called on incompatible receiver');
  var C = __fsSpeciesConstructor(this), child, resolve = null, reject = null;
  if (C === __fsIntrinsicPromise) child = __fsNewPromise();
  else {
    var capability = __fsPromiseCapability(C);
    child = capability.promise; resolve = capability.resolve; reject = capability.reject;
  }
  var r = resolve === null ? [ok, bad, child, __fsOwner] : [ok, bad, child, __fsOwner, null, resolve, reject];
  if (this._state) __fsReaction(this, r);
  else {
    if (!this._reactions) this._reactions = [];
    __es.define_array_data_property(this._reactions, this._reactions.length, r);
  }
  return child;
};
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
var __fsFinally = function (onFinally) {
  'use strict';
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
  if (__es.is_promise_object(value)) {
    var xConstructor = value.constructor;
    if (xConstructor === C) return value;
  }
  if (C === __fsIntrinsicPromise) {
    var promise = __fsNewPromise();
    __fsAdopt(promise, value);
    return promise;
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
      var p = __fsNewPromise(); __fsSettle(p, 2, reason); return p;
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
      __fsEach(iterable, watch);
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
      __fsEach(iterable, watch);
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
      __fsEach(iterable, watch);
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
      __fsEach(iterable, function (value) {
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

// Compiler continuations use the same guest microtask queue as explicit chains.
// Registering reactions here captures the incoming request's owner, including
// when a different request later settles the awaited promise.
function __fsAsyncStart(executor, constructing) {
  if (constructing) throw new TypeError('Async functions are not constructors');
  var p = __fsNewPromise();
  try { executor(p); } catch (e) { __fsSettle(p, 2, e); }
  return p;
}
function __fsAsyncSettle(p, fulfilled, value) {
  if (fulfilled) __fsAdopt(p, value); else __fsSettle(p, 2, value);
}
function __fsAsyncAwait(value, fulfilled, rejected) {
  // Await is specified in terms of PromiseResolve(%Promise%, value) and an
  // internal PerformPromiseThen, not the mutable global Promise.resolve or
  // the receiver's public .then method. Register a no-result reaction directly
  // so awaiting also avoids Promise species construction.
  var promise = __es.call1(__fsPromiseResolve, __fsIntrinsicPromise, value);
  // Slot 5 is normally the captured resolve function for a custom species
  // capability. The numeric marker is private to this internal record shape.
  var reaction = [fulfilled, rejected, null, __fsOwner, null, 1];
  if (promise._state) __fsReaction(promise, reaction);
  else {
    if (!promise._reactions) promise._reactions = [];
    __es.define_array_data_property(promise._reactions, promise._reactions.length, reaction);
  }
}

