// Node.js compatibility: shared internals and the `events` module.
// Runs first among the node_compat preludes; later files reuse `__es.node_core`.
(function () {
  'use strict';
  const core = __es.node_core = __es.node_core || Object.create(null);

  const ObjectDefineProperty = Object.defineProperty;
  const ReflectApply = Reflect.apply;
  const call0 = __es.call0;
  const call1 = __es.call1;
  const call2 = __es.call2;
  const call3 = __es.call3;
  // Capture the realm's intrinsic before user code can replace Function.
  // vm.compileFunction follows exactly the same dynamic compilation policy.
  const FunctionConstructor = Function;
  core.compileFunction = function (args) {
    const fn = ReflectApply(FunctionConstructor, undefined, args);
    ObjectDefineProperty(fn, 'name', { value: '' });
    return fn;
  };
  const ReflectOwnKeys = Reflect.ownKeys;
  const ArrayIsArray = Array.isArray;
  const NumberIsNaN = Number.isNaN;
  const NumberIsInteger = Number.isInteger;
  const kDispose = typeof Symbol.dispose === 'symbol' ? Symbol.dispose : Symbol.for('nodejs.dispose');
  const kAsyncDispose = typeof Symbol.asyncDispose === 'symbol' ? Symbol.asyncDispose : Symbol.for('nodejs.asyncDispose');
  core.kDispose = kDispose;
  core.kAsyncDispose = kAsyncDispose;
  core.kEmptyObject = Object.freeze(Object.create(null));

  // ---------------------------------------------------------------------------
  // Minimal inspection used in error messages. A later util prelude may replace
  // `core.inspect`; callers always read it at call time.
  function fallbackInspect(value) {
    switch (typeof value) {
      case 'string': return value.indexOf("'") === -1 ? "'" + value + "'" : JSON.stringify(value);
      case 'number': return value === 0 && 1 / value < 0 ? '-0' : '' + value;
      case 'bigint': return value + 'n';
      case 'symbol': return value.toString();
      case 'function': return value.name ? '[Function: ' + value.name + ']' : '[Function (anonymous)]';
      case 'undefined': return 'undefined';
      case 'boolean': return value ? 'true' : 'false';
    }
    if (value === null) return 'null';
    try {
      if (value instanceof Error) return value.stack || (value.name + ': ' + value.message);
      if (ArrayIsArray(value)) {
        const n = value.length, parts = [];
        for (let i = 0; i < n && i < 6; i++) {
          const v = value[i];
          parts.push(v !== null && typeof v === 'object' ? (ArrayIsArray(v) ? '[Array]' : '[Object]') : fallbackInspect(v));
        }
        if (n > 6) parts.push('... ' + (n - 6) + ' more items');
        return n === 0 ? '[]' : '[ ' + parts.join(', ') + ' ]';
      }
      const proto = Object.getPrototypeOf(value);
      const ctor = proto === null ? null : proto.constructor;
      const name = ctor && typeof ctor.name === 'string' && ctor.name !== '' ? ctor.name : null;
      const keys = Object.keys(value);
      const head = name === null ? '[Object: null prototype] ' : name === 'Object' ? '' : name + ' ';
      if (keys.length === 0) return head + '{}';
      const parts = [];
      for (let i = 0; i < keys.length && i < 6; i++) {
        const v = value[keys[i]];
        parts.push(keys[i] + ': ' + (v !== null && typeof v === 'object' ? (ArrayIsArray(v) ? '[Array]' : '[Object]') : fallbackInspect(v)));
      }
      if (keys.length > 6) parts.push('... ' + (keys.length - 6) + ' more items');
      return head + '{ ' + parts.join(', ') + ' }';
    } catch {
      return '[object]';
    }
  }
  if (typeof core.inspect !== 'function') core.inspect = fallbackInspect;
  function inspect(value) {
    try { return core.inspect(value); } catch { return fallbackInspect(value); }
  }

  // ---------------------------------------------------------------------------
  // Node-style errors.
  function makeNodeError(Base, code, message) {
    const error = new Base(message);
    ObjectDefineProperty(error, 'toString', {
      value: function toString() { return this.name + ' [' + code + ']: ' + this.message; },
      enumerable: false, writable: true, configurable: true,
    });
    error.code = code;
    return error;
  }

  const kTypes = ['string', 'function', 'number', 'object', 'Function', 'Object', 'boolean', 'bigint', 'symbol'];
  // /^([A-Z][a-z0-9]*)+$/ without a RegExp: the prelude is runtime code, so
  // a whole program's feature analysis does not link the RegExp engine for it.
  function isClassName(value) {
    const n = value.length;
    if (n === 0) return false;
    let c = value.charCodeAt(0);
    if (c < 65 || c > 90) return false;
    for (let i = 1; i < n; i++) {
      c = value.charCodeAt(i);
      if (!((c >= 65 && c <= 90) || (c >= 97 && c <= 122) || (c >= 48 && c <= 57))) return false;
    }
    return true;
  }

  function determineSpecificType(value) {
    if (value === null) return 'Received null';
    if (value === undefined) return 'Received undefined';
    switch (typeof value) {
      case 'bigint': return 'Received type bigint (' + value + 'n)';
      case 'number':
        if (value === 0) return 1 / value === -Infinity ? 'Received type number (-0)' : 'Received type number (0)';
        return 'Received type number (' + value + ')';
      case 'boolean': return value ? 'Received type boolean (true)' : 'Received type boolean (false)';
      case 'symbol': return 'Received type symbol (' + value.toString() + ')';
      case 'function': return 'Received function ' + value.name;
      case 'object': {
        let ctor;
        try { ctor = value.constructor; } catch { ctor = undefined; }
        if (ctor && typeof ctor === 'function' && 'name' in ctor) return 'Received an instance of ' + ctor.name;
        return 'Received ' + inspect(value);
      }
      case 'string': {
        if (value.length > 28) value = value.slice(0, 25) + '...';
        if (value.indexOf("'") === -1) return "Received type string ('" + value + "')";
        return 'Received type string (' + JSON.stringify(value) + ')';
      }
      default: {
        let s = inspect(value);
        if (s.length > 28) s = s.slice(0, 25) + '...';
        return 'Received type ' + typeof value + ' (' + s + ')';
      }
    }
  }

  function formatList(list, sep) {
    return list.length > 2 ? list.slice(0, -1).join(', ') + ', ' + sep + ' ' + list[list.length - 1]
      : list.join(' ' + sep + ' ');
  }

  function ERR_INVALID_ARG_TYPE(name, expected, actual) {
    if (!ArrayIsArray(expected)) expected = [expected];
    let msg = 'The ';
    if (name.endsWith(' argument')) msg += name + ' ';
    else msg += '"' + name + '" ' + (name.indexOf('.') !== -1 ? 'property' : 'argument') + ' ';
    msg += 'must be ';
    const types = [], instances = [], other = [];
    for (let i = 0; i < expected.length; i++) {
      const value = expected[i];
      if (kTypes.indexOf(value) !== -1) types.push(value.toLowerCase());
      else if (isClassName(value)) instances.push(value);
      else other.push(value);
    }
    if (instances.length > 0) {
      const pos = types.indexOf('object');
      if (pos !== -1) { types.splice(pos, 1); instances.push('Object'); }
    }
    if (types.length > 0) {
      if (types.length > 2) msg += 'one of type ' + formatList(types, 'or');
      else if (types.length === 2) msg += 'one of type ' + types[0] + ' or ' + types[1];
      else msg += 'of type ' + types[0];
      if (instances.length > 0 || other.length > 0) msg += ' or ';
    }
    if (instances.length > 0) {
      if (instances.length > 2) msg += 'an instance of ' + formatList(instances, 'or');
      else {
        msg += 'an instance of ' + instances[0];
        if (instances.length === 2) msg += ' or ' + instances[1];
      }
      if (other.length > 0) msg += ' or ';
    }
    if (other.length > 0) {
      if (other.length > 2) msg += 'one of ' + formatList(other, 'or');
      else if (other.length === 2) msg += 'one of ' + other[0] + ' or ' + other[1];
      else {
        if (other[0].toLowerCase() !== other[0]) msg += 'an ';
        msg += other[0];
      }
    }
    msg += '. ' + determineSpecificType(actual);
    return makeNodeError(TypeError, 'ERR_INVALID_ARG_TYPE', msg);
  }

  function addNumericalSeparator(val) {
    let res = '';
    let i = val.length;
    const start = val[0] === '-' ? 1 : 0;
    for (; i >= start + 4; i -= 3) res = '_' + val.slice(i - 3, i) + res;
    return val.slice(0, i) + res;
  }

  function ERR_OUT_OF_RANGE(str, range, input, replaceDefaultBoolean) {
    let msg = replaceDefaultBoolean ? str : 'The value of "' + str + '" is out of range.';
    let received;
    if (NumberIsInteger(input) && Math.abs(input) > 2 ** 32) {
      received = addNumericalSeparator(String(input));
    } else if (typeof input === 'bigint') {
      received = String(input);
      if (input > 2n ** 32n || input < -(2n ** 32n)) received = addNumericalSeparator(received);
      received += 'n';
    } else {
      received = inspect(input);
    }
    msg += ' It must be ' + range + '. Received ' + received;
    return makeNodeError(RangeError, 'ERR_OUT_OF_RANGE', msg);
  }

  function ERR_INVALID_ARG_VALUE(name, value, reason) {
    if (reason === undefined) reason = 'is invalid';
    const type = name.indexOf('.') !== -1 ? 'property' : 'argument';
    let inspected = inspect(value);
    if (inspected.length > 128) inspected = inspected.slice(0, 128) + '...';
    return makeNodeError(TypeError, 'ERR_INVALID_ARG_VALUE', 'The ' + type + " '" + name + "' " + reason + '. Received ' + inspected);
  }

  function ERR_UNHANDLED_ERROR(err) {
    const msg = 'Unhandled error.';
    return makeNodeError(Error, 'ERR_UNHANDLED_ERROR', err === undefined ? msg : msg + ' (' + err + ')');
  }

  class AbortError extends Error {
    constructor(message = 'The operation was aborted', options = undefined) {
      if (options !== undefined && typeof options !== 'object') throw ERR_INVALID_ARG_TYPE('options', 'Object', options);
      super(message, options);
      this.code = 'ABORT_ERR';
      this.name = 'AbortError';
    }
  }

  // Validators.
  function validateFunction(value, name) {
    if (typeof value !== 'function') throw ERR_INVALID_ARG_TYPE(name, 'Function', value);
  }
  function validateString(value, name) {
    if (typeof value !== 'string') throw ERR_INVALID_ARG_TYPE(name, 'string', value);
  }
  function validateBoolean(value, name) {
    if (typeof value !== 'boolean') throw ERR_INVALID_ARG_TYPE(name, 'boolean', value);
  }
  function validateObject(value, name, allowArray, allowFunction) {
    if (value === null || (typeof value !== 'object' && !(allowFunction && typeof value === 'function')) ||
        (!allowArray && ArrayIsArray(value))) {
      throw ERR_INVALID_ARG_TYPE(name, 'Object', value);
    }
  }
  function validateArray(value, name, minLength) {
    if (!ArrayIsArray(value)) throw ERR_INVALID_ARG_TYPE(name, 'Array', value);
    if (minLength !== undefined && value.length < minLength) {
      throw ERR_INVALID_ARG_VALUE(name, value, 'must be longer than ' + minLength);
    }
  }
  function validateNumber(value, name, min, max) {
    if (typeof value !== 'number') throw ERR_INVALID_ARG_TYPE(name, 'number', value);
    if ((min != null && value < min) || (max != null && value > max) ||
        ((min != null || max != null) && NumberIsNaN(value))) {
      throw ERR_OUT_OF_RANGE(name,
        (min != null ? '>= ' + min : '') + (min != null && max != null ? ' && ' : '') + (max != null ? '<= ' + max : ''),
        value);
    }
  }
  function validateInteger(value, name, min, max) {
    if (min === undefined) min = Number.MIN_SAFE_INTEGER;
    if (max === undefined) max = Number.MAX_SAFE_INTEGER;
    if (typeof value !== 'number') throw ERR_INVALID_ARG_TYPE(name, 'number', value);
    if (!NumberIsInteger(value)) throw ERR_OUT_OF_RANGE(name, 'an integer', value);
    if (value < min || value > max) throw ERR_OUT_OF_RANGE(name, '>= ' + min + ' && <= ' + max, value);
  }
  function validateAbortSignal(signal, name) {
    if (signal !== undefined && (signal === null || typeof signal !== 'object' || !('aborted' in signal))) {
      throw ERR_INVALID_ARG_TYPE(name, 'AbortSignal', signal);
    }
  }

  core.errors = {
    makeNodeError, ERR_INVALID_ARG_TYPE, ERR_OUT_OF_RANGE, ERR_INVALID_ARG_VALUE, ERR_UNHANDLED_ERROR,
    AbortError, determineSpecificType, addNumericalSeparator,
  };
  core.AbortError = AbortError;
  core.validators = {
    validateFunction, validateString, validateBoolean, validateObject, validateArray, validateNumber,
    validateInteger, validateAbortSignal,
  };

  // ---------------------------------------------------------------------------
  // FIFO queue with amortized O(1) shift; capacity is released once drained.
  class FixedQueue {
    constructor() { this._items = []; this._head = 0; }
    isEmpty() { return this._head === this._items.length; }
    get length() { return this._items.length - this._head; }
    push(value) { this._items.push(value); }
    shift() {
      const items = this._items;
      const head = this._head;
      if (head === items.length) return undefined;
      const value = items[head];
      items[head] = undefined;
      const next = head + 1;
      if (next === items.length) { this._items = []; this._head = 0; }
      else if (next >= 1024 && next * 2 >= items.length) { items.splice(0, next); this._head = 0; }
      else this._head = next;
      return value;
    }
    clear() { this._items = []; this._head = 0; }
  }
  core.FixedQueue = FixedQueue;

  // ---------------------------------------------------------------------------
  // EventEmitter.
  const kCapture = Symbol('kCapture');
  const kErrorMonitor = Symbol.for('events.errorMonitor');
  const kRejection = Symbol.for('nodejs.rejection');
  const kMaxEventTargetListeners = Symbol('events.maxEventTargetListeners');
  const kMaxEventTargetListenersWarned = Symbol('events.maxEventTargetListenersWarned');
  let defaultMaxListeners = 10;

  function checkListener(listener) {
    if (typeof listener !== 'function') throw ERR_INVALID_ARG_TYPE('listener', 'Function', listener);
  }

  function EventEmitter(opts) {
    EventEmitter.init.call(this, opts);
  }
  EventEmitter.prototype._events = undefined;
  EventEmitter.prototype._eventsCount = 0;
  EventEmitter.prototype._maxListeners = undefined;
  ObjectDefineProperty(EventEmitter.prototype, kCapture, { value: false, writable: true, enumerable: false });

  EventEmitter.EventEmitter = EventEmitter;
  EventEmitter.usingDomains = false;
  EventEmitter.captureRejectionSymbol = kRejection;
  EventEmitter.errorMonitor = kErrorMonitor;

  ObjectDefineProperty(EventEmitter, 'captureRejections', {
    get() { return EventEmitter.prototype[kCapture]; },
    set(value) {
      validateBoolean(value, 'EventEmitter.captureRejections');
      EventEmitter.prototype[kCapture] = value;
    },
    enumerable: true,
  });

  ObjectDefineProperty(EventEmitter, 'defaultMaxListeners', {
    enumerable: true,
    get() { return defaultMaxListeners; },
    set(arg) {
      if (typeof arg !== 'number' || arg < 0 || NumberIsNaN(arg)) {
        throw ERR_OUT_OF_RANGE('defaultMaxListeners', 'a non-negative number', arg);
      }
      defaultMaxListeners = arg;
    },
  });

  ObjectDefineProperty(EventEmitter, 'kMaxEventTargetListeners', {
    value: kMaxEventTargetListeners, enumerable: false, configurable: false, writable: false,
  });
  ObjectDefineProperty(EventEmitter, 'kMaxEventTargetListenersWarned', {
    value: kMaxEventTargetListenersWarned, enumerable: false, configurable: false, writable: false,
  });

  EventEmitter.init = function init(opts) {
    if (this._events === undefined || this._events === Object.getPrototypeOf(this)._events) {
      this._events = Object.create(null);
      this._eventsCount = 0;
    }
    this._maxListeners = this._maxListeners || undefined;
    if (opts != null && opts.captureRejections) {
      validateBoolean(opts.captureRejections, 'options.captureRejections');
      this[kCapture] = true;
    } else {
      this[kCapture] = EventEmitter.prototype[kCapture];
    }
  };

  // For pristine HTTP literals only. Their _eventsCount and _maxListeners
  // slots are already initialized. Keep the usual mutable null-prototype
  // table, including the real, removable internal finish listener.
  function initHttpEvents(target, finish) {
    target._events = finish === undefined ? { __proto__: null } : { __proto__: null, finish };
    target[kCapture] = false;
  }

  function isEventTarget(obj) {
    return obj != null && typeof obj.addEventListener === 'function' && typeof obj.on !== 'function';
  }

  function addCatch(that, promise, type, args) {
    try {
      const then = promise.then;
      if (typeof then === 'function') {
        ReflectApply(then, promise, [undefined, function (err) {
          const p = core.process;
          if (p && typeof p.nextTick === 'function') p.nextTick(emitUnhandledRejectionOrErr, that, err, type, args);
          else queueMicrotask(function () { emitUnhandledRejectionOrErr(that, err, type, args); });
        }]);
      }
    } catch (err) {
      that.emit('error', err);
    }
  }

  function emitUnhandledRejectionOrErr(ee, err, type, args) {
    if (typeof ee[kRejection] === 'function') {
      ReflectApply(ee[kRejection], ee, [err, type].concat(args));
    } else {
      const prev = ee[kCapture];
      try {
        ee[kCapture] = false;
        ee.emit('error', err);
      } finally {
        ee[kCapture] = prev;
      }
    }
  }

  EventEmitter.prototype.setMaxListeners = function setMaxListeners(n) {
    if (typeof n !== 'number' || n < 0 || NumberIsNaN(n)) throw ERR_OUT_OF_RANGE('n', 'a non-negative number', n);
    this._maxListeners = n;
    return this;
  };

  function _getMaxListeners(that) {
    if (that._maxListeners === undefined) return defaultMaxListeners;
    return that._maxListeners;
  }

  EventEmitter.prototype.getMaxListeners = function getMaxListeners() {
    return _getMaxListeners(this);
  };

  function throwUnhandled(er) {
    if (er instanceof Error) throw er;
    let stringified;
    try { stringified = inspect(er); } catch { stringified = er; }
    const err = ERR_UNHANDLED_ERROR(stringified);
    err.context = er;
    throw err;
  }

  // Calls with up to three arguments avoid materializing an argument array.
  EventEmitter.prototype.emit = function emit(type, a1, a2, a3) {
    const argc = arguments.length - 1;
    const events = this._events;
    let args;
    if (type === 'error') {
      let doError = true;
      if (events !== undefined) {
        if (events[kErrorMonitor] !== undefined) {
          args = argc <= 0 ? [] : Array.prototype.slice.call(arguments, 1);
          ReflectApply(this.emit, this, [kErrorMonitor].concat(args));
        }
        doError = events.error === undefined;
      }
      if (doError) throwUnhandled(argc > 0 ? a1 : undefined);
    } else if (events === undefined) {
      return false;
    }

    const handler = events[type];
    if (handler === undefined) return false;
    const capture = this[kCapture];

    if (typeof handler === 'function') {
      let result;
      if (argc <= 0) result = call0(handler, this);
      else if (argc === 1) result = call1(handler, this, a1);
      else if (argc === 2) result = call2(handler, this, a1, a2);
      else if (argc === 3) result = call3(handler, this, a1, a2, a3);
      else {
        if (args === undefined) args = Array.prototype.slice.call(arguments, 1);
        result = ReflectApply(handler, this, args);
      }
      if (capture && result !== undefined && result !== null) {
        addCatch(this, result, type, args !== undefined ? args : Array.prototype.slice.call(arguments, 1));
      }
    } else {
      const len = handler.length;
      // Servers often have two or three request/finish/close listeners.
      // Snapshot them before any runs, so adding/removing listeners during emit
      // still affects only the next dispatch. Keep promise rejection handling
      // on the full path.
      if (!capture && argc <= 2) {
        if (len === 2) {
          const first = handler[0], second = handler[1];
          if (argc <= 0) { call0(first, this); call0(second, this); }
          else if (argc === 1) { call1(first, this, a1); call1(second, this, a1); }
          else { call2(first, this, a1, a2); call2(second, this, a1, a2); }
          return true;
        }
        if (len === 3) {
          const first = handler[0], second = handler[1], third = handler[2];
          if (argc <= 0) { call0(first, this); call0(second, this); call0(third, this); }
          else if (argc === 1) { call1(first, this, a1); call1(second, this, a1); call1(third, this, a1); }
          else { call2(first, this, a1, a2); call2(second, this, a1, a2); call2(third, this, a1, a2); }
          return true;
        }
      }
      const listeners = arrayClone(handler);
      if (argc > 3 && args === undefined) args = Array.prototype.slice.call(arguments, 1);
      for (let i = 0; i < len; ++i) {
        const listener = listeners[i];
        let result;
        if (argc <= 0) result = call0(listener, this);
        else if (argc === 1) result = call1(listener, this, a1);
        else if (argc === 2) result = call2(listener, this, a1, a2);
        else if (argc === 3) result = call3(listener, this, a1, a2, a3);
        else result = ReflectApply(listener, this, args);
        if (capture && result !== undefined && result !== null) {
          addCatch(this, result, type, args !== undefined ? args : Array.prototype.slice.call(arguments, 1));
        }
      }
    }
    return true;
  };

  function _addListener(target, type, listener, prepend) {
    checkListener(listener);
    let events = target._events;
    let existing;
    if (events === undefined) {
      events = target._events = Object.create(null);
      target._eventsCount = 0;
    } else {
      if (events.newListener !== undefined) {
        target.emit('newListener', type, listener.listener ? listener.listener : listener);
        events = target._events;
      }
      existing = events[type];
    }

    if (existing === undefined) {
      events[type] = listener;
      ++target._eventsCount;
    } else {
      if (typeof existing === 'function') {
        existing = events[type] = prepend ? [listener, existing] : [existing, listener];
      } else if (prepend) {
        existing.unshift(listener);
      } else {
        existing.push(listener);
      }
      const m = _getMaxListeners(target);
      if (m > 0 && existing.length > m && !existing.warned) {
        existing.warned = true;
        let name;
        try {
          const ctor = target.constructor;
          name = ctor && typeof ctor.name === 'string' && ctor.name !== '' ? ctor.name : 'Object';
        } catch { name = 'Object'; }
        const w = new Error('Possible EventEmitter memory leak detected. ' + existing.length + ' ' +
          String(type) + ' listeners added to [' + name + ']. MaxListeners is ' + m +
          '. Use emitter.setMaxListeners() to increase limit');
        w.name = 'MaxListenersExceededWarning';
        w.emitter = target;
        w.type = type;
        w.count = existing.length;
        const p = core.process;
        if (p && typeof p.emitWarning === 'function') p.emitWarning(w);
      }
    }
    return target;
  }

  // The runtime adds an event's first listener, and removes its only one, for
  // an emitter whose state is plain data. They return false, with nothing
  // changed, when anything else needs the code here.
  const eventsAdd = __es.node_events_add;
  const eventsRemove = __es.node_events_remove;
  __es.node_events_names('_events', '_eventsCount', 'listener', 'newListener', 'removeListener');

  EventEmitter.prototype.addListener = function addListener(type, listener) {
    if (eventsAdd(this, type, listener)) return this;
    return _addListener(this, type, listener, false);
  };
  EventEmitter.prototype.on = EventEmitter.prototype.addListener;
  EventEmitter.prototype.prependListener = function prependListener(type, listener) {
    if (eventsAdd(this, type, listener)) return this;
    return _addListener(this, type, listener, true);
  };

  function _onceWrap(target, type, listener) {
    let fired = false;
    function wrapped() {
      if (!fired) {
        target.removeListener(type, wrapped);
        fired = true;
        if (arguments.length === 0) return call0(listener, target);
        return ReflectApply(listener, target, arguments);
      }
    }
    wrapped.listener = listener;
    return wrapped;
  }

  EventEmitter.prototype.once = function once(type, listener) {
    checkListener(listener);
    this.on(type, _onceWrap(this, type, listener));
    return this;
  };
  EventEmitter.prototype.prependOnceListener = function prependOnceListener(type, listener) {
    checkListener(listener);
    this.prependListener(type, _onceWrap(this, type, listener));
    return this;
  };

  EventEmitter.prototype.removeListener = function removeListener(type, listener) {
    if (eventsRemove(this, type, listener)) return this;
    checkListener(listener);
    const events = this._events;
    if (events === undefined) return this;
    const list = events[type];
    if (list === undefined) return this;

    if (list === listener || list.listener === listener) {
      this._eventsCount -= 1;
      if (this._eventsCount === 0) {
        this._events = Object.create(null);
      } else {
        delete events[type];
        if (events.removeListener) this.emit('removeListener', type, list.listener || listener);
      }
    } else if (typeof list !== 'function') {
      let position = -1;
      for (let i = list.length - 1; i >= 0; i--) {
        if (list[i] === listener || list[i].listener === listener) {
          position = i;
          break;
        }
      }
      if (position < 0) return this;
      if (position === 0) list.shift();
      else list.splice(position, 1);
      if (list.length === 1) events[type] = list[0];
      if (events.removeListener !== undefined) this.emit('removeListener', type, listener);
    }
    return this;
  };
  EventEmitter.prototype.off = EventEmitter.prototype.removeListener;

  EventEmitter.prototype.removeAllListeners = function removeAllListeners(type) {
    const events = this._events;
    if (events === undefined) return this;

    if (events.removeListener === undefined) {
      if (arguments.length === 0) {
        this._events = Object.create(null);
        this._eventsCount = 0;
      } else if (events[type] !== undefined) {
        if (--this._eventsCount === 0) this._events = Object.create(null);
        else delete events[type];
      }
      return this;
    }

    if (arguments.length === 0) {
      const keys = ReflectOwnKeys(events);
      for (let i = 0; i < keys.length; i++) {
        const key = keys[i];
        if (key === 'removeListener') continue;
        this.removeAllListeners(key);
      }
      this.removeAllListeners('removeListener');
      this._events = Object.create(null);
      this._eventsCount = 0;
      return this;
    }

    const listeners = events[type];
    if (typeof listeners === 'function') {
      this.removeListener(type, listeners);
    } else if (listeners !== undefined) {
      for (let i = listeners.length - 1; i >= 0; i--) this.removeListener(type, listeners[i]);
    }
    return this;
  };

  function _listeners(target, type, unwrap) {
    const events = target._events;
    if (events === undefined) return [];
    const evlistener = events[type];
    if (evlistener === undefined) return [];
    if (typeof evlistener === 'function') return unwrap ? [evlistener.listener || evlistener] : [evlistener];
    return unwrap ? unwrapListeners(evlistener) : arrayClone(evlistener);
  }

  EventEmitter.prototype.listeners = function listeners(type) {
    return _listeners(this, type, true);
  };
  EventEmitter.prototype.rawListeners = function rawListeners(type) {
    return _listeners(this, type, false);
  };

  function listenerCount(type, listener) {
    const events = this._events;
    if (events !== undefined) {
      const evlistener = events[type];
      if (typeof evlistener === 'function') {
        if (listener != null) return listener === evlistener || listener === evlistener.listener ? 1 : 0;
        return 1;
      } else if (evlistener !== undefined) {
        if (listener != null) {
          let matching = 0;
          for (let i = 0, l = evlistener.length; i < l; i++) {
            if (evlistener[i] === listener || evlistener[i].listener === listener) matching++;
          }
          return matching;
        }
        return evlistener.length;
      }
    }
    return 0;
  }
  EventEmitter.prototype.listenerCount = listenerCount;

  EventEmitter.listenerCount = function (emitter, type) {
    if (typeof emitter.listenerCount === 'function') return emitter.listenerCount(type);
    return listenerCount.call(emitter, type);
  };

  EventEmitter.prototype.eventNames = function eventNames() {
    return this._eventsCount > 0 ? ReflectOwnKeys(this._events) : [];
  };

  function arrayClone(arr) {
    switch (arr.length) {
      case 2: return [arr[0], arr[1]];
      case 3: return [arr[0], arr[1], arr[2]];
      case 4: return [arr[0], arr[1], arr[2], arr[3]];
      case 5: return [arr[0], arr[1], arr[2], arr[3], arr[4]];
      case 6: return [arr[0], arr[1], arr[2], arr[3], arr[4], arr[5]];
    }
    return arr.slice();
  }

  function unwrapListeners(arr) {
    const ret = arrayClone(arr);
    for (let i = 0; i < ret.length; ++i) {
      const orig = ret[i].listener;
      if (typeof orig === 'function') ret[i] = orig;
    }
    return ret;
  }

  // ---------------------------------------------------------------------------
  // Module-level helpers.
  function getEventListeners(emitterOrTarget, type) {
    if (emitterOrTarget != null && typeof emitterOrTarget.listeners === 'function') {
      return emitterOrTarget.listeners(type);
    }
    if (isEventTarget(emitterOrTarget)) {
      // Native EventTarget listener lists are not observable from JS.
      return [];
    }
    throw ERR_INVALID_ARG_TYPE('emitter', ['EventEmitter', 'EventTarget'], emitterOrTarget);
  }

  function getMaxListeners(emitterOrTarget) {
    if (emitterOrTarget != null && typeof emitterOrTarget.getMaxListeners === 'function') {
      return _getMaxListeners(emitterOrTarget);
    }
    if (isEventTarget(emitterOrTarget)) {
      const v = emitterOrTarget[kMaxEventTargetListeners];
      return v === undefined ? defaultMaxListeners : v;
    }
    throw ERR_INVALID_ARG_TYPE('emitter', ['EventEmitter', 'EventTarget'], emitterOrTarget);
  }

  function setMaxListeners(n, ...eventTargets) {
    if (n === undefined) n = defaultMaxListeners;
    if (typeof n !== 'number' || n < 0 || NumberIsNaN(n)) throw ERR_OUT_OF_RANGE('n', 'a non-negative number', n);
    if (eventTargets.length === 0) {
      defaultMaxListeners = n;
    } else {
      for (let i = 0; i < eventTargets.length; i++) {
        const target = eventTargets[i];
        if (target != null && typeof target.setMaxListeners === 'function') {
          target.setMaxListeners(n);
        } else if (isEventTarget(target)) {
          ObjectDefineProperty(target, kMaxEventTargetListeners, { value: n, writable: true, configurable: true, enumerable: false });
          ObjectDefineProperty(target, kMaxEventTargetListenersWarned, { value: false, writable: true, configurable: true, enumerable: false });
        } else {
          throw ERR_INVALID_ARG_TYPE('eventTargets', ['EventEmitter', 'EventTarget'], target);
        }
      }
    }
  }

  function eventTargetAgnosticRemoveListener(emitter, name, listener, flags) {
    if (typeof emitter.removeListener === 'function') emitter.removeListener(name, listener);
    else if (typeof emitter.removeEventListener === 'function') emitter.removeEventListener(name, listener, flags);
    else throw ERR_INVALID_ARG_TYPE('emitter', 'EventEmitter', emitter);
  }

  function eventTargetAgnosticAddListener(emitter, name, listener, flags) {
    if (typeof emitter.on === 'function') {
      if (flags && flags.once) emitter.once(name, listener);
      else emitter.on(name, listener);
    } else if (typeof emitter.addEventListener === 'function') {
      emitter.addEventListener(name, listener, flags);
    } else {
      throw ERR_INVALID_ARG_TYPE('emitter', 'EventEmitter', emitter);
    }
  }

  const kOnceFlags = Object.freeze({ once: true });

  async function once(emitter, name, options) {
    if (options === undefined) options = core.kEmptyObject;
    validateObject(options, 'options');
    const signal = options.signal;
    validateAbortSignal(signal, 'options.signal');
    if (signal && signal.aborted) throw new AbortError(undefined, { cause: signal.reason });
    return new Promise((resolve, reject) => {
      const errorListener = (err) => {
        emitter.removeListener(name, resolver);
        if (signal != null) eventTargetAgnosticRemoveListener(signal, 'abort', abortListener);
        reject(err);
      };
      const resolver = function () {
        if (typeof emitter.removeListener === 'function') emitter.removeListener('error', errorListener);
        if (signal != null) eventTargetAgnosticRemoveListener(signal, 'abort', abortListener);
        const args = new Array(arguments.length);
        for (let i = 0; i < args.length; i++) args[i] = arguments[i];
        resolve(args);
      };
      eventTargetAgnosticAddListener(emitter, name, resolver, kOnceFlags);
      if (name !== 'error' && typeof emitter.once === 'function') {
        emitter.once('error', errorListener);
      }
      function abortListener() {
        eventTargetAgnosticRemoveListener(emitter, name, resolver);
        eventTargetAgnosticRemoveListener(emitter, 'error', errorListener);
        reject(new AbortError(undefined, { cause: signal ? signal.reason : undefined }));
      }
      if (signal != null) eventTargetAgnosticAddListener(signal, 'abort', abortListener, kOnceFlags);
    });
  }

  let AsyncIteratorPrototype;
  function asyncIteratorPrototype() {
    if (AsyncIteratorPrototype === undefined) {
      AsyncIteratorPrototype = Object.getPrototypeOf(Object.getPrototypeOf(async function* () {}).prototype);
    }
    return AsyncIteratorPrototype;
  }

  function createIterResult(value, done) {
    return { value, done };
  }

  function on(emitter, event, options) {
    if (options === undefined) options = core.kEmptyObject;
    validateObject(options, 'options');
    const signal = options.signal;
    validateAbortSignal(signal, 'options.signal');
    if (signal && signal.aborted) throw new AbortError(undefined, { cause: signal.reason });

    const highWatermark = options.highWaterMark !== undefined ? options.highWaterMark
      : options.highWatermark !== undefined ? options.highWatermark : Number.MAX_SAFE_INTEGER;
    validateInteger(highWatermark, 'options.highWaterMark', 1);
    const lowWatermark = options.lowWaterMark !== undefined ? options.lowWaterMark
      : options.lowWatermark !== undefined ? options.lowWatermark : 1;
    validateInteger(lowWatermark, 'options.lowWaterMark', 1);

    const unconsumedEvents = new FixedQueue();
    const unconsumedPromises = new FixedQueue();
    let paused = false;
    let error = null;
    let finished = false;
    let size = 0;
    const listeners = [];

    function addListener(target, name, listener, flags) {
      eventTargetAgnosticAddListener(target, name, listener, flags);
      listeners.push([target, name, listener, flags]);
    }
    function removeAll() {
      while (listeners.length > 0) {
        const l = listeners.pop();
        eventTargetAgnosticRemoveListener(l[0], l[1], l[2], l[3]);
      }
    }
    function eventHandler(value) {
      if (unconsumedPromises.isEmpty()) {
        size++;
        if (!paused && size > highWatermark) {
          paused = true;
          if (typeof emitter.pause === 'function') emitter.pause();
        }
        unconsumedEvents.push(value);
      } else {
        unconsumedPromises.shift().resolve(createIterResult(value, false));
      }
    }
    function errorHandler(err) {
      if (unconsumedPromises.isEmpty()) error = err;
      else unconsumedPromises.shift().reject(err);
      closeHandler();
    }
    function closeHandler() {
      removeAll();
      finished = true;
      const doneResult = createIterResult(undefined, true);
      while (!unconsumedPromises.isEmpty()) unconsumedPromises.shift().resolve(doneResult);
      return Promise.resolve(doneResult);
    }
    function abortListener() {
      errorHandler(new AbortError(undefined, { cause: signal ? signal.reason : undefined }));
    }

    const iterator = Object.setPrototypeOf({
      next() {
        if (size) {
          const value = unconsumedEvents.shift();
          size--;
          if (paused && size < lowWatermark) {
            if (typeof emitter.resume === 'function') emitter.resume();
            paused = false;
          }
          return Promise.resolve(createIterResult(value, false));
        }
        if (error) {
          const p = Promise.reject(error);
          error = null;
          return p;
        }
        if (finished) return closeHandler();
        return new Promise(function (resolve, reject) {
          unconsumedPromises.push({ resolve, reject });
        });
      },
      return() {
        return closeHandler();
      },
      throw(err) {
        if (!err || !(err instanceof Error)) throw ERR_INVALID_ARG_TYPE('EventEmitter.AsyncIterator', 'Error', err);
        errorHandler(err);
      },
      [Symbol.asyncIterator]() {
        return this;
      },
    }, asyncIteratorPrototype());

    addListener(emitter, event, options[kFirstEventParam] ? eventHandler : function () {
      const args = new Array(arguments.length);
      for (let i = 0; i < args.length; i++) args[i] = arguments[i];
      return eventHandler(args);
    });
    if (event !== 'error' && typeof emitter.on === 'function') addListener(emitter, 'error', errorHandler);
    const closeEvents = options.close;
    if (closeEvents !== undefined && closeEvents !== null && closeEvents.length) {
      for (let i = 0; i < closeEvents.length; i++) addListener(emitter, closeEvents[i], closeHandler);
    }
    if (signal) addListener(signal, 'abort', abortListener, kOnceFlags);
    return iterator;
  }
  const kFirstEventParam = Symbol('nodejs.kFirstEventParam');

  function addAbortListener(signal, listener) {
    if (signal === undefined) throw ERR_INVALID_ARG_TYPE('signal', 'AbortSignal', signal);
    validateAbortSignal(signal, 'signal');
    validateFunction(listener, 'listener');
    let removeEventListener;
    if (signal.aborted) {
      queueMicrotask(() => listener());
    } else {
      signal.addEventListener('abort', listener, kOnceFlags);
      removeEventListener = () => { signal.removeEventListener('abort', listener); };
    }
    const disposable = Object.create(null);
    disposable[kDispose] = function () {
      if (removeEventListener !== undefined) {
        removeEventListener();
        removeEventListener = undefined;
      }
    };
    return disposable;
  }

  EventEmitter.once = once;
  EventEmitter.on = on;
  EventEmitter.getEventListeners = getEventListeners;
  EventEmitter.getMaxListeners = getMaxListeners;
  EventEmitter.setMaxListeners = setMaxListeners;
  EventEmitter.addAbortListener = addAbortListener;

  // EventEmitterAsyncResource without async_hooks: keeps the public shape.
  class EventEmitterAsyncResource extends EventEmitter {
    constructor(options) {
      let name;
      if (typeof options === 'string') {
        name = options;
        options = undefined;
      } else {
        name = options && options.name !== undefined ? options.name : new.target.name;
      }
      super(options);
      this._asyncResourceName = name;
    }
    emitDestroy() {}
    get asyncId() { return 0; }
    get triggerAsyncId() { return 0; }
    get asyncResource() { return this; }
  }
  EventEmitter.EventEmitterAsyncResource = EventEmitterAsyncResource;

  // Pull one chunk at a time. A cancelled response must close the producer.
  core.iterableBody = function(iter) {
    let encoder;
    return new ReadableStream({
      async pull(controller) {
        const item = await iter.next();
        if (item.done) {
          controller.close();
        } else if (typeof item.value === 'string') {
          if (!encoder) encoder = new TextEncoder();
          controller.enqueue(encoder.encode(item.value));
        } else {
          controller.enqueue(item.value);
        }
      },
      cancel(reason) {
        if (typeof iter.return === 'function') return iter.return(reason);
      },
    });
  };
  core.EventEmitter = EventEmitter;
  core.events = EventEmitter;
  // Capture the initial hooks before an application can patch node:events,
  // even if it imports node:http much later.
  const descriptor = Object.getOwnPropertyDescriptor;
  const ObjectGetPrototypeOf = Object.getPrototypeOf;
  const ObjectHasOwn = Object.hasOwn;
  const guard = __es.node_guard;
  const intact = __es.node_intact;

  // A native guard token pins the representation of its objects as well as
  // their properties. An engine-internal change (for example a compact object
  // becoming a dictionary) or a property that was added and removed again
  // invalidates it for good, though every hook is back to its original value.
  // Keep the original properties in flat records so such a guard can be
  // renewed. Only a comparison of every property can renew it.
  function saveHooks(objects) {
    const saved = [];
    for (let i = 0; i < objects.length; i++) {
      const object = objects[i];
      const keys = ReflectOwnKeys(object);
      const values = [];
      for (let j = 0; j < keys.length; j++) {
        const d = descriptor(object, keys[j]);
        const data = ObjectHasOwn(d, 'value');
        const flags = (d.enumerable ? 1 : 0) | (d.configurable ? 2 : 0) | (data ? (d.writable ? 12 : 4) : 0);
        values.push(flags, data ? d.value : d.get, data ? undefined : d.set);
      }
      saved.push(ObjectGetPrototypeOf(object), keys, values);
    }
    return saved;
  }

  function sameHook(a, b) {
    return a === b || (a !== a && b !== b);
  }

  function hooksUnchanged(objects, saved) {
    // Compare all the names first. A descriptor inherits from
    // Object.prototype, so an added name there must be seen before one is read.
    for (let i = 0; i < objects.length; i++) {
      if (ObjectGetPrototypeOf(objects[i]) !== saved[i * 3] ||
          ReflectOwnKeys(objects[i]).length !== saved[i * 3 + 1].length) return false;
    }
    for (let i = 0; i < objects.length; i++) {
      const keys = saved[i * 3 + 1];
      const values = saved[i * 3 + 2];
      for (let j = 0; j < keys.length; j++) {
        const d = descriptor(objects[i], keys[j]);
        if (d === undefined) return false;
        const data = ObjectHasOwn(d, 'value');
        const flags = (d.enumerable ? 1 : 0) | (d.configurable ? 2 : 0) | (data ? (d.writable ? 12 : 4) : 0);
        if (flags !== values[j * 3] || !sameHook(data ? d.value : d.get, values[j * 3 + 1]) ||
            !sameHook(data ? undefined : d.set, values[j * 3 + 2])) return false;
      }
    }
    return true;
  }

  function hookGuard(objects) {
    const token = guard ? guard(objects) : null;
    return { __proto__: null, token, objects, saved: token ? saveHooks(objects) : null };
  }

  function renewHooks(hooks) {
    if (hooks.saved === null) return false;
    if (intact(hooks.token)) return true;
    if (!hooksUnchanged(hooks.objects, hooks.saved)) return false;
    hooks.token = guard(hooks.objects);
    return !!hooks.token;
  }

  core.eventsInternals = {
    kCapture, kFirstEventParam, eventTargetAgnosticAddListener, eventTargetAgnosticRemoveListener,
    ownValue(object, key) {
      const d = descriptor(object, key);
      return d && d.value;
    },
    global: globalThis, originalDate: Date, originalUTC: Date.prototype.toUTCString,
    originalNow: Date.now, hookGuard, renewHooks,
    initHttpEvents, originalObject: Object, setPrototypeOf: Object.setPrototypeOf, ReflectApply,
    originalJSON: JSON, originalJSONParse: JSON.parse, originalStringify: JSON.stringify,
    originalEncoder: globalThis.TextEncoder, originalEncode: globalThis.TextEncoder?.prototype?.encode,
    originalDecoder: globalThis.TextDecoder, originalDecode: globalThis.TextDecoder?.prototype?.decode,
    stringHooks: hookGuard([String.prototype]),
    httpHooks: hookGuard([Object.prototype, Function.prototype, EventEmitter, EventEmitter.prototype]),
    httpInitHooks: hookGuard([EventEmitter.init, Function.prototype[Symbol.hasInstance], Object]),
  };
})();
