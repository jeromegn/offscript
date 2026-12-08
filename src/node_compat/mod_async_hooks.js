// node:async_hooks — AsyncLocalStorage and AsyncResource on async context
// frames.
//
// A frame is an immutable `Map` from AsyncLocalStorage instance to store.
// Under offscript the current frame lives in the host
// (`__es.node_async_frame_get/set`), which captures it when a promise
// reaction, microtask or timer is scheduled and restores it when that
// continuation runs. Frames are never mutated after they are installed:
// every change creates a new Map, so continuations that captured an older
// frame keep seeing it. Without the host hooks (e.g. under Node for
// differential testing) a module-local slot provides synchronous scoping only.

const hasHostFrames = typeof __es !== 'undefined' && __es !== null &&
  typeof __es.node_async_frame_get === 'function' &&
  typeof __es.node_async_frame_set === 'function';

let fallbackFrame = null;
const getFrame = hasHostFrames ? __es.node_async_frame_get : () => fallbackFrame;
const setFrame = hasHostFrames ? __es.node_async_frame_set : (frame) => { fallbackFrame = frame; };

const coreErrors = typeof __es !== 'undefined' && __es !== null && __es.node_core &&
  __es.node_core.errors ? __es.node_core.errors : null;

function makeNodeError(Base, code, message) {
  if (coreErrors !== null) return coreErrors.makeNodeError(Base, code, message);
  const error = new Base(message);
  Object.defineProperty(error, 'toString', {
    value() { return `${this.name} [${code}]: ${this.message}`; },
    enumerable: false, writable: true, configurable: true,
  });
  error.code = code;
  return error;
}

function describe(value) {
  if (value == null) return ` Received ${value}`;
  if (typeof value === 'function') return ` Received function ${value.name}`;
  if (typeof value === 'object') {
    const ctor = value.constructor;
    if (ctor && typeof ctor.name === 'string' && ctor.name !== '') return ` Received an instance of ${ctor.name}`;
    return ' Received [object]';
  }
  let shown = typeof value === 'string' ? `'${value}'` : typeof value === 'bigint' ? `${value}n` : String(value);
  if (shown.length > 28) shown = `${shown.slice(0, 25)}...`;
  return ` Received type ${typeof value} (${shown})`;
}

function invalidArgType(name, expected, value) {
  if (coreErrors !== null) return coreErrors.ERR_INVALID_ARG_TYPE(name, expected, value);
  const what = expected === 'Function' ? 'of type function' :
    expected === 'Object' ? 'of type object' : `of type ${expected}`;
  return makeNodeError(TypeError, 'ERR_INVALID_ARG_TYPE',
    `The "${name}" argument must be ${what}.${describe(value)}`);
}

function validateFunction(value, name) {
  if (typeof value !== 'function') throw invalidArgType(name, 'Function', value);
}

// Copy-on-write helpers. A frame never contains a store mapped from a
// disabled AsyncLocalStorage, so an empty result collapses to `null`.
function frameWith(prev, key, value) {
  const next = prev ? new Map(prev) : new Map();
  next.set(key, value);
  return next;
}

function frameWithout(prev, key) {
  if (!prev || !prev.has(key)) return prev;
  if (prev.size === 1) return null;
  const next = new Map(prev);
  next.delete(key);
  return next;
}

// ---------------------------------------------------------------------------
// Async ids. There is no async_hooks resource tracking, so ids are a simple
// monotonic counter: 1 is the top-level execution context.
let nextAsyncId = 2;

export function executionAsyncId() {
  return 1;
}

export function triggerAsyncId() {
  return 0;
}

const topLevelResource = {};
export function executionAsyncResource() {
  return topLevelResource;
}

export function createHook(callbacks) {
  if (callbacks === null || typeof callbacks !== 'object') {
    throw invalidArgType('callbacks', 'Object', callbacks);
  }
  for (const name of ['init', 'before', 'after', 'destroy', 'promiseResolve']) {
    const fn = callbacks[name];
    if (fn !== undefined && typeof fn !== 'function') {
      throw makeNodeError(TypeError, 'ERR_ASYNC_CALLBACK', `hook.${name} must be a function`);
    }
  }
  return {
    enable() { return this; },
    disable() { return this; },
  };
}

export const asyncWrapProviders = Object.freeze({ __proto__: null, NONE: 0 });

// ---------------------------------------------------------------------------
// AsyncResource

const kFrame = Symbol('kFrame');
const kAsyncId = Symbol('kAsyncId');
const kTriggerAsyncId = Symbol('kTriggerAsyncId');

// DEP0172, once per process like util.deprecate.
let warnedAsyncResource = false;
function warnAsyncResource() {
  if (warnedAsyncResource) return;
  warnedAsyncResource = true;
  if (typeof process === 'object' && process !== null && typeof process.emitWarning === 'function') {
    process.emitWarning('The asyncResource property on bound functions is deprecated', 'DeprecationWarning',
      'DEP0172');
  }
}

export class AsyncResource {
  constructor(type, opts) {
    if (typeof type !== 'string') throw invalidArgType('type', 'string', type);
    let trigger = opts;
    if (typeof opts !== 'number') {
      trigger = opts == null || opts.triggerAsyncId === undefined ? executionAsyncId() : opts.triggerAsyncId;
    }
    if (!Number.isSafeInteger(trigger) || trigger < -1) {
      throw makeNodeError(RangeError, 'ERR_INVALID_ASYNC_ID', `Invalid triggerAsyncId value: ${trigger}`);
    }
    this[kFrame] = getFrame();
    this[kAsyncId] = nextAsyncId++;
    this[kTriggerAsyncId] = trigger;
  }

  runInAsyncScope(fn, thisArg, ...args) {
    const prev = getFrame();
    setFrame(this[kFrame]);
    try {
      return Reflect.apply(fn, thisArg, args);
    } finally {
      setFrame(prev);
    }
  }

  emitDestroy() {
    return this;
  }

  asyncId() {
    return this[kAsyncId];
  }

  triggerAsyncId() {
    return this[kTriggerAsyncId];
  }

  bind(fn, thisArg) {
    validateFunction(fn, 'fn');
    const resource = this;
    let bound;
    if (thisArg === undefined) {
      bound = function(...args) {
        const prev = getFrame();
        setFrame(resource[kFrame]);
        try {
          return Reflect.apply(fn, this, args);
        } finally {
          setFrame(prev);
        }
      };
    } else {
      bound = function(...args) {
        const prev = getFrame();
        setFrame(resource[kFrame]);
        try {
          return Reflect.apply(fn, thisArg, args);
        } finally {
          setFrame(prev);
        }
      };
    }
    let self = resource;
    Object.defineProperties(bound, {
      length: { configurable: true, enumerable: false, value: fn.length, writable: false },
      asyncResource: {
        configurable: true,
        enumerable: true,
        get() { warnAsyncResource(); return self; },
        set(value) { warnAsyncResource(); self = value; },
      },
    });
    return bound;
  }

  static bind(fn, type, thisArg) {
    type ||= fn?.name;
    return new AsyncResource(type || 'bound-anonymous-fn').bind(fn, thisArg);
  }
}

// ---------------------------------------------------------------------------
// AsyncLocalStorage

const kDispose = typeof Symbol.dispose === 'symbol' ? Symbol.dispose : Symbol.for('nodejs.dispose');

class RunScope {
  #storage;
  #hadStore;
  #previousStore;
  #disposed = false;

  constructor(storage, store) {
    const frame = getFrame();
    this.#storage = storage;
    this.#hadStore = !!frame && frame.has(storage);
    this.#previousStore = this.#hadStore ? frame.get(storage) : undefined;
    storage.enterWith(store);
  }

  dispose() {
    if (this.#disposed) return;
    this.#disposed = true;
    if (this.#hadStore) this.#storage.enterWith(this.#previousStore);
    else setFrame(frameWithout(getFrame(), this.#storage));
  }

  [kDispose]() {
    this.dispose();
  }
}

export class AsyncLocalStorage {
  #defaultValue;
  #name;
  #enabled = true;

  constructor(options = {}) {
    if (options === null || typeof options !== 'object') throw invalidArgType('options', 'Object', options);
    this.#defaultValue = options.defaultValue;
    this.#name = options.name !== undefined ? `${options.name}` : '';
  }

  get name() {
    return this.#name;
  }

  static bind(fn) {
    validateFunction(fn, 'fn');
    const captured = getFrame();
    return function bound(...args) {
      const prev = getFrame();
      setFrame(captured);
      try {
        return Reflect.apply(fn, this, args);
      } finally {
        setFrame(prev);
      }
    };
  }

  static snapshot() {
    const captured = getFrame();
    return function snapshot(fn, ...args) {
      const prev = getFrame();
      setFrame(captured);
      try {
        return fn(...args);
      } finally {
        setFrame(prev);
      }
    };
  }

  disable() {
    this.#enabled = false;
    const prev = getFrame();
    const next = frameWithout(prev, this);
    if (next !== prev) setFrame(next);
  }

  getStore() {
    if (!this.#enabled) return undefined;
    const frame = getFrame();
    return frame && frame.has(this) ? frame.get(this) : this.#defaultValue;
  }

  enterWith(store) {
    this.#enabled = true;
    setFrame(frameWith(getFrame(), this, store));
  }

  run(store, callback, ...args) {
    this.#enabled = true;
    const prev = getFrame();
    setFrame(frameWith(prev, this, store));
    try {
      return callback(...args);
    } finally {
      setFrame(prev);
    }
  }

  exit(callback, ...args) {
    const prev = getFrame();
    // Inside `exit` the store reads as `undefined`, even with a defaultValue.
    const next = this.#defaultValue === undefined ? frameWithout(prev, this) : frameWith(prev, this, undefined);
    if (next === prev) return callback(...args);
    setFrame(next);
    try {
      return callback(...args);
    } finally {
      setFrame(prev);
    }
  }

  withScope(store) {
    return new RunScope(this, store);
  }
}

const asyncHooks = {
  AsyncLocalStorage,
  createHook,
  executionAsyncId,
  triggerAsyncId,
  executionAsyncResource,
  asyncWrapProviders,
  AsyncResource,
};

export default asyncHooks;
