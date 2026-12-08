// node:worker_threads — single-thread sandboxed worker_threads surface.
// Zero RegExp literals (runtime source rule).
import { EventEmitter } from 'node:events';

const core = __es.node_core;
const { makeNodeError, ERR_INVALID_ARG_TYPE } = core.errors;

export const isMainThread = true;
export const threadId = 0;
export const parentPort = null;
export const workerData = null;
export const resourceLimits = Object.freeze({});
export const SHARE_ENV = Symbol.for('nodejs.worker_threads.SHARE_ENV');
export const MessageChannel = globalThis.MessageChannel;
export const MessagePort = globalThis.MessagePort;

const _envData = new Map();
const _untransferable = new WeakSet();
const _uncloneable = new WeakSet();

export function getEnvironmentData(key) {
  return _envData.get(key);
}

export function setEnvironmentData(key, value) {
  if (value === undefined) _envData.delete(key);
  else _envData.set(key, value);
}

export function markAsUntransferable(object) {
  if (object !== null && (typeof object === 'object' || typeof object === 'function')) {
    _untransferable.add(object);
  }
}

export function isMarkedAsUntransferable(object) {
  if (object !== null && (typeof object === 'object' || typeof object === 'function')) {
    return _untransferable.has(object);
  }
  return false;
}

export function markAsUncloneable(object) {
  if (object !== null && (typeof object === 'object' || typeof object === 'function')) {
    _uncloneable.add(object);
  }
}

export function moveMessagePortToContext(port, _contextifiedSandbox) {
  return port;
}

export function receiveMessageOnPort(_port) {
  return undefined;
}

const _channels = new Map();

export class BroadcastChannel extends EventTarget {
  constructor(name) {
    super();
    this.name = String(name);
    this._closed = false;
    this.onmessage = null;
    this.onmessageerror = null;
    let set = _channels.get(this.name);
    if (!set) {
      set = new Set();
      _channels.set(this.name, set);
    }
    set.add(this);
  }

  postMessage(message) {
    if (this._closed) {
      throw makeNodeError(Error, 'ERR_INVALID_STATE', 'BroadcastChannel is closed');
    }
    const set = _channels.get(this.name);
    if (!set) return;
    const targets = Array.from(set);
    for (let i = 0; i < targets.length; i++) {
      const target = targets[i];
      if (target === this || target._closed) continue;
      const cloned = typeof structuredClone === 'function' ? structuredClone(message) : message;
      queueMicrotask(() => {
        if (target._closed) return;
        const ev = typeof MessageEvent === 'function'
          ? new MessageEvent('message', { data: cloned })
          : Object.assign(new Event('message'), { data: cloned });
        if (typeof target.onmessage === 'function') target.onmessage(ev);
        target.dispatchEvent(ev);
      });
    }
  }

  close() {
    if (this._closed) return;
    this._closed = true;
    const set = _channels.get(this.name);
    if (set) {
      set.delete(this);
      if (set.size === 0) _channels.delete(this.name);
    }
  }

  ref() { return this; }
  unref() { return this; }
}

export class Worker extends EventEmitter {
  constructor(filename, _options) {
    super();
    if (typeof filename !== 'string' && !(filename instanceof URL)) {
      throw ERR_INVALID_ARG_TYPE('filename', ['string', 'URL'], filename);
    }
    throw makeNodeError(
      Error,
      'ERR_NOT_IMPLEMENTED',
      'worker_threads.Worker is not supported in this sandboxed runtime',
    );
  }
}

const workerThreadsExports = {
  isMainThread,
  threadId,
  parentPort,
  workerData,
  resourceLimits,
  SHARE_ENV,
  MessageChannel,
  MessagePort,
  BroadcastChannel,
  Worker,
  getEnvironmentData,
  setEnvironmentData,
  markAsUntransferable,
  isMarkedAsUntransferable,
  markAsUncloneable,
  moveMessagePortToContext,
  receiveMessageOnPort,
};

export default workerThreadsExports;
