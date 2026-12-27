// node:async_hooks — AsyncLocalStorage and AsyncResource on async context
// frames.
//
// Under offscript the current frame lives in the host
// (`__es.node_async_frame_get/set`), which captures it when a promise
// reaction, microtask or timer is scheduled and restores it when that
// continuation runs. Each AsyncLocalStorage owns a unique integer slot;
// frames are immutable copy-on-write WasmGC arrays (dense for slots < 64,
// sparse beyond that) manipulated directly by `__es.node_als_*` without
// JS Map allocation or hash probing. Frames are never mutated after they
// are installed, so continuations that captured an older frame keep seeing
// it. Without the host hooks (e.g. under Node for differential testing) a
// module-local Map provides synchronous scoping only.

const hasHostFrames = typeof __es !== 'undefined' && __es !== null &&
  typeof __es.node_async_frame_get === 'function' &&
  typeof __es.node_async_frame_set === 'function';
const hasHostAls = hasHostFrames &&
  typeof __es.node_als_get === 'function' &&
  typeof __es.node_als_has === 'function' &&
  typeof __es.node_als_enter === 'function' &&
  typeof __es.node_als_delete === 'function';

let fallbackFrame = null;
const getFrame = hasHostFrames ? __es.node_async_frame_get : () => fallbackFrame;
const setFrame = hasHostFrames ? __es.node_async_frame_set : (frame) => { fallbackFrame = frame; };

let nextAlsSlot = 0;

function fallbackGet(slot, defaultValue) {
  if (slot < 0) return undefined;
  const frame = getFrame();
  return frame && frame.has(slot) ? frame.get(slot) : defaultValue;
}

function fallbackHas(slot) {
  if (slot < 0) return false;
  const frame = getFrame();
  return !!frame && frame.has(slot);
}

function fallbackEnter(slot, store) {
  const prev = getFrame();
  const next = prev ? new Map(prev) : new Map();
  next.set(slot, store);
  setFrame(next);
  return prev;
}

function fallbackDelete(slot) {
  const prev = getFrame();
  if (!prev || !prev.has(slot)) return prev;
  if (prev.size === 1) {
    setFrame(null);
    return prev;
  }
  const next = new Map(prev);
  next.delete(slot);
  setFrame(next);
  return prev;
}

const alsGet = hasHostAls ? __es.node_als_get : fallbackGet;
const alsHas = hasHostAls ? __es.node_als_has : fallbackHas;
const alsEnter = hasHostAls ? __es.node_als_enter : fallbackEnter;
const alsDelete = hasHostAls ? __es.node_als_delete : fallbackDelete;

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
  #slot;
  #hadStore;
  #previousStore;
  #disposed = false;

  constructor(storage, slot, store) {
    this.#storage = storage;
    const activeSlot = slot < 0 ? ~slot : slot;
    this.#slot = activeSlot;
    this.#hadStore = alsHas(activeSlot);
    this.#previousStore = this.#hadStore ? alsGet(activeSlot, undefined) : undefined;
    storage.enterWith(store);
  }

  dispose() {
    if (this.#disposed) return;
    this.#disposed = true;
    if (this.#hadStore) this.#storage.enterWith(this.#previousStore);
    else alsDelete(this.#slot);
  }

  [kDispose]() {
    this.dispose();
  }
}

export class AsyncLocalStorage {
  #defaultValue;
  #name;
  // Non-negative integer slot when enabled; bitwise complement (~slot < 0)
  // when disabled. Encodes both state and slot index in one private field.
  #slot;

  constructor(options = {}) {
    if (options === null || typeof options !== 'object') throw invalidArgType('options', 'Object', options);
    this.#defaultValue = options.defaultValue;
    this.#name = options.name !== undefined ? `${options.name}` : '';
    this.#slot = nextAlsSlot++;
  }

  get name() {
    return this.#name;
  }

  static bind(fn) {
    validateFunction(fn, 'fn');
    const captured = getFrame();
    return function bound() {
      const prev = getFrame();
      setFrame(captured);
      try {
        const n = arguments.length;
        if (n === 0) return fn.call(this);
        if (n === 1) return fn.call(this, arguments[0]);
        if (n === 2) return fn.call(this, arguments[0], arguments[1]);
        const args = [];
        for (let i = 0; i < n; i++) args.push(arguments[i]);
        return Reflect.apply(fn, this, args);
      } finally {
        setFrame(prev);
      }
    };
  }

  static snapshot() {
    const captured = getFrame();
    return function snapshot(fn) {
      const prev = getFrame();
      setFrame(captured);
      try {
        const n = arguments.length;
        if (n <= 1) return fn();
        if (n === 2) return fn(arguments[1]);
        if (n === 3) return fn(arguments[1], arguments[2]);
        const args = [];
        for (let i = 1; i < n; i++) args.push(arguments[i]);
        return fn(...args);
      } finally {
        setFrame(prev);
      }
    };
  }

  disable() {
    const slot = this.#slot;
    if (slot >= 0) {
      this.#slot = ~slot;
      alsDelete(slot);
    }
  }

  getStore() {
    return alsGet(this.#slot, this.#defaultValue);
  }

  enterWith(store) {
    let slot = this.#slot;
    if (slot < 0) this.#slot = slot = ~slot;
    alsEnter(slot, store);
  }

  run(store, callback) {
    let slot = this.#slot;
    if (slot < 0) this.#slot = slot = ~slot;
    const prev = alsEnter(slot, store);
    try {
      const n = arguments.length;
      if (n <= 2) return callback();
      if (n === 3) return callback(arguments[2]);
      if (n === 4) return callback(arguments[2], arguments[3]);
      const args = [];
      for (let i = 2; i < n; i++) args.push(arguments[i]);
      return callback(...args);
    } finally {
      setFrame(prev);
    }
  }

  exit(callback) {
    const slot = this.#slot;
    const activeSlot = slot < 0 ? ~slot : slot;
    // Inside `exit` the store reads as `undefined`, even with a defaultValue.
    const prev = this.#defaultValue === undefined
      ? alsDelete(activeSlot)
      : alsEnter(activeSlot, undefined);
    try {
      const n = arguments.length;
      if (n <= 1) return callback();
      if (n === 2) return callback(arguments[1]);
      if (n === 3) return callback(arguments[1], arguments[2]);
      const args = [];
      for (let i = 1; i < n; i++) args.push(arguments[i]);
      return callback(...args);
    } finally {
      setFrame(prev);
    }
  }

  withScope(store) {
    return new RunScope(this, this.#slot, store);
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
