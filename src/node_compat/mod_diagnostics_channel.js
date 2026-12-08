// node:diagnostics_channel — named pub/sub channels and tracing channels.
//
// Ported from Node.js lib/diagnostics_channel.js (MIT License, Copyright
// Joyent, Inc. and other Node contributors). Channels are cached by name in a
// Map, so `channel(name) === channel(name)` holds for the life of the program;
// a channel without subscribers or bound stores is only its name plus two
// undefined slots. Subscriber lists are copy-on-write, so publishing iterates
// a stable snapshot while handlers subscribe or unsubscribe.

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
  let shown = typeof value === 'string' ? `'${value}'` : typeof value === 'bigint' ? `${value}n` :
    typeof value === 'symbol' ? value.toString() : String(value);
  if (shown.length > 28) shown = `${shown.slice(0, 25)}...`;
  return ` Received type ${typeof value} (${shown})`;
}

// `expected` is the already formatted type description used when the shared
// Node error helpers are unavailable.
function invalidArgType(name, expectedList, expectedText, value) {
  if (coreErrors !== null) return coreErrors.ERR_INVALID_ARG_TYPE(name, expectedList, value);
  return makeNodeError(TypeError, 'ERR_INVALID_ARG_TYPE',
    `The "${name}" ${name.includes('.') ? 'property' : 'argument'} must be ${expectedText}.${describe(value)}`);
}

function validateFunction(value, name) {
  if (typeof value !== 'function') {
    throw invalidArgType(name, 'Function', 'of type function', value);
  }
}

// Errors thrown by subscribers or store transforms never interrupt the
// publisher; they surface as uncaught exceptions on the next tick.
function reportUncaught(err) {
  const process = globalThis.process;
  const thrower = () => { throw err; };
  if (process && typeof process.nextTick === 'function') process.nextTick(thrower);
  else queueMicrotask(thrower);
}

function defaultTransform(data) {
  return data;
}

function wrapStoreRun(store, data, next, transform) {
  return () => {
    let context;
    try {
      context = transform(data);
    } catch (err) {
      reportUncaught(err);
      return next();
    }
    return store.run(context, next);
  };
}

const channels = new Map();

export class Channel {
  constructor(name) {
    this._subscribers = undefined;
    this._stores = undefined;
    this.name = name;
    channels.set(name, this);
  }

  get hasSubscribers() {
    return (this._subscribers !== undefined && this._subscribers.length !== 0) ||
      (this._stores !== undefined && this._stores.size !== 0);
  }

  subscribe(subscription) {
    validateFunction(subscription, 'subscription');
    const current = this._subscribers;
    const next = current === undefined ? [] : current.slice();
    next.push(subscription);
    this._subscribers = next;
  }

  unsubscribe(subscription) {
    const current = this._subscribers;
    if (current === undefined) return false;
    const index = current.indexOf(subscription);
    if (index === -1) return false;
    if (current.length === 1) {
      this._subscribers = undefined;
    } else {
      const next = current.slice(0, index);
      for (let i = index + 1; i < current.length; i++) next.push(current[i]);
      this._subscribers = next;
    }
    return true;
  }

  bindStore(store, transform) {
    if (this._stores === undefined) this._stores = new Map();
    this._stores.set(store, transform);
  }

  unbindStore(store) {
    const stores = this._stores;
    if (stores === undefined || !stores.has(store)) return false;
    stores.delete(store);
    if (stores.size === 0) this._stores = undefined;
    return true;
  }

  publish(data) {
    const subscribers = this._subscribers;
    if (subscribers === undefined) return;
    for (let i = 0; i < subscribers.length; i++) {
      try {
        const onMessage = subscribers[i];
        onMessage(data, this.name);
      } catch (err) {
        reportUncaught(err);
      }
    }
  }

  runStores(data, fn, thisArg, ...args) {
    const stores = this._stores;
    if (stores === undefined) {
      this.publish(data);
      return Reflect.apply(fn, thisArg, args);
    }
    let run = () => {
      this.publish(data);
      return Reflect.apply(fn, thisArg, args);
    };
    for (const { 0: store, 1: transform } of stores) {
      run = wrapStoreRun(store, data, run, transform ?? defaultTransform);
    }
    return run();
  }
}

export function channel(name) {
  const existing = channels.get(name);
  if (existing !== undefined) return existing;
  if (typeof name !== 'string' && typeof name !== 'symbol') {
    throw invalidArgType('channel', ['string', 'symbol'], 'one of type string or symbol', name);
  }
  return new Channel(name);
}

export function subscribe(name, subscription) {
  return channel(name).subscribe(subscription);
}

export function unsubscribe(name, subscription) {
  return channel(name).unsubscribe(subscription);
}

export function hasSubscribers(name) {
  const existing = channels.get(name);
  return existing !== undefined && existing.hasSubscribers;
}

// ---------------------------------------------------------------------------
// TracingChannel

const traceEvents = ['start', 'end', 'asyncStart', 'asyncEnd', 'error'];

function tracingChannelFrom(nameOrChannels, name) {
  if (typeof nameOrChannels === 'string') {
    return channel(`tracing:${nameOrChannels}:${name}`);
  }
  if (typeof nameOrChannels === 'object' && nameOrChannels !== null) {
    const value = nameOrChannels[name];
    if (!(value instanceof Channel)) {
      throw invalidArgType(`nameOrChannels.${name}`, ['Channel'], 'an instance of Channel', value);
    }
    return value;
  }
  throw invalidArgType('nameOrChannels', ['string', 'object', 'TracingChannel'],
    'of type string or an instance of TracingChannel or Object', nameOrChannels);
}

export class TracingChannel {
  constructor(nameOrChannels) {
    for (let i = 0; i < traceEvents.length; i++) {
      const eventName = traceEvents[i];
      Object.defineProperty(this, eventName, {
        __proto__: null,
        value: tracingChannelFrom(nameOrChannels, eventName),
      });
    }
  }

  get hasSubscribers() {
    return this.start.hasSubscribers ||
      this.end.hasSubscribers ||
      this.asyncStart.hasSubscribers ||
      this.asyncEnd.hasSubscribers ||
      this.error.hasSubscribers;
  }

  subscribe(handlers) {
    for (let i = 0; i < traceEvents.length; i++) {
      const name = traceEvents[i];
      if (!handlers[name]) continue;
      this[name].subscribe(handlers[name]);
    }
  }

  unsubscribe(handlers) {
    let done = true;
    for (let i = 0; i < traceEvents.length; i++) {
      const name = traceEvents[i];
      if (!handlers[name]) continue;
      if (!this[name].unsubscribe(handlers[name])) done = false;
    }
    return done;
  }

  traceSync(fn, context = {}, thisArg, ...args) {
    if (!this.hasSubscribers) return Reflect.apply(fn, thisArg, args);
    const { start, end, error } = this;
    return start.runStores(context, () => {
      try {
        const result = Reflect.apply(fn, thisArg, args);
        context.result = result;
        return result;
      } catch (err) {
        context.error = err;
        error.publish(context);
        throw err;
      } finally {
        end.publish(context);
      }
    });
  }

  tracePromise(fn, context = {}, thisArg, ...args) {
    if (!this.hasSubscribers) return Reflect.apply(fn, thisArg, args);
    const { start, end, asyncStart, asyncEnd, error } = this;

    function reject(err) {
      context.error = err;
      error.publish(context);
      asyncStart.publish(context);
      asyncEnd.publish(context);
      return Promise.reject(err);
    }

    function resolve(result) {
      context.result = result;
      asyncStart.publish(context);
      asyncEnd.publish(context);
      return result;
    }

    return start.runStores(context, () => {
      try {
        let promise = Reflect.apply(fn, thisArg, args);
        // Convert thenables to native promises.
        if (!(promise instanceof Promise)) promise = Promise.resolve(promise);
        return Promise.prototype.then.call(promise, resolve, reject);
      } catch (err) {
        context.error = err;
        error.publish(context);
        throw err;
      } finally {
        end.publish(context);
      }
    });
  }

  traceCallback(fn, position = -1, context = {}, thisArg, ...args) {
    if (!this.hasSubscribers) return Reflect.apply(fn, thisArg, args);
    const { start, end, asyncStart, asyncEnd, error } = this;
    const index = position < 0 ? args.length + position : position;
    const callback = args[index];
    validateFunction(callback, 'callback');

    function wrappedCallback(err, res) {
      if (err) {
        context.error = err;
        error.publish(context);
      } else {
        context.result = res;
      }
      const callbackArgs = arguments;
      // runStores lets subscribers restore store context for the callback.
      return asyncStart.runStores(context, () => {
        try {
          return Reflect.apply(callback, this, callbackArgs);
        } finally {
          asyncEnd.publish(context);
        }
      });
    }

    args.splice(index, 1, wrappedCallback);

    return start.runStores(context, () => {
      try {
        return Reflect.apply(fn, thisArg, args);
      } catch (err) {
        context.error = err;
        error.publish(context);
        throw err;
      } finally {
        end.publish(context);
      }
    });
  }
}

export function tracingChannel(nameOrChannels) {
  return new TracingChannel(nameOrChannels);
}

const diagnosticsChannel = {
  channel,
  hasSubscribers,
  subscribe,
  tracingChannel,
  unsubscribe,
  Channel,
};

export default diagnosticsChannel;
