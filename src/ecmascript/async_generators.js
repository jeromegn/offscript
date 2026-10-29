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

(function () {
  var defineProperty = Object.defineProperty;
  var prototype = Object.getPrototypeOf(async function* () {}).prototype;
  function method(name, fn) {
    __es.promise_static_builtin(fn);
    defineProperty(fn, 'length', {value: 1, configurable: true});
    defineProperty(fn, 'name', {value: name, configurable: true});
    defineProperty(prototype, name, {value: fn, writable: true, configurable: true});
  }
  method('next', __fsAGNext);
  method('return', __fsAGReturn);
  method('throw', __fsAGThrow);
})();
