// Node.js compatibility: `timers`, `timers/promises`, and Node-shaped global timers.
// Each Timeout owns at most one runtime timer at a time; Immediates share at most one.
(function () {
  'use strict';
  const core = __es.node_core;
  const V = core.validators;
  const AbortError = core.AbortError;
  const kDispose = core.kDispose;
  const ReflectApply = Reflect.apply;
  const call0 = __es.call0;
  const call1 = __es.call1;
  const call2 = __es.call2;
  const call3 = __es.call3;

  const rawSetTimeout = globalThis.setTimeout;
  const rawClearTimeout = globalThis.clearTimeout;
  const rawSetInterval = globalThis.setInterval;
  const rawClearInterval = globalThis.clearInterval;
  // Runs a function once every tick and job is done, before other tasks.
  const setNextImmediate = typeof __es.node_set_immediate === 'function' ? __es.node_set_immediate
    : (callback) => rawSetTimeout(callback, 0);
  // Queues the start of a batch. The result is -1, or the delay of the runtime
  // timer that must start it instead, because another timer may be due first.
  const startImmediates = typeof __es.node_start_immediates === 'function' ? __es.node_start_immediates : null;
  // Optional host hook: whether a runtime timer keeps the event loop alive.
  const timerRefHook = typeof __es.node_timer_ref === 'function' ? __es.node_timer_ref : null;
  // AsyncLocalStorage frame hooks (mod_async_hooks.js). A Timeout or
  // Immediate runs in the frame current when it was created (refresh() and
  // interval re-arms keep it), as Node.js runs it in its resource's context.
  const getAsyncFrame = typeof __es.node_async_frame_get === 'function' ? __es.node_async_frame_get : null;
  const setAsyncFrame = typeof __es.node_async_frame_set === 'function' ? __es.node_async_frame_set : null;

  const TIMEOUT_MAX = 2 ** 31 - 1;
  const kRefed = Symbol('refed');
  const kHasPrimitive = Symbol('kHasPrimitive');
  const kRawId = Symbol('kRawId');
  const kAsyncId = Symbol('asyncId');
  const kFrame = Symbol('kFrame');
  const customPromisify = Symbol.for('nodejs.util.promisify.custom');

  // Only timers whose numeric primitive was requested are indexed here.
  const knownTimersById = new Map();
  let nextAsyncId = 1;

  function emitWarning(message, type) {
    const p = core.process;
    if (p && typeof p.emitWarning === 'function') p.emitWarning(message, type);
  }

  function arm(timer) {
    // Legacy enroll()/active() items take the frame of their first arming.
    if (getAsyncFrame !== null && timer[kFrame] === undefined) timer[kFrame] = getAsyncFrame();
    const id = rawSetTimeout(onRawTimeout, timer._idleTimeout, timer);
    timer[kRawId] = id;
    if (timerRefHook !== null && timer[kRefed] === false) timerRefHook(id, false);
    if (timer[kHasPrimitive] === true) knownTimersById.set(timer[kAsyncId], timer);
  }

  function disarm(timer) {
    const id = timer[kRawId];
    if (id) {
      rawClearTimeout(id);
      timer[kRawId] = 0;
    }
  }

  function onRawTimeout(timer) {
    timer[kRawId] = 0;
    const callback = timer._onTimeout;
    if (typeof callback !== 'function') return;
    const prevFrame = setAsyncFrame !== null ? getAsyncFrame() : null;
    try {
      if (setAsyncFrame !== null) setAsyncFrame(timer[kFrame]);
      const args = timer._timerArgs;
      if (args === undefined) call0(callback, timer);
      else if (args.length === 1) call1(callback, timer, args[0]);
      else if (args.length === 2) call2(callback, timer, args[0], args[1]);
      else if (args.length === 3) call3(callback, timer, args[0], args[1], args[2]);
      else ReflectApply(callback, timer, args);
    } finally {
      if (setAsyncFrame !== null) setAsyncFrame(prevFrame);
      if (timer._repeat && timer._idleTimeout !== -1) {
        if (!timer[kRawId]) {
          timer._idleTimeout = timer._repeat;
          arm(timer);
        }
      } else if (!timer[kRawId] && !timer._destroyed) {
        timer._destroyed = true;
        if (timer[kHasPrimitive] === true) knownTimersById.delete(timer[kAsyncId]);
      }
    }
  }

  function normalizeDelay(after) {
    after *= 1;
    if (!(after >= 1 && after <= TIMEOUT_MAX)) {
      if (after > TIMEOUT_MAX) {
        emitWarning(after + ' does not fit into a 32-bit signed integer.\nTimeout duration was set to 1.',
          'TimeoutOverflowWarning');
      }
      after = 1;
    }
    return after;
  }

  class Timeout {
    constructor(callback, after, args, isRepeat, isRefed) {
      after = normalizeDelay(after);
      this._idleTimeout = after;
      this._idlePrev = null;
      this._idleNext = null;
      this._idleStart = null;
      this._onTimeout = callback;
      this._timerArgs = args;
      this._repeat = isRepeat ? after : null;
      this._destroyed = false;
      this[kRefed] = isRefed;
      this[kHasPrimitive] = false;
      this[kRawId] = 0;
      this[kAsyncId] = nextAsyncId++;
      this[kFrame] = getAsyncFrame !== null ? getAsyncFrame() : null;
    }

    refresh() {
      if (this._idleTimeout >= 0 && typeof this._onTimeout === 'function') {
        disarm(this);
        this._destroyed = false;
        arm(this);
      }
      return this;
    }

    unref() {
      if (this[kRefed]) {
        this[kRefed] = false;
        if (timerRefHook !== null && this[kRawId]) timerRefHook(this[kRawId], false);
      }
      return this;
    }

    ref() {
      if (!this[kRefed]) {
        this[kRefed] = true;
        if (timerRefHook !== null && this[kRawId]) timerRefHook(this[kRawId], true);
      }
      return this;
    }

    hasRef() {
      return this[kRefed];
    }

    close() {
      clearTimeout(this);
      return this;
    }

    [Symbol.toPrimitive]() {
      const id = this[kAsyncId];
      if (!this[kHasPrimitive]) {
        this[kHasPrimitive] = true;
        if (!this._destroyed) knownTimersById.set(id, this);
      }
      return id;
    }

    [kDispose]() {
      clearTimeout(this);
    }
  }

  function collectArgs(argsLike, from) {
    const n = argsLike.length;
    if (n <= from) return undefined;
    const args = new Array(n - from);
    for (let i = from; i < n; i++) args[i - from] = argsLike[i];
    return args;
  }

  function setTimeout(callback, after, arg1, arg2, arg3) {
    V.validateFunction(callback, 'callback');
    let args;
    switch (arguments.length) {
      case 0: case 1: case 2: break;
      case 3: args = [arg1]; break;
      case 4: args = [arg1, arg2]; break;
      default: args = collectArgs(arguments, 2);
    }
    const timeout = new Timeout(callback, after, args, false, true);
    arm(timeout);
    return timeout;
  }

  function setInterval(callback, repeat, arg1, arg2, arg3) {
    V.validateFunction(callback, 'callback');
    let args;
    switch (arguments.length) {
      case 0: case 1: case 2: break;
      case 3: args = [arg1]; break;
      case 4: args = [arg1, arg2]; break;
      default: args = collectArgs(arguments, 2);
    }
    const timeout = new Timeout(callback, repeat, args, true, true);
    arm(timeout);
    return timeout;
  }

  function unenroll(item) {
    if (item._destroyed && item._idleTimeout === -1) return;
    disarm(item);
    if (item[kHasPrimitive] === true) knownTimersById.delete(item[kAsyncId]);
    item._destroyed = true;
    item._idleTimeout = -1;
  }

  function clearTimeout(timer) {
    if (timer && timer._onTimeout) {
      timer._onTimeout = null;
      unenroll(timer);
      return;
    }
    if (typeof timer === 'number' || typeof timer === 'string') {
      const instance = knownTimersById.get(+timer);
      if (instance !== undefined) {
        instance._onTimeout = null;
        unenroll(instance);
      }
    }
  }

  function clearInterval(timer) {
    clearTimeout(timer);
  }

  // Legacy enroll/active/unenroll API.
  function enroll(item, msecs) {
    V.validateNumber(msecs, 'msecs');
    if (msecs < 0 || !Number.isFinite(msecs)) throw core.errors.ERR_OUT_OF_RANGE('msecs', '>= 0 && !== Infinity', msecs);
    if (item[kRawId]) unenroll(item);
    item._destroyed = false;
    item._idleTimeout = msecs > TIMEOUT_MAX ? TIMEOUT_MAX : msecs;
  }

  function active(item) {
    const msecs = item._idleTimeout;
    if (msecs === undefined || msecs < 0) return;
    disarm(item);
    item._destroyed = false;
    arm(item);
  }

  // ---------------------------------------------------------------------------
  // Immediates: one bounded dense Array ring buffer. The microtask drain starts
  // each batch, or a runtime timer when another one may be due. Immediates queued while a batch runs land past `immBatchLen`
  // and wait for the next batch, as in Node, without mutating `_idleNext` /
  // `_idlePrev` properties on `Immediate` instances.
  const IMM_INIT_CAP = 64;
  const IMM_SHRINK_THRESHOLD = 256;
  let immCap = IMM_INIT_CAP;
  let immMask = IMM_INIT_CAP - 1;
  let immRing = new Array(IMM_INIT_CAP);
  let immRead = 0;
  let immBatchLen = 0;
  let immTotalLen = 0;
  let immScheduled = false;

  function growImmRing() {
    const newCap = immCap << 1;
    const next = new Array(newCap);
    for (let i = 0; i < immTotalLen; i++) {
      next[i] = immRing[(immRead + i) & immMask];
    }
    immCap = newCap;
    immMask = newCap - 1;
    immRing = next;
    immRead = 0;
  }

  function shrinkImmRing() {
    immCap = IMM_INIT_CAP;
    immMask = IMM_INIT_CAP - 1;
    immRing = new Array(IMM_INIT_CAP);
    immRead = 0;
  }

  class Immediate {
    constructor(callback, args) {
      this._onImmediate = callback;
      this._argv = args;
      this._destroyed = false;
      this[kRefed] = true;
      this[kFrame] = getAsyncFrame !== null ? getAsyncFrame() : null;
      if (immTotalLen === immCap) growImmRing();
      immRing[(immRead + immTotalLen) & immMask] = this;
      immTotalLen++;
      if (!immScheduled) {
        immScheduled = true;
        const delay = startImmediates !== null ? startImmediates(processImmediates) : 0;
        if (delay >= 0) rawSetTimeout(processImmediates, delay);
      }
    }

    ref() {
      if (this[kRefed] === false) this[kRefed] = true;
      return this;
    }

    unref() {
      if (this[kRefed] === true) this[kRefed] = false;
      return this;
    }

    hasRef() {
      return !!this[kRefed];
    }

    [kDispose]() {
      clearImmediate(this);
    }
  }
  Immediate.prototype._idleNext = null;
  Immediate.prototype._idlePrev = null;

  function processImmediates() {
    immScheduled = false;
    immBatchLen = immTotalLen;
    runImmediate();
  }

  function runImmediate() {
    let imm = null;
    while (immBatchLen > 0) {
      const candidate = immRing[immRead];
      immRing[immRead] = undefined;
      immRead = (immRead + 1) & immMask;
      immBatchLen--;
      immTotalLen--;
      if (candidate._onImmediate !== null) {
        imm = candidate;
        break;
      }
    }
    if (imm === null) {
      if (immTotalLen === 0 && immCap > IMM_SHRINK_THRESHOLD) shrinkImmRing();
      return;
    }
    const callback = imm._onImmediate;
    imm._onImmediate = null;
    imm._destroyed = true;
    imm[kRefed] = null;
    const argv = imm._argv;
    imm._argv = undefined;
    const prevFrame = setAsyncFrame !== null ? getAsyncFrame() : null;
    try {
      if (setAsyncFrame !== null) {
        setAsyncFrame(imm[kFrame]);
        imm[kFrame] = null;
      }
      if (argv === undefined) call0(callback, imm);
      else if (argv.length === 1) call1(callback, imm, argv[0]);
      else if (argv.length === 2) call2(callback, imm, argv[0], argv[1]);
      else if (argv.length === 3) call3(callback, imm, argv[0], argv[1], argv[2]);
      else ReflectApply(callback, imm, argv);
    } finally {
      if (setAsyncFrame !== null) setAsyncFrame(prevFrame);
      // Also after a throw: the host reports it and the batch goes on.
      if (immBatchLen > 0) setNextImmediate(runImmediate);
      else if (immTotalLen === 0 && immCap > IMM_SHRINK_THRESHOLD) shrinkImmRing();
    }
  }

  function setImmediate(callback, arg1, arg2, arg3) {
    if (typeof callback !== 'function') V.validateFunction(callback, 'callback');
    let args;
    switch (arguments.length) {
      case 0: case 1: break;
      case 2: args = [arg1]; break;
      case 3: args = [arg1, arg2]; break;
      default: args = collectArgs(arguments, 1);
    }
    return new Immediate(callback, args);
  }

  // O(1): the entry stays linked until its batch skips it, but releases its callback and arguments now.
  function clearImmediate(immediate) {
    if (!immediate || immediate._destroyed || !(immediate instanceof Immediate)) return;
    immediate._destroyed = true;
    immediate._onImmediate = null;
    immediate._argv = undefined;
    immediate[kRefed] = null;
    immediate[kFrame] = null;
  }

  // ---------------------------------------------------------------------------
  // timers/promises, built on first use.
  let timersPromises;
  function getTimersPromises() {
    if (timersPromises !== undefined) return timersPromises;
    const kEmptyObject = core.kEmptyObject;

    function validateOptions(options) {
      V.validateObject(options, 'options');
      if (options.signal !== undefined) V.validateAbortSignal(options.signal, 'options.signal');
      if (options.ref !== undefined) V.validateBoolean(options.ref, 'options.ref');
    }

    function setTimeoutPromise(after, value, options = kEmptyObject) {
      try {
        if (after !== undefined) V.validateNumber(after, 'delay');
        validateOptions(options);
      } catch (err) {
        return Promise.reject(err);
      }
      const signal = options.signal;
      const ref = options.ref === undefined ? true : options.ref;
      if (signal && signal.aborted) return Promise.reject(new AbortError(undefined, { cause: signal.reason }));
      let oncancel;
      const ret = new Promise((resolve, reject) => {
        const timeout = new Timeout(resolve, after, [value], false, ref);
        arm(timeout);
        if (signal) {
          oncancel = function () {
            if (!timeout._destroyed) {
              clearTimeout(timeout);
              reject(new AbortError(undefined, { cause: signal.reason }));
            }
          };
          signal.addEventListener('abort', oncancel);
        }
      });
      return oncancel !== undefined ? ret.finally(() => signal.removeEventListener('abort', oncancel)) : ret;
    }

    function setImmediatePromise(value, options = kEmptyObject) {
      try {
        validateOptions(options);
      } catch (err) {
        return Promise.reject(err);
      }
      const signal = options.signal;
      const ref = options.ref === undefined ? true : options.ref;
      if (signal && signal.aborted) return Promise.reject(new AbortError(undefined, { cause: signal.reason }));
      let oncancel;
      const ret = new Promise((resolve, reject) => {
        const immediate = new Immediate(resolve, [value]);
        if (!ref) immediate.unref();
        if (signal) {
          oncancel = function () {
            if (!immediate._destroyed) {
              clearImmediate(immediate);
              reject(new AbortError(undefined, { cause: signal.reason }));
            }
          };
          signal.addEventListener('abort', oncancel);
        }
      });
      return oncancel !== undefined ? ret.finally(() => signal.removeEventListener('abort', oncancel)) : ret;
    }

    async function* setIntervalPromise(after, value, options = kEmptyObject) {
      validateOptions(options);
      const signal = options.signal;
      const ref = options.ref === undefined ? true : options.ref;
      if (signal && signal.aborted) throw new AbortError(undefined, { cause: signal.reason });
      let onCancel;
      let interval;
      try {
        let notYielded = 0;
        let callback;
        interval = new Timeout(() => {
          notYielded++;
          if (callback) {
            callback();
            callback = undefined;
          }
        }, after, undefined, true, ref);
        arm(interval);
        if (signal) {
          onCancel = () => {
            clearInterval(interval);
            if (callback) {
              callback(Promise.reject(new AbortError(undefined, { cause: signal.reason })));
              callback = undefined;
            }
          };
          signal.addEventListener('abort', onCancel, { once: true });
        }
        while (!(signal && signal.aborted)) {
          if (notYielded === 0) await new Promise((resolve) => { callback = resolve; });
          for (; notYielded > 0; notYielded--) yield value;
        }
        throw new AbortError(undefined, { cause: signal ? signal.reason : undefined });
      } finally {
        clearInterval(interval);
        if (signal && onCancel) signal.removeEventListener('abort', onCancel);
      }
    }

    const kScheduler = Symbol('kScheduler');
    class Scheduler {
      constructor() {
        throw core.errors.makeNodeError(TypeError, 'ERR_ILLEGAL_CONSTRUCTOR', 'Illegal constructor');
      }
      yield() {
        if (!this[kScheduler]) throw core.errors.makeNodeError(TypeError, 'ERR_INVALID_THIS', 'Value of "this" must be of type Scheduler');
        return setImmediatePromise();
      }
      wait(delay, options) {
        if (!this[kScheduler]) throw core.errors.makeNodeError(TypeError, 'ERR_INVALID_THIS', 'Value of "this" must be of type Scheduler');
        return setTimeoutPromise(delay, undefined, options);
      }
    }
    const scheduler = Object.create(Scheduler.prototype);
    scheduler[kScheduler] = true;

    timersPromises = {
      setTimeout: setTimeoutPromise,
      setImmediate: setImmediatePromise,
      setInterval: setIntervalPromise,
      scheduler,
    };
    return timersPromises;
  }

  Object.defineProperty(setTimeout, customPromisify, {
    enumerable: true, configurable: true, get() { return getTimersPromises().setTimeout; },
  });
  Object.defineProperty(setImmediate, customPromisify, {
    enumerable: true, configurable: true, get() { return getTimersPromises().setImmediate; },
  });

  // ---------------------------------------------------------------------------
  // Install globals.
  function defineGlobal(name, value) {
    Object.defineProperty(globalThis, name, { value, writable: true, enumerable: true, configurable: true });
  }
  defineGlobal('setTimeout', setTimeout);
  defineGlobal('clearTimeout', clearTimeout);
  defineGlobal('setInterval', setInterval);
  defineGlobal('clearInterval', clearInterval);
  defineGlobal('setImmediate', setImmediate);
  defineGlobal('clearImmediate', clearImmediate);
  defineGlobal('global', globalThis);

  const timers = {
    setTimeout, clearTimeout, setImmediate, clearImmediate, setInterval, clearInterval,
    active, unenroll, enroll, _unrefActive: active,
  };
  Object.defineProperty(timers, 'promises', {
    enumerable: true, configurable: true, get() { return getTimersPromises(); },
  });

  core.timers = timers;
  core.getTimersPromises = getTimersPromises;
  core.timersInternals = {
    Timeout, Immediate, rawSetTimeout, rawClearTimeout, rawSetInterval, rawClearInterval,
  };
})();
