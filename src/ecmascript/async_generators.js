// AsyncGenerator objects (27.6). Lowered only into scripts which use async
// iteration, immediately after prepend.js: function declarations here resolve
// promises.js internals when they run, and load-time code reads only
// intrinsics that no script can have replaced yet.
//
// The body is a private synchronous coroutine (see fs_async_generator_resume).
// Its own properties hold the driver state:
//   _s  state: 0 suspended-start, 1 suspended-yield, 2 executing,
//       3 draining-queue, 4 completed (undefined reads as 0)
//   _q  request queue as flat [completion kind, value, promise] triples
//   _h  index of the first queued request in _q
//   _y  operand mode of the pending await: 0 await, 1 yield, 2 return
//   _ok, _no  settlement callbacks shared by every await of this generator
// Completion kinds are 0 normal, 1 return and 2 throw.
var __fsAGTypeError = TypeError;

function __fsAGEnqueue(g, kind, value, promise) {
  var q = g._q;
  if (q === undefined) { g._q = q = []; g._h = 0; }
  __es.array_push3_data(q, kind, value, promise);
}

// AsyncGeneratorCompleteStep. The request leaves the queue before its promise
// is resolved: resolving reads `then` from the result, which may re-enter the
// generator through user code.
function __fsAGComplete(g, kind, value, done) {
  var q = g._q, h = g._h, promise = q[h + 2];
  q[h] = undefined; q[h + 1] = undefined; q[h + 2] = undefined;
  h += 3;
  if (h === q.length) { q.length = 0; h = 0; }
  g._h = h;
  if (kind === 2) __fsSettle(promise, 2, value);
  else __fsAdopt(promise, {value: value, done: done});
}

// AsyncGeneratorResume, entering the body with AsyncGeneratorUnwrapYieldResumption.
function __fsAGResume(g, kind, value) {
  g._s = 2;
  if (kind === 1) __fsAGAwait(g, value, 2);
  else __fsAGRun(g, kind, value);
}

// Runs the body until it awaits, yields or completes.
function __fsAGRun(g, kind, value) {
  var operand, step;
  try {
    operand = __es.async_generator_resume(g, kind, value);
    step = __es.async_generator_step();
  } catch (error) {
    g._s = 3;
    __fsAGComplete(g, 2, error, true);
    __fsAGDrain(g);
    return;
  }
  if (step === 3) __fsAGAwait(g, operand, 0);
  else if (step === 4) __fsAGAwait(g, operand, 1);
  else if (step === 1) {
    g._s = 3;
    __fsAGComplete(g, 1, operand, true);
    __fsAGDrain(g);
  } else __fsAGYield(g, operand);
}

// Await inside the body: PromiseResolve(%Promise%, value) and a reaction
// without a result capability. A synchronous PromiseResolve error is thrown
// at the suspension point.
function __fsAGAwait(g, value, mode) {
  g._y = mode;
  var ok = g._ok;
  if (ok === undefined) {
    g._ok = ok = function (v) { __fsAGSettled(g, 0, v); };
    g._no = function (e) { __fsAGSettled(g, 2, e); };
  }
  try { __fsAsyncAwait(value, ok, g._no); }
  catch (error) { g._y = 0; __fsAGRun(g, 2, error); }
}

function __fsAGSettled(g, kind, value) {
  if (g._s === 3) {
    // AsyncGeneratorAwaitReturn's closures.
    __fsAGComplete(g, kind === 0 ? 1 : 2, value, true);
    __fsAGDrain(g);
    return;
  }
  var mode = g._y;
  g._y = 0;
  if (kind === 0) {
    if (mode === 1) { __fsAGYield(g, value); return; }
    if (mode === 2) kind = 1;
  }
  __fsAGRun(g, kind, value);
}

// AsyncGeneratorYield: a queued request resumes the body without suspending.
function __fsAGYield(g, value) {
  __fsAGComplete(g, 1, value, false);
  var q = g._q, h = g._h;
  if (h < q.length) __fsAGResume(g, q[h], q[h + 1]);
  else g._s = 1;
}

// AsyncGeneratorAwaitReturn for the first queued request.
function __fsAGAwaitReturn(g) {
  var ok = g._ok;
  if (ok === undefined) {
    g._ok = ok = function (v) { __fsAGSettled(g, 0, v); };
    g._no = function (e) { __fsAGSettled(g, 2, e); };
  }
  try { __fsAsyncAwait(g._q[g._h + 1], ok, g._no); }
  catch (error) {
    __fsAGComplete(g, 2, error, true);
    __fsAGDrain(g);
  }
}

// AsyncGeneratorDrainQueue, in state draining-queue.
function __fsAGDrain(g) {
  var q = g._q;
  while (g._h < q.length) {
    var kind = q[g._h];
    if (kind === 1) { __fsAGAwaitReturn(g); return; }
    __fsAGComplete(g, kind, kind === 2 ? q[g._h + 1] : undefined, true);
  }
  g._s = 4;
}

function __fsAGRejectInvalid(promise, method) {
  __fsSettle(promise, 2, new __fsAGTypeError('AsyncGenerator.prototype.' + method + ' called on incompatible receiver'));
  return promise;
}

var __fsAGNext = function next(value) {
  var promise = __fsNewPromise(), g = __es.async_generator_inner(this);
  if (g === undefined) return __fsAGRejectInvalid(promise, 'next');
  var state = g._s | 0;
  if (state === 4) { __fsAdopt(promise, {value: undefined, done: true}); return promise; }
  __fsAGEnqueue(g, 0, value, promise);
  if (state < 2) __fsAGResume(g, 0, value);
  return promise;
};

var __fsAGReturn = function (value) {
  var promise = __fsNewPromise(), g = __es.async_generator_inner(this);
  if (g === undefined) return __fsAGRejectInvalid(promise, 'return');
  var state = g._s | 0;
  __fsAGEnqueue(g, 1, value, promise);
  if (state === 0 || state === 4) { g._s = 3; __fsAGAwaitReturn(g); }
  else if (state === 1) __fsAGResume(g, 1, value);
  return promise;
};

var __fsAGThrow = function (exception) {
  var promise = __fsNewPromise(), g = __es.async_generator_inner(this);
  if (g === undefined) return __fsAGRejectInvalid(promise, 'throw');
  var state = g._s | 0;
  if (state === 0) g._s = state = 4;
  if (state === 4) { __fsSettle(promise, 2, exception); return promise; }
  __fsAGEnqueue(g, 2, exception, promise);
  if (state === 1) __fsAGResume(g, 2, exception);
  return promise;
};

// %AsyncFromSyncIteratorPrototype% (27.1.6). Its objects are created only by
// GetIterator(obj, async) for for-await-of and yield*, and are never exposed
// to scripts; _i is the sync iterator and _n its next method.
function __fsAFSIsObject(value) {
  return value !== null && (typeof value === 'object' || typeof value === 'function');
}

// IteratorClose(syncIteratorRecord, throw completion): the throw wins over
// any error from closing.
function __fsAFSCloseQuietly(iterator) {
  try {
    var method = iterator.return;
    if (method !== undefined && method !== null) __es.call0(method, iterator);
  } catch (ignored) {}
}

// AsyncFromSyncIteratorContinuation.
function __fsAFSContinue(result, promise, iterator, closeOnRejection) {
  var done, value, wrapper;
  try {
    done = !!result.done;
    value = result.value;
  } catch (error) { __fsSettle(promise, 2, error); return promise; }
  try {
    wrapper = __es.call1(__fsPromiseResolve, __fsIntrinsicPromise, value);
  } catch (error) {
    if (!done && closeOnRejection) __fsAFSCloseQuietly(iterator);
    __fsSettle(promise, 2, error);
    return promise;
  }
  var unwrap = function (v) { return {value: v, done: done}; };
  var close = done || !closeOnRejection ? undefined : function (error) {
    __fsAFSCloseQuietly(iterator);
    throw error;
  };
  __fsAFSThen(wrapper, unwrap, close, promise);
  return promise;
}

// PerformPromiseThen(promise, onFulfilled, onRejected, capability) for an
// intrinsic capability, without consulting the promise species.
function __fsAFSThen(promise, onFulfilled, onRejected, child) {
  var reaction = [onFulfilled, onRejected, child, __fsOwner];
  if (promise._state) __fsReaction(promise, reaction);
  else {
    if (!promise._reactions) promise._reactions = [];
    __es.define_array_data_property(promise._reactions, promise._reactions.length, reaction);
  }
}

// %AsyncIteratorPrototype% [ @@asyncDispose ] ( )
var __fsAsyncIteratorDispose = function () {
  var promise = __fsNewPromise(), wrapper;
  try {
    var method = this.return;
    if (method === undefined || method === null) {
      __fsSettle(promise, 1, undefined);
      return promise;
    }
    wrapper = __es.call1(__fsPromiseResolve, __fsIntrinsicPromise, __es.call0(method, this));
  } catch (error) { __fsSettle(promise, 2, error); return promise; }
  __fsAFSThen(wrapper, function () {}, undefined, promise);
  return promise;
};

function __fsAFSReject(promise, message) {
  __fsSettle(promise, 2, new __fsAGTypeError(message));
  return promise;
}

var __fsAFSNext = function next(value) {
  var promise = __fsNewPromise(), iterator = this._i, result;
  try {
    result = arguments.length > 0 ? __es.call1(this._n, iterator, value) : __es.call0(this._n, iterator);
  } catch (error) { __fsSettle(promise, 2, error); return promise; }
  if (!__fsAFSIsObject(result)) return __fsAFSReject(promise, 'Iterator result is not an object');
  return __fsAFSContinue(result, promise, iterator, true);
};

var __fsAFSReturn = function (value) {
  var promise = __fsNewPromise(), iterator = this._i, result;
  try {
    var method = iterator.return;
    if (method === undefined || method === null) {
      __fsAdopt(promise, {value: value, done: true});
      return promise;
    }
    result = arguments.length > 0 ? __es.call1(method, iterator, value) : __es.call0(method, iterator);
  } catch (error) { __fsSettle(promise, 2, error); return promise; }
  if (!__fsAFSIsObject(result)) return __fsAFSReject(promise, 'Iterator result is not an object');
  return __fsAFSContinue(result, promise, iterator, false);
};

var __fsAFSThrow = function (value) {
  var promise = __fsNewPromise(), iterator = this._i, result;
  try {
    var method = iterator.throw;
    if (method === undefined || method === null) {
      // Close the iterator with a normal completion, then report the
      // protocol violation.
      var close = iterator.return;
      if (close !== undefined && close !== null) {
        var closed = __es.call0(close, iterator);
        if (!__fsAFSIsObject(closed)) throw new __fsAGTypeError('Iterator result is not an object');
      }
      return __fsAFSReject(promise, 'The iterator does not provide a throw method');
    }
    result = arguments.length > 0 ? __es.call1(method, iterator, value) : __es.call0(method, iterator);
  } catch (error) { __fsSettle(promise, 2, error); return promise; }
  if (!__fsAFSIsObject(result)) return __fsAFSReject(promise, 'Iterator result is not an object');
  return __fsAFSContinue(result, promise, iterator, true);
};

var __fsAFSPrototype;

// CreateAsyncFromSyncIterator, after GetIterator obtained the sync iterator.
function __fsCreateAsyncFromSyncIterator(iterator) {
  var wrapper = __fsAFSObjectCreate(__fsAFSPrototype);
  wrapper._i = iterator;
  wrapper._n = iterator.next;
  return wrapper;
}

var __fsAFSObjectCreate = Object.create;

(function () {
  var defineProperty = Object.defineProperty;
  var prototype = Object.getPrototypeOf(async function* () {}).prototype;
  function method(target, name, fn, key, length) {
    __es.promise_static_builtin(fn);
    defineProperty(fn, 'length', {value: length === undefined ? 1 : length, configurable: true});
    defineProperty(fn, 'name', {value: name, configurable: true});
    defineProperty(target, key === undefined ? name : key, {value: fn, writable: true, configurable: true});
  }
  method(prototype, 'next', __fsAGNext);
  method(prototype, 'return', __fsAGReturn);
  method(prototype, 'throw', __fsAGThrow);
  var iteratorPrototype = Object.getPrototypeOf(prototype);
  method(iteratorPrototype, '[Symbol.asyncDispose]', __fsAsyncIteratorDispose, Symbol.asyncDispose, 0);
  __fsAFSPrototype = __fsAFSObjectCreate(iteratorPrototype);
  method(__fsAFSPrototype, 'next', __fsAFSNext);
  method(__fsAFSPrototype, 'return', __fsAFSReturn);
  method(__fsAFSPrototype, 'throw', __fsAFSThrow);
})();
