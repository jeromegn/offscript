// node:stream — Readable, Writable, Duplex, Transform, PassThrough, pipeline,
// finished, compose, addAbortSignal, Readable operators and the WHATWG
// stream adapters (Readable/Writable/Duplex .fromWeb/.toWeb).
//
// A port of Node.js v24 lib/internal/streams/* (MIT). Event order, nextTick
// scheduling, error codes and the state objects (`_readableState`,
// `_writableState`, including Node's bit-packed flags with their boolean
// accessors) follow Node, so code that subclasses Duplex/Transform (net.Socket,
// zlib, http) or inspects stream state behaves the same.
//
// Shared runtime pieces come from `__es.node_core` (EventEmitter, Buffer,
// errors, validators, process.nextTick). No RegExp is used: the module is
// runtime source and must not pull the RegExp engine into whole programs.
import { StringDecoder } from 'node:string_decoder';
import * as consumersModule from 'node:stream/consumers';

const core = __es.node_core;
const EE = core.EventEmitter;
const Buffer = core.Buffer;
const FastBuffer = core.FastBuffer;
const kEmptyObject = core.kEmptyObject;
const kDispose = core.kDispose;
const kAsyncDispose = core.kAsyncDispose;
const AbortError = core.AbortError;
const {
  makeNodeError, ERR_INVALID_ARG_TYPE, ERR_INVALID_ARG_VALUE, ERR_OUT_OF_RANGE,
} = core.errors;
const {
  validateFunction, validateObject, validateAbortSignal, validateInteger, validateBoolean,
} = core.validators;
const processObject = core.process;
const nextTick = processObject.nextTick;
const addAbortListener = EE.addAbortListener;

const ObjectDefineProperty = Object.defineProperty;
const ObjectDefineProperties = Object.defineProperties;
const ObjectGetOwnPropertyDescriptor = Object.getOwnPropertyDescriptor;
const ObjectGetPrototypeOf = Object.getPrototypeOf;
const ObjectSetPrototypeOf = Object.setPrototypeOf;
const ObjectKeys = Object.keys;
const ArrayIsArray = Array.isArray;
const NumberIsInteger = Number.isInteger;
const NumberIsNaN = Number.isNaN;
const NumberParseInt = Number.parseInt;
const MathFloor = Math.floor;
const SymbolAsyncIterator = Symbol.asyncIterator;
const SymbolIterator = Symbol.iterator;
const SymbolHasInstance = Symbol.hasInstance;
const FunctionPrototypeSymbolHasInstance = Function.prototype[SymbolHasInstance];
const PromiseResolve = (value) => Promise.resolve(value);
const PromiseReject = (reason) => Promise.reject(reason);
const isArrayBufferView = ArrayBuffer.isView;
const FastBufferProto = FastBuffer.prototype;
const nativeIsUint8Array = typeof __es.node_is_uint8_array === 'function' ? __es.node_is_uint8_array : null;
const nativeBufSubarray = typeof __es.node_buf_subarray === 'function' ? __es.node_buf_subarray : null;
const nativeIsPromise = typeof __es.is_promise_object === 'function' ? __es.is_promise_object : null;
const nativePerformThen = typeof __es.promise_perform_then === 'function' ? __es.promise_perform_then : null;
const nativePromiseState = typeof __es.promise_state === 'function' ? __es.promise_state : null;
const nativePromiseResult = typeof __es.promise_result === 'function' ? __es.promise_result : null;
const call0 = __es.call0;
const call1 = __es.call1;
const call2 = __es.call2;
const call3 = __es.call3;
const eventOn = EE.prototype.on;
const eventRemoveListener = EE.prototype.removeListener;
const eventEmit = EE.prototype.emit;
const eventListenerCount = EE.prototype.listenerCount;
const TypedArrayProto = ObjectGetPrototypeOf(Uint8Array.prototype);
const getTypedArrayTag = ObjectGetOwnPropertyDescriptor(TypedArrayProto, Symbol.toStringTag).get;
const kCustomPromisify = Symbol.for('nodejs.util.promisify.custom');

const isUint8Array = nativeIsUint8Array !== null ? nativeIsUint8Array : function isUint8Array(value) {
  return isArrayBufferView(value) && getTypedArrayTag.call(value) === 'Uint8Array';
};

function hasReadableListeners(self) {
  if (self.listenerCount === eventListenerCount) {
    const events = self._events;
    if (events === undefined) return false;
    const list = events.readable;
    return list !== undefined && (typeof list === 'function' || list.length > 0);
  }
  return self.listenerCount('readable') > 0;
}

function hasDataListeners(self) {
  if (self.listenerCount === eventListenerCount) {
    const events = self._events;
    if (events === undefined) return false;
    const list = events.data;
    return list !== undefined && (typeof list === 'function' || list.length > 0);
  }
  return self.listenerCount('data') > 0;
}

const nop = () => {};

function once(callback) {
  let called = false;
  return function (...args) {
    if (called) return;
    called = true;
    return Reflect.apply(callback, this, args);
  };
}

function createDeferredPromise() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

// ---------------------------------------------------------------------------
// Errors (internal/errors codes used by streams).

const E_ = (Base, code, message) => makeNodeError(Base, code, message);
const ERR_STREAM_PUSH_AFTER_EOF = () => E_(Error, 'ERR_STREAM_PUSH_AFTER_EOF', 'stream.push() after EOF');
const ERR_STREAM_UNSHIFT_AFTER_END_EVENT = () =>
  E_(Error, 'ERR_STREAM_UNSHIFT_AFTER_END_EVENT', 'stream.unshift() after end event');
const ERR_METHOD_NOT_IMPLEMENTED = (name) =>
  E_(Error, 'ERR_METHOD_NOT_IMPLEMENTED', 'The ' + name + ' method is not implemented');
const ERR_STREAM_NULL_VALUES = () => E_(TypeError, 'ERR_STREAM_NULL_VALUES', 'May not write null values to stream');
const ERR_STREAM_WRITE_AFTER_END = () => E_(Error, 'ERR_STREAM_WRITE_AFTER_END', 'write after end');
const ERR_STREAM_DESTROYED = (name) =>
  E_(Error, 'ERR_STREAM_DESTROYED', 'Cannot call ' + name + ' after a stream was destroyed');
const ERR_STREAM_ALREADY_FINISHED = (name) =>
  E_(Error, 'ERR_STREAM_ALREADY_FINISHED', 'Cannot call ' + name + ' after a stream was finished');
const ERR_STREAM_CANNOT_PIPE = () => E_(Error, 'ERR_STREAM_CANNOT_PIPE', 'Cannot pipe, not readable');
const ERR_MULTIPLE_CALLBACK = () => E_(Error, 'ERR_MULTIPLE_CALLBACK', 'Callback called multiple times');
const ERR_STREAM_PREMATURE_CLOSE = () => E_(Error, 'ERR_STREAM_PREMATURE_CLOSE', 'Premature close');
const ERR_ILLEGAL_CONSTRUCTOR = () => E_(TypeError, 'ERR_ILLEGAL_CONSTRUCTOR', 'Illegal constructor');
const ERR_UNKNOWN_ENCODING = (enc) => E_(TypeError, 'ERR_UNKNOWN_ENCODING', 'Unknown encoding: ' + enc);
function ERR_INVALID_RETURN_VALUE(input, name, value) {
  let type;
  if (value != null && value.constructor != null && value.constructor.name) {
    type = 'instance of ' + value.constructor.name;
  } else {
    type = 'type ' + typeof value;
  }
  return E_(TypeError, 'ERR_INVALID_RETURN_VALUE',
    'Expected ' + input + ' to be returned from the "' + name + '" function but got ' + type + '.');
}
function ERR_MISSING_ARGS(...args) {
  let msg = 'The ';
  const len = args.length;
  const wrap = (a) => '"' + a + '"';
  args = args.map((a) => (ArrayIsArray(a) ? a.map(wrap).join(' or ') : wrap(a)));
  switch (len) {
    case 1: msg += args[0] + ' argument'; break;
    case 2: msg += args[0] + ' and ' + args[1] + ' arguments'; break;
    default:
      msg += args.slice(0, len - 1).join(', ');
      msg += ', and ' + args[len - 1] + ' arguments';
      break;
  }
  return E_(TypeError, 'ERR_MISSING_ARGS', msg + ' must be specified');
}

function aggregateTwoErrors(innerError, outerError) {
  if (innerError && outerError && innerError !== outerError) {
    if (ArrayIsArray(outerError.errors)) {
      outerError.errors.push(innerError);
      return outerError;
    }
    // eslint-disable-next-line no-restricted-syntax
    const err = new AggregateError([outerError, innerError], outerError.message);
    err.code = outerError.code;
    return err;
  }
  return innerError || outerError;
}

function abortErrorFromSignal(signal) {
  return new AbortError(undefined, { cause: signal.reason });
}

// ---------------------------------------------------------------------------
// internal/streams/utils

const kIsDestroyed = Symbol.for('nodejs.stream.destroyed');
const kIsErrored = Symbol.for('nodejs.stream.errored');
const kIsReadable = Symbol.for('nodejs.stream.readable');
const kIsWritable = Symbol.for('nodejs.stream.writable');
const kIsDisturbed = Symbol.for('nodejs.stream.disturbed');
const kOnConstructed = Symbol('kOnConstructed');
const kIsClosedPromise = Symbol.for('nodejs.webstream.isClosedPromise');
const kControllerErrorFunction = Symbol.for('nodejs.webstream.controllerErrorFunction');

// Flags shared by ReadableState and WritableState (bits 0..8).
const kState = Symbol('kState');
const kObjectMode = 1 << 0;
const kErrorEmitted = 1 << 1;
const kAutoDestroy = 1 << 2;
const kEmitClose = 1 << 3;
const kDestroyed = 1 << 4;
const kClosed = 1 << 5;
const kCloseEmitted = 1 << 6;
const kErrored = 1 << 7;
const kConstructed = 1 << 8;
const S_DESTROYED_OR_ERRORED = kDestroyed | kErrored;
const S_DESTROYED_CLOSED = kDestroyed | kClosed;
const S_DESTROYED_CONSTRUCTED = kDestroyed | kConstructed;
const S_ERROR_OR_CLOSE_EMITTED = kErrorEmitted | kCloseEmitted;
// Private HTTP presets. Skip the general options walk while keeping the
// mutable stream state, buffers and callbacks private to each message.
const httpIncoming = Symbol('httpIncoming');
const httpOutgoing = Symbol('httpOutgoing');
const kStream = Symbol('kStream');
const kSinglePipeDest = Symbol('kSinglePipeDest');
const kSinglePipeData = Symbol('kSinglePipeData');
const kSinglePipePause = Symbol('kSinglePipePause');
const kFastByteWrite = Symbol('kFastByteWrite');
const kFromWebPumping = Symbol('kFromWebPumping');
const { initHttpEvents, setPrototypeOf, ReflectApply, kCapture } = core.eventsInternals;

function emitData(stream, chunk) {
  const emitFn = stream.emit;
  if (emitFn === eventEmit) {
    const events = stream._events;
    if (events === undefined) return;
    const handler = events.data;
    if (handler === undefined) return;
    if (typeof handler === 'function' && !stream[kCapture]) {
      call1(handler, stream, chunk);
      return;
    }
  }
  call2(emitFn, stream, 'data', chunk);
}

function attachPromiseReactions(promise, onFulfilled, onRejected) {
  if (nativePerformThen !== null && nativeIsPromise !== null && nativeIsPromise(promise)) {
    nativePerformThen(promise, onFulfilled, onRejected, undefined, undefined, undefined);
  } else {
    promise.then(onFulfilled, onRejected);
  }
}

function isReadableNodeStream(obj, strict = false) {
  return !!(
    obj &&
    typeof obj.pipe === 'function' &&
    typeof obj.on === 'function' &&
    (!strict || (typeof obj.pause === 'function' && typeof obj.resume === 'function')) &&
    (!obj._writableState || (obj._readableState && obj._readableState.readable) !== false) &&
    (!obj._writableState || obj._readableState)
  );
}

function isWritableNodeStream(obj) {
  return !!(
    obj &&
    typeof obj.write === 'function' &&
    typeof obj.on === 'function' &&
    (!obj._readableState || (obj._writableState && obj._writableState.writable) !== false)
  );
}

function isDuplexNodeStream(obj) {
  return !!(
    obj &&
    (typeof obj.pipe === 'function' && obj._readableState) &&
    typeof obj.on === 'function' &&
    typeof obj.write === 'function'
  );
}

function isNodeStream(obj) {
  return (
    obj &&
    (
      obj._readableState ||
      obj._writableState ||
      (typeof obj.write === 'function' && typeof obj.on === 'function') ||
      (typeof obj.pipe === 'function' && typeof obj.on === 'function')
    )
  );
}

function isReadableStream(obj) {
  return !!(
    obj &&
    !isNodeStream(obj) &&
    typeof obj.pipeThrough === 'function' &&
    typeof obj.getReader === 'function' &&
    typeof obj.cancel === 'function'
  );
}

function isWritableStream(obj) {
  return !!(
    obj &&
    !isNodeStream(obj) &&
    typeof obj.getWriter === 'function' &&
    typeof obj.abort === 'function'
  );
}

function isTransformStream(obj) {
  return !!(
    obj &&
    !isNodeStream(obj) &&
    typeof obj.readable === 'object' &&
    typeof obj.writable === 'object'
  );
}

function isWebStream(obj) {
  return isReadableStream(obj) || isWritableStream(obj) || isTransformStream(obj);
}

function isIterable(obj, isAsync) {
  if (obj == null) return false;
  if (isAsync === true) return typeof obj[SymbolAsyncIterator] === 'function';
  if (isAsync === false) return typeof obj[SymbolIterator] === 'function';
  return typeof obj[SymbolAsyncIterator] === 'function' ||
    typeof obj[SymbolIterator] === 'function';
}

function isDestroyed(stream) {
  if (!isNodeStream(stream)) return null;
  const wState = stream._writableState;
  const rState = stream._readableState;
  const state = wState || rState;
  return !!(stream.destroyed || stream[kIsDestroyed] || (state && state.destroyed));
}

function isWritableEnded(stream) {
  if (!isWritableNodeStream(stream)) return null;
  if (stream.writableEnded === true) return true;
  const wState = stream._writableState;
  if (wState && wState.errored) return false;
  if (typeof (wState && wState.ended) !== 'boolean') return null;
  return wState.ended;
}

function isWritableFinished(stream, strict) {
  if (!isWritableNodeStream(stream)) return null;
  if (stream.writableFinished === true) return true;
  const wState = stream._writableState;
  if (wState && wState.errored) return false;
  if (typeof (wState && wState.finished) !== 'boolean') return null;
  return !!(
    wState.finished ||
    (strict === false && wState.ended === true && wState.length === 0)
  );
}

function isReadableEnded(stream) {
  if (!isReadableNodeStream(stream)) return null;
  if (stream.readableEnded === true) return true;
  const rState = stream._readableState;
  if (!rState || rState.errored) return false;
  if (typeof rState.ended !== 'boolean') return null;
  return rState.ended;
}

function isReadableFinished(stream, strict) {
  if (!isReadableNodeStream(stream)) return null;
  const rState = stream._readableState;
  if (rState && rState.errored) return false;
  if (typeof (rState && rState.endEmitted) !== 'boolean') return null;
  return !!(
    rState.endEmitted ||
    (strict === false && rState.ended === true && rState.length === 0)
  );
}

function isReadable(stream) {
  if (stream && stream[kIsReadable] != null) return stream[kIsReadable];
  if (typeof (stream && stream.readable) !== 'boolean') return null;
  if (isDestroyed(stream)) return false;
  return isReadableNodeStream(stream) &&
    stream.readable &&
    !isReadableFinished(stream);
}

function isWritable(stream) {
  if (stream && stream[kIsWritable] != null) return stream[kIsWritable];
  if (typeof (stream && stream.writable) !== 'boolean') return null;
  if (isDestroyed(stream)) return false;
  return isWritableNodeStream(stream) &&
    stream.writable &&
    !isWritableEnded(stream);
}

function isFinished(stream, opts) {
  if (!isNodeStream(stream)) return null;
  if (isDestroyed(stream)) return true;
  if ((opts == null || opts.readable !== false) && isReadable(stream)) return false;
  if ((opts == null || opts.writable !== false) && isWritable(stream)) return false;
  return true;
}

function isWritableErrored(stream) {
  if (!isNodeStream(stream)) return null;
  if (stream.writableErrored) return stream.writableErrored;
  const w = stream._writableState;
  return (w && w.errored) ?? null;
}

function isReadableErrored(stream) {
  if (!isNodeStream(stream)) return null;
  if (stream.readableErrored) return stream.readableErrored;
  const r = stream._readableState;
  return (r && r.errored) ?? null;
}

function isClosed(stream) {
  if (!isNodeStream(stream)) return null;
  if (typeof stream.closed === 'boolean') return stream.closed;
  const wState = stream._writableState;
  const rState = stream._readableState;
  if (typeof (wState && wState.closed) === 'boolean' || typeof (rState && rState.closed) === 'boolean') {
    return (wState && wState.closed) || (rState && rState.closed);
  }
  if (typeof stream._closed === 'boolean' && isOutgoingMessage(stream)) return stream._closed;
  return null;
}

function isOutgoingMessage(stream) {
  return (
    typeof stream._closed === 'boolean' &&
    typeof stream._defaultKeepAlive === 'boolean' &&
    typeof stream._removedConnection === 'boolean' &&
    typeof stream._removedContLen === 'boolean'
  );
}

function isServerResponse(stream) {
  return typeof stream._sent100 === 'boolean' && isOutgoingMessage(stream);
}

function isServerRequest(stream) {
  return (
    typeof stream._consuming === 'boolean' &&
    typeof stream._dumped === 'boolean' &&
    (stream.req == null ? undefined : stream.req.upgradeOrConnect) === undefined
  );
}

function willEmitClose(stream) {
  if (!isNodeStream(stream)) return null;
  const wState = stream._writableState;
  const rState = stream._readableState;
  const state = wState || rState;
  return (!state && isServerResponse(stream)) || !!(
    state && state.autoDestroy && state.emitClose && state.closed === false
  );
}

function isDisturbed(stream) {
  return !!(stream && (
    stream[kIsDisturbed] ??
    (stream.readableDidRead || stream.readableAborted)
  ));
}

function isErrored(stream) {
  if (!stream) return false;
  const r = stream._readableState;
  const w = stream._writableState;
  return !!(
    stream[kIsErrored] ??
    stream.readableErrored ??
    stream.writableErrored ??
    (r == null ? undefined : r.errorEmitted) ??
    (w == null ? undefined : w.errorEmitted) ??
    (r == null ? undefined : r.errored) ??
    (w == null ? undefined : w.errored)
  );
}

function isRequest(stream) {
  return stream && stream.setHeader && typeof stream.abort === 'function';
}

// ---------------------------------------------------------------------------
// internal/streams/state

let defaultHighWaterMarkBytes = 64 * 1024;
let defaultHighWaterMarkObjectMode = 16;

function highWaterMarkFrom(options, isDuplex, duplexKey) {
  return options.highWaterMark != null ? options.highWaterMark :
    isDuplex ? options[duplexKey] : null;
}

function getDefaultHighWaterMark(objectMode) {
  return objectMode ? defaultHighWaterMarkObjectMode : defaultHighWaterMarkBytes;
}

function setDefaultHighWaterMark(objectMode, value) {
  validateInteger(value, 'value', 0);
  if (objectMode) defaultHighWaterMarkObjectMode = value;
  else defaultHighWaterMarkBytes = value;
}

function getHighWaterMark(state, options, duplexKey, isDuplex) {
  const hwm = highWaterMarkFrom(options, isDuplex, duplexKey);
  if (hwm != null) {
    if (!NumberIsInteger(hwm) || hwm < 0) {
      const name = isDuplex ? 'options.' + duplexKey : 'options.highWaterMark';
      throw ERR_INVALID_ARG_VALUE(name, hwm);
    }
    return MathFloor(hwm);
  }
  return getDefaultHighWaterMark(state.objectMode);
}

// ---------------------------------------------------------------------------
// internal/streams/destroy

const kDestroy = Symbol('kDestroy');
const kConstruct = Symbol('kConstruct');

function checkError(err, w, r) {
  if (err) {
    err.stack; // eslint-disable-line no-unused-expressions
    if (w && !w.errored) w.errored = err;
    if (r && !r.errored) r.errored = err;
  }
}

function destroy(err, cb) {
  const r = this._readableState;
  const w = this._writableState;
  const s = w || r;
  if ((w && (w[kState] & kDestroyed) !== 0) || (r && (r[kState] & kDestroyed) !== 0)) {
    if (typeof cb === 'function') cb();
    return this;
  }
  checkError(err, w, r);
  if (w) w[kState] |= kDestroyed;
  if (r) r[kState] |= kDestroyed;
  if ((s[kState] & kConstructed) === 0) {
    this.once(kDestroy, function (er) {
      _destroy(this, aggregateTwoErrors(er, err), cb);
    });
  } else {
    _destroy(this, err, cb);
  }
  return this;
}

function finishDestroy(self, err, cb) {
  const r = self._readableState;
  const w = self._writableState;
  checkError(err, w, r);
  if (w) w[kState] |= kClosed;
  if (r) r[kState] |= kClosed;
  if (typeof cb === 'function') cb(err);
  if (err) nextTick(emitErrorCloseNT, self, err);
  else nextTick(emitCloseNT, self);
}

// The HTTP path may already have read _destroy, even if it was undefined.
function _destroy(self, err, cb, method) {
  let called = false;
  function onDestroy(err) {
    if (called) return;
    called = true;
    finishDestroy(self, err, cb);
  }
  try {
    if (arguments.length < 4) self._destroy(err || null, onDestroy);
    else ReflectApply(method, self, [err || null, onDestroy]);
  } catch (err) {
    onDestroy(err);
  }
}

// destroy() for the messages of a finished node:http exchange, without an
// error or a callback. `release` does the work of `method`, the built-in
// _destroy(), or returns false and has no effect. A replaced method, or a
// message that still holds something, takes the general path. Returns false,
// with no effect, if destroy() itself has more to do.
function destroyHttpWritable(stream, method, release) {
  const state = stream._writableState;
  if ((state[kState] & W_HTTP_DESTROY_MASK) !== kConstructed ||
      stream._readableState !== undefined) return false;
  destroyHttpMessage(stream, state, method, release);
  return true;
}

function destroyHttpReadable(stream, method, release) {
  const state = stream._readableState;
  if ((state[kState] & S_DESTROYED_CONSTRUCTED) !== kConstructed ||
      stream._writableState !== undefined) return false;
  destroyHttpMessage(stream, state, method, release);
  return true;
}

function destroyHttpMessage(stream, state, method, release) {
  state[kState] |= kDestroyed;
  let current;
  try {
    current = stream._destroy;
    if (current === method && release(stream)) {
      state[kState] |= kClosed;
      nextTick(emitHttpCloseNT, stream, state);
      return;
    }
  } catch (err) {
    finishDestroy(stream, err);
    return;
  }
  _destroy(stream, null, undefined, current);
}

// Fast-path destroy for a pristine HTTP (res, req) pair whose hooks and
// ownership were already validated by resFinishNT. Marks both destroyed+closed
// in one write each and shares a single 2-arg nextTick (no args array) unless
// res has a 'close' listener (which preserves res-then-req tick isolation).
function destroyHttpPair(res, req) {
  const wState = res._writableState;
  const rState = req._readableState;
  if (!wState || !rState) return false;
  const wf = wState[kState];
  const rf = rState[kState];
  if ((wf & W_HTTP_DESTROY_MASK) !== kConstructed ||
      (rf & S_DESTROYED_CONSTRUCTED) !== kConstructed) {
    return false;
  }
  wState[kState] = wf | S_DESTROYED_CLOSED;
  rState[kState] = rf | S_DESTROYED_CLOSED;
  nextTick(emitHttpPairCloseNT, res, req);
  return true;
}

function emitHttpCloseNT(stream, state) {
  const flags = state[kState] | kCloseEmitted;
  state[kState] = flags;
  if ((flags & kEmitClose) !== 0) {
    const emitFn = stream.emit;
    if (emitFn !== eventEmit) {
      call1(emitFn, stream, 'close');
    } else {
      const events = stream._events;
      if (events !== undefined && events.close !== undefined) call1(emitFn, stream, 'close');
    }
  }
}

function emitHttpPairCloseNT(res, req) {
  const wState = res._writableState;
  const wf = wState[kState] | kCloseEmitted;
  wState[kState] = wf;
  if ((wf & kEmitClose) !== 0) {
    const wEmit = res.emit;
    if (wEmit !== eventEmit) {
      nextTick(emitHttpCloseNT, req, req._readableState);
      call1(wEmit, res, 'close');
      return;
    }
    const wc = res._eventsCount;
    if (wc !== 0) {
      const wEvents = res._events;
      if (wEvents !== undefined && (wc !== 1 || wEvents.finish === undefined) && wEvents.close !== undefined) {
        nextTick(emitHttpCloseNT, req, req._readableState);
        call1(wEmit, res, 'close');
        return;
      }
    }
  }
  const rState = req._readableState;
  const rf = rState[kState] | kCloseEmitted;
  rState[kState] = rf;
  if ((rf & kEmitClose) !== 0) {
    const rEmit = req.emit;
    if (rEmit !== eventEmit || (req._eventsCount !== 0 && req._events !== undefined && req._events.close !== undefined)) {
      call1(rEmit, req, 'close');
    }
  }
}

function emitErrorCloseNT(self, err) {
  emitErrorNT(self, err);
  emitCloseNT(self);
}

function emitCloseNT(self) {
  const r = self._readableState;
  const w = self._writableState;
  let emitClose = false;
  if (w !== undefined) {
    const wf = w[kState] | kCloseEmitted;
    w[kState] = wf;
    if ((wf & kEmitClose) !== 0) emitClose = true;
  }
  if (r !== undefined) {
    const rf = r[kState] | kCloseEmitted;
    r[kState] = rf;
    if ((rf & kEmitClose) !== 0) emitClose = true;
  }
  if (emitClose) {
    const emitFn = self.emit;
    if (emitFn !== eventEmit) {
      call1(emitFn, self, 'close');
    } else {
      const events = self._events;
      if (events !== undefined && events.close !== undefined) call1(emitFn, self, 'close');
    }
  }
}

function emitErrorNT(self, err) {
  const r = self._readableState;
  const w = self._writableState;
  if ((w && (w[kState] & kErrorEmitted) !== 0) || (r && (r[kState] & kErrorEmitted) !== 0)) return;
  if (w) w[kState] |= kErrorEmitted;
  if (r) r[kState] |= kErrorEmitted;
  self.emit('error', err);
}

function undestroy() {
  const r = this._readableState;
  const w = this._writableState;
  if (r) {
    r.constructed = true;
    r.closed = false;
    r.closeEmitted = false;
    r.destroyed = false;
    r.errored = null;
    r.errorEmitted = false;
    r.reading = false;
    r.ended = r.readable === false;
    r.endEmitted = r.readable === false;
  }
  if (w) {
    w.constructed = true;
    w.destroyed = false;
    w.closed = false;
    w.closeEmitted = false;
    w.errored = null;
    w.errorEmitted = false;
    w.finalCalled = false;
    w.prefinished = false;
    w.ended = w.writable === false;
    w.ending = w.writable === false;
    w.finished = w.writable === false;
  }
}

function errorOrDestroy(stream, err, sync) {
  const r = stream._readableState;
  const w = stream._writableState;
  if ((w && (w[kState] ? (w[kState] & kDestroyed) !== 0 : w.destroyed)) ||
      (r && (r[kState] ? (r[kState] & kDestroyed) !== 0 : r.destroyed))) {
    return;
  }
  if ((r && (r[kState] & kAutoDestroy) !== 0) || (w && (w[kState] & kAutoDestroy) !== 0)) {
    stream.destroy(err);
  } else if (err) {
    err.stack; // eslint-disable-line no-unused-expressions
    if (w && (w[kState] & kErrored) === 0) w.errored = err;
    if (r && (r[kState] & kErrored) === 0) r.errored = err;
    if (sync) nextTick(emitErrorNT, stream, err);
    else emitErrorNT(stream, err);
  }
}

function construct(stream, cb) {
  if (typeof stream._construct !== 'function') return;
  const r = stream._readableState;
  const w = stream._writableState;
  if (r) r[kState] &= ~kConstructed;
  if (w) w[kState] &= ~kConstructed;
  stream.once(kConstruct, cb);
  if (stream.listenerCount(kConstruct) > 1) {
    // Duplex
    return;
  }
  nextTick(constructNT, stream);
}

function constructNT(stream) {
  let called = false;
  function onConstruct(err) {
    if (called) {
      errorOrDestroy(stream, err ?? ERR_MULTIPLE_CALLBACK());
      return;
    }
    called = true;
    const r = stream._readableState;
    const w = stream._writableState;
    const s = w || r;
    if (r) r[kState] |= kConstructed;
    if (w) w[kState] |= kConstructed;
    if (s.destroyed) stream.emit(kDestroy, err);
    else if (err) errorOrDestroy(stream, err, true);
    else stream.emit(kConstruct);
  }
  try {
    stream._construct((err) => {
      nextTick(onConstruct, err);
    });
  } catch (err) {
    nextTick(onConstruct, err);
  }
}

function emitCloseLegacy(stream) {
  stream.emit('close');
}

function emitErrorCloseLegacy(stream, err) {
  stream.emit('error', err);
  nextTick(emitCloseLegacy, stream);
}

// Normalize destroy for legacy streams and requests (stream.destroy / pipeline).
function destroyer(stream, err) {
  if (!stream || isDestroyed(stream)) return;
  if (!err && !isFinished(stream)) err = new AbortError();
  if (isServerRequest(stream)) {
    stream.socket = null;
    stream.destroy(err);
  } else if (isRequest(stream)) {
    stream.abort();
  } else if (isRequest(stream.req)) {
    stream.req.abort();
  } else if (typeof stream.destroy === 'function') {
    stream.destroy(err);
  } else if (typeof stream.close === 'function') {
    stream.close();
  } else if (err) {
    nextTick(emitErrorCloseLegacy, stream, err);
  } else {
    nextTick(emitCloseLegacy, stream);
  }
  if (!stream.destroyed) stream[kIsDestroyed] = true;
}

// ---------------------------------------------------------------------------
// internal/streams/legacy

function Stream(opts) {
  EE.call(this, opts);
}
ObjectSetPrototypeOf(Stream.prototype, EE.prototype);
ObjectSetPrototypeOf(Stream, EE);

Stream.prototype.pipe = function (dest, options) {
  const source = this;
  function ondata(chunk) {
    if (dest.writable && dest.write(chunk) === false && source.pause) source.pause();
  }
  source.on('data', ondata);
  function ondrain() {
    if (source.readable && source.resume) source.resume();
  }
  dest.on('drain', ondrain);
  // If the 'end' option is not supplied, dest.end() will be called when
  // source gets the 'end' or 'close' events. Only dest.end() once.
  if (!dest._isStdio && (!options || options.end !== false)) {
    source.on('end', onend);
    source.on('close', onclose);
  }
  let didOnEnd = false;
  function onend() {
    if (didOnEnd) return;
    didOnEnd = true;
    dest.end();
  }
  function onclose() {
    if (didOnEnd) return;
    didOnEnd = true;
    if (typeof dest.destroy === 'function') dest.destroy();
  }
  function onerror(er) {
    cleanup();
    if (typeof this.listenerCount === 'function' && this.listenerCount('error') === 0) {
      this.emit('error', er);
    }
  }
  prependListener(source, 'error', onerror);
  prependListener(dest, 'error', onerror);
  function cleanup() {
    source.removeListener('data', ondata);
    dest.removeListener('drain', ondrain);
    source.removeListener('end', onend);
    source.removeListener('close', onclose);
    source.removeListener('error', onerror);
    dest.removeListener('error', onerror);
    source.removeListener('end', cleanup);
    source.removeListener('close', cleanup);
    dest.removeListener('close', cleanup);
  }
  source.on('end', cleanup);
  source.on('close', cleanup);
  dest.on('close', cleanup);
  dest.emit('pipe', source);
  return dest;
};

function prependListener(emitter, event, fn) {
  if (typeof emitter.prependListener === 'function') return emitter.prependListener(event, fn);
  // Old-style emitters without prependListener.
  if (!emitter._events || !emitter._events[event]) emitter.on(event, fn);
  else if (ArrayIsArray(emitter._events[event])) emitter._events[event].unshift(fn);
  else emitter._events[event] = [fn, emitter._events[event]];
}

// ---------------------------------------------------------------------------
// internal/streams/readable

const kErroredValue = Symbol('kErroredValue');
const kDefaultEncodingValue = Symbol('kDefaultEncodingValue');
const kDecoderValue = Symbol('kDecoderValue');
const kEncodingValue = Symbol('kEncodingValue');

const kEnded = 1 << 9;
const kEndEmitted = 1 << 10;
const kReading = 1 << 11;
const kSync = 1 << 12;
const kNeedReadable = 1 << 13;
const kEmittedReadable = 1 << 14;
const kReadableListening = 1 << 15;
const kResumeScheduled = 1 << 16;
const kMultiAwaitDrain = 1 << 17;
const kReadingMore = 1 << 18;
const kDataEmitted = 1 << 19;
const kDefaultUTF8Encoding = 1 << 20;
const kDecoder = 1 << 21;
const kEncoding = 1 << 22;
const kHasFlowing = 1 << 23;
const kFlowing = 1 << 24;
const kHasPaused = 1 << 25;
const kPaused = 1 << 26;
const kDataListening = 1 << 27;
const kEndScheduled = 1 << 28;
const kEofReadablePending = 1 << 29;

// Precomputed combined ReadableState bitmasks (avoids runtime fs_bit_or/not).
const R_FLOW_DIRECT_MASK = kFlowing | kSync | kDataListening;
const R_FLOW_DIRECT_WANT = kFlowing | kDataListening;
const R_PUSH_FLOW_FAST_MASK = kEnded | kDestroyed | kErrored | kDecoder |
  kFlowing | kSync | kDataListening | kObjectMode;
const R_PUSH_FLOW_FAST_WANT = kFlowing | kDataListening;
const R_MAYBE_READ_MASK = kReadingMore | kReading | kConstructed;
const R_CLEAR_READABLE_MASK = ~(kEmittedReadable | kEofReadablePending);
const R_CAN_READ_MASK = kReading | kEnded | kDestroyed | kErrored | kConstructed;
const R_READING_SYNC = kReading | kSync;
const R_NOT_READING = ~kReading;
const R_NOT_SYNC = ~kSync;
const R_NOT_NEED_READABLE = ~kNeedReadable;
const R_NOT_EMITTED_READABLE = ~kEmittedReadable;
const R_NOT_END_SCHEDULED = ~kEndScheduled;
const R_NOT_RESUME_SCHEDULED = ~kResumeScheduled;
const R_NOT_PAUSED = ~kPaused;
const R_NOT_FLOWING = ~kFlowing;
const R_HAS_FLOWING_MASK = kHasFlowing | kFlowing;
const R_FLOWING_OR_ENDED = kFlowing | kEnded;
const R_FLOWING_OR_READING = kFlowing | kReading;
const R_FLOWING_OR_NEED_READABLE = kFlowing | kNeedReadable;
const R_END_EMITTED_OR_SCHEDULED = kEndEmitted | kEndScheduled;
const R_ENDED_AND_SCHEDULED = kEnded | kEndScheduled;
const R_END_CHECK_MASK = kErrored | kCloseEmitted | kEndEmitted;
const R_END_EMITTED_OR_READABLE_LISTENING = kEndEmitted | kReadableListening;
const R_READABLE_LISTEN_SET = kReadableListening | kNeedReadable | kHasFlowing;
const R_READABLE_LISTEN_CLEAR = ~(kFlowing | kEmittedReadable);
const R_HAS_PAUSED_SET = kHasPaused | kPaused;
const R_READING_OR_ENDED = kReading | kEnded;

function makeBitMapDescriptor(bit) {
  return {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return (this[kState] & bit) !== 0; },
    set(value) {
      if (value) this[kState] |= bit;
      else this[kState] &= ~bit;
    },
  };
}

function makeErroredDescriptor() {
  return {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return (this[kState] & kErrored) !== 0 ? this[kErroredValue] : null; },
    set(value) {
      if (value) {
        this[kErroredValue] = value;
        this[kState] |= kErrored;
      } else {
        this[kState] &= ~kErrored;
      }
    },
  };
}

const R_HTTP_INITIAL = kEmitClose | kAutoDestroy | kConstructed | kSync | kDefaultUTF8Encoding;

function ReadableState(options, stream, isDuplex) {
  if (options === httpIncoming) {
    this[kState] = R_HTTP_INITIAL;
    this.highWaterMark = defaultHighWaterMarkBytes;
    this.buffer = [];
    this.bufferIndex = 0;
    this.length = 0;
    this.pipes = [];
    this.awaitDrainWriters = null;
    return;
  }
  this[kState] = kEmitClose | kAutoDestroy | kConstructed | kSync;
  if (options && options.objectMode) this[kState] |= kObjectMode;
  if (isDuplex && options && options.readableObjectMode) this[kState] |= kObjectMode;
  this.highWaterMark = options ?
    getHighWaterMark(this, options, 'readableHighWaterMark', isDuplex) :
    getDefaultHighWaterMark(false);
  this.buffer = [];
  this.bufferIndex = 0;
  this.length = 0;
  this.pipes = [];
  if (options && options.emitClose === false) this[kState] &= ~kEmitClose;
  if (options && options.autoDestroy === false) this[kState] &= ~kAutoDestroy;
  const defaultEncoding = options ? options.defaultEncoding : undefined;
  if (defaultEncoding == null || defaultEncoding === 'utf8' || defaultEncoding === 'utf-8') {
    this[kState] |= kDefaultUTF8Encoding;
  } else if (Buffer.isEncoding(defaultEncoding)) {
    this.defaultEncoding = defaultEncoding;
  } else {
    throw ERR_UNKNOWN_ENCODING(defaultEncoding);
  }
  this.awaitDrainWriters = null;
  if (options && options.encoding) {
    this.decoder = new StringDecoder(options.encoding);
    this.encoding = options.encoding;
  }
}

ObjectDefineProperties(ReadableState.prototype, {
  objectMode: makeBitMapDescriptor(kObjectMode),
  ended: makeBitMapDescriptor(kEnded),
  endEmitted: makeBitMapDescriptor(kEndEmitted),
  reading: makeBitMapDescriptor(kReading),
  constructed: makeBitMapDescriptor(kConstructed),
  sync: makeBitMapDescriptor(kSync),
  needReadable: makeBitMapDescriptor(kNeedReadable),
  emittedReadable: makeBitMapDescriptor(kEmittedReadable),
  readableListening: makeBitMapDescriptor(kReadableListening),
  resumeScheduled: makeBitMapDescriptor(kResumeScheduled),
  errorEmitted: makeBitMapDescriptor(kErrorEmitted),
  emitClose: makeBitMapDescriptor(kEmitClose),
  autoDestroy: makeBitMapDescriptor(kAutoDestroy),
  destroyed: makeBitMapDescriptor(kDestroyed),
  closed: makeBitMapDescriptor(kClosed),
  closeEmitted: makeBitMapDescriptor(kCloseEmitted),
  multiAwaitDrain: makeBitMapDescriptor(kMultiAwaitDrain),
  readingMore: makeBitMapDescriptor(kReadingMore),
  dataEmitted: makeBitMapDescriptor(kDataEmitted),
  errored: makeErroredDescriptor(),
  defaultEncoding: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return (this[kState] & kDefaultUTF8Encoding) !== 0 ? 'utf8' : this[kDefaultEncodingValue]; },
    set(value) {
      if (value === 'utf8' || value === 'utf-8') {
        this[kState] |= kDefaultUTF8Encoding;
      } else {
        this[kState] &= ~kDefaultUTF8Encoding;
        this[kDefaultEncodingValue] = value;
      }
    },
  },
  decoder: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return (this[kState] & kDecoder) !== 0 ? this[kDecoderValue] : null; },
    set(value) {
      if (value) {
        this[kDecoderValue] = value;
        this[kState] |= kDecoder;
      } else {
        this[kState] &= ~kDecoder;
      }
    },
  },
  encoding: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return (this[kState] & kEncoding) !== 0 ? this[kEncodingValue] : null; },
    set(value) {
      if (value) {
        this[kEncodingValue] = value;
        this[kState] |= kEncoding;
      } else {
        this[kState] &= ~kEncoding;
      }
    },
  },
  flowing: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return (this[kState] & kHasFlowing) !== 0 ? (this[kState] & kFlowing) !== 0 : null; },
    set(value) {
      if (value == null) {
        this[kState] &= ~(kHasFlowing | kFlowing);
      } else if (value) {
        this[kState] |= (kHasFlowing | kFlowing);
      } else {
        this[kState] |= kHasFlowing;
        this[kState] &= ~kFlowing;
      }
    },
  },
  pipesCount: {
    __proto__: null,
    configurable: true,
    get() { return this.pipes.length; },
  },
  paused: {
    __proto__: null,
    configurable: true,
    get() { return (this[kState] & kPaused) !== 0; },
    set(value) {
      this[kState] |= kHasPaused;
      if (value) this[kState] |= kPaused;
      else this[kState] &= ~kPaused;
    },
  },
});

ReadableState.prototype[kOnConstructed] = function onConstructed(stream) {
  if ((this[kState] & kNeedReadable) !== 0) maybeReadMore(stream, this);
};

function Readable(options) {
  // Checking for a Stream.Duplex instance is faster here instead of inside
  // the ReadableState constructor, at least with V8 6.5.
  if (!(this instanceof Readable)) return new Readable(options);
  this._readableState = new ReadableState(options, this, false);
  if (options === httpIncoming) {
    // EventEmitter.init is public and may observe or retain these options.
    options = { autoDestroy: true };
  } else if (options) {
    if (typeof options.read === 'function') this._read = options.read;
    if (typeof options.destroy === 'function') this._destroy = options.destroy;
    if (typeof options.construct === 'function') this._construct = options.construct;
    if (options.signal) addAbortSignal(options.signal, this);
  }
  Stream.call(this, options);
  if (this._construct != null) {
    construct(this, () => {
      this._readableState[kOnConstructed](this);
    });
  }
}
ObjectSetPrototypeOf(Readable.prototype, Stream.prototype);
ObjectSetPrototypeOf(Readable, Stream);
Readable.ReadableState = ReadableState;

Readable.prototype.destroy = destroy;
Readable.prototype._undestroy = undestroy;
Readable.prototype._destroy = function (err, cb) {
  cb(err);
};

Readable.prototype[EE.captureRejectionSymbol] = function (err) {
  this.destroy(err);
};

Readable.prototype[kAsyncDispose] = async function () {
  let error;
  if (!this.destroyed) {
    error = this.readableEnded ? null : new AbortError();
    this.destroy(error);
  }
  await new Promise((resolve, reject) => eos(this, (err) => (err && err !== error ? reject(err) : resolve(null))));
};

// Manually shove something into the read() buffer. This returns true if the
// highWaterMark has not been hit yet, similar to how Writable.write() returns
// true if you should write() some more.
function readablePush(chunk, encoding) {
  const state = this._readableState;
  if ((state[kState] & kObjectMode) === 0) {
    return encoding === undefined ?
      readablePushByte(this, state, chunk) :
      readableAddChunkPushByteMode(this, state, chunk, encoding);
  }
  return readableAddChunkPushObjectMode(this, state, chunk, encoding);
}
Readable.prototype.push = readablePush;

// Unshift should *always* be something directly out of read().
Readable.prototype.unshift = function (chunk, encoding) {
  const state = this._readableState;
  return (state[kState] & kObjectMode) === 0 ?
    readableAddChunkUnshiftByteMode(this, state, chunk, encoding) :
    readableAddChunkUnshiftObjectMode(this, state, chunk);
};

function readableAddChunkUnshiftByteMode(stream, state, chunk, encoding) {
  if (chunk === null) {
    state[kState] &= R_NOT_READING;
    onEofChunk(stream, state);
    return false;
  }
  if (typeof chunk === 'string') {
    encoding = encoding || state.defaultEncoding;
    if (state.encoding !== encoding) {
      if (state.encoding) {
        chunk = Buffer.from(chunk, encoding).toString(state.encoding);
      } else {
        chunk = Buffer.from(chunk, encoding);
      }
    }
  } else if (chunk instanceof Buffer) {
    // Already a Buffer.
  } else if ((nativeIsUint8Array !== null && nativeIsUint8Array(chunk)) || isArrayBufferView(chunk)) {
    chunk = uint8ArrayToBuffer(chunk);
  } else if (chunk !== undefined) {
    errorOrDestroy(stream, ERR_INVALID_ARG_TYPE(
      'chunk', ['string', 'Buffer', 'TypedArray', 'DataView'], chunk));
    return false;
  }
  if (!(chunk && chunk.length > 0)) return canPushMore(state);
  return readableAddChunkUnshiftValue(stream, state, chunk);
}

function readableAddChunkUnshiftObjectMode(stream, state, chunk) {
  if (chunk === null) {
    state[kState] &= R_NOT_READING;
    onEofChunk(stream, state);
    return false;
  }
  return readableAddChunkUnshiftValue(stream, state, chunk);
}

function readableAddChunkUnshiftValue(stream, state, chunk) {
  const flags = state[kState];
  if ((flags & kEndEmitted) !== 0) {
    errorOrDestroy(stream, ERR_STREAM_UNSHIFT_AFTER_END_EVENT());
  } else if ((flags & S_DESTROYED_OR_ERRORED) !== 0) {
    return false;
  } else {
    addChunkFront(stream, state, chunk);
  }
  return canPushMore(state);
}

// 3-arg scalar fast path for push(chunk) without explicit encoding.
function readablePushByte(stream, state, chunk) {
  if (chunk === null) {
    state[kState] &= R_NOT_READING;
    onEofChunk(stream, state);
    return false;
  }
  let flags = state[kState];
  // Fused single-pipe forwarding: Readable -> ServerResponse and
  // Readable -> unmodified PassThrough -> ServerResponse without intermediate
  // FastBuffer allocation or double stream-state dispatch.
  if (chunk !== undefined && (flags & (R_PUSH_FLOW_FAST_MASK | kEncoding)) === R_PUSH_FLOW_FAST_WANT &&
      state.length === 0 && stream.emit === eventEmit && !stream[kCapture]) {
    const ondata = stream[kSinglePipeData];
    if (ondata !== undefined && ondata !== null && stream._events !== undefined && stream._events.data === ondata) {
      const isStr = typeof chunk === 'string';
      const canFastChunk = isStr ?
        (chunk.length > 0 && (flags & kDefaultUTF8Encoding) !== 0) :
        ((nativeIsUint8Array !== null ? nativeIsUint8Array(chunk) : chunk instanceof Uint8Array) && chunk.byteLength > 0);
      if (canFastChunk) {
        const mid = stream[kSinglePipeDest];
        if (mid !== null && mid !== undefined) {
          const directFn = mid[kFastByteWrite];
          if (directFn !== undefined) {
            const ret = call1(directFn, mid, chunk);
            if (ret !== null) {
              flags &= R_NOT_READING;
              if ((flags & kMultiAwaitDrain) !== 0) state.awaitDrainWriters.clear();
              else state.awaitDrainWriters = null;
              state[kState] = flags | kDataEmitted;
              if (ret === false) stream[kSinglePipePause]();
              flags = state[kState];
              if ((flags & R_MAYBE_READ_MASK) === kConstructed && !stream[kFromWebPumping] &&
                  !(stream._read === transformRead && stream[kCallback] === null && stream.read === readableRead)) {
                state[kState] = flags | kReadingMore;
                nextTick(maybeReadMore_, stream, state);
              }
              return (flags & kEnded) === 0 && (state.length < state.highWaterMark || state.length === 0);
            }
          } else if (mid._write === transformWrite && mid._transform === passThroughTransform &&
                     mid.push === readablePush && mid.emit === eventEmit && !mid[kCapture]) {
            const midW = mid._writableState;
            const midR = mid._readableState;
            const mOnData = mid[kSinglePipeData];
            if (mOnData !== undefined && mOnData !== null &&
                (midW[kState] & W_PASSTHROUGH_FAST_MASK) === kConstructed && midW.length === 0 &&
                (midR[kState] & (R_PUSH_FLOW_FAST_MASK | kEncoding)) === R_PUSH_FLOW_FAST_WANT && midR.length === 0 &&
                mid._events !== undefined && mid._events.data === mOnData) {
              const dest = mid[kSinglePipeDest];
              const destFn = dest !== null && dest !== undefined ? dest[kFastByteWrite] : undefined;
              if (destFn !== undefined) {
                const ret = call1(destFn, dest, chunk);
                if (ret !== null) {
                  flags &= R_NOT_READING;
                  if ((flags & kMultiAwaitDrain) !== 0) state.awaitDrainWriters.clear();
                  else state.awaitDrainWriters = null;
                  state[kState] = flags | kDataEmitted;
                  midW[kState] &= W_NOT_SYNC;
                  let mrf = midR[kState] & R_NOT_READING;
                  if ((mrf & kMultiAwaitDrain) !== 0) midR.awaitDrainWriters.clear();
                  else midR.awaitDrainWriters = null;
                  midR[kState] = mrf | kDataEmitted;
                  if (ret === false) mid[kSinglePipePause]();
                  flags = state[kState];
                  if ((flags & R_MAYBE_READ_MASK) === kConstructed && !stream[kFromWebPumping] &&
                      !(stream._read === transformRead && stream[kCallback] === null && stream.read === readableRead)) {
                    state[kState] = flags | kReadingMore;
                    nextTick(maybeReadMore_, stream, state);
                  }
                  return (flags & kEnded) === 0 && (state.length < state.highWaterMark || state.length === 0);
                }
              }
            }
          }
        }
      }
    }
  }
  let keepEncoding = false;
  if (chunk !== undefined && typeof chunk === 'object' && ObjectGetPrototypeOf(chunk) === FastBufferProto) {
    // Already a FastBuffer.
  } else if (typeof chunk === 'string') {
    const enc = (flags & kDefaultUTF8Encoding) !== 0 ? 'utf8' : state[kDefaultEncodingValue];
    const stateEncoding = (flags & kEncoding) !== 0 ? state[kEncodingValue] : null;
    if (stateEncoding !== enc) chunk = Buffer.from(chunk, enc);
    else keepEncoding = true;
  } else if (chunk instanceof Buffer) {
    // Subclass of Buffer.
  } else if ((nativeIsUint8Array !== null && nativeIsUint8Array(chunk)) || isArrayBufferView(chunk)) {
    chunk = uint8ArrayToBuffer(chunk);
  } else if (chunk !== undefined) {
    errorOrDestroy(stream, ERR_INVALID_ARG_TYPE(
      'chunk', ['string', 'Buffer', 'TypedArray', 'DataView'], chunk));
    return false;
  }
  if (!chunk || chunk.length <= 0) {
    flags &= R_NOT_READING;
    state[kState] = flags;
    if ((flags & R_MAYBE_READ_MASK) === kConstructed) {
      state[kState] = flags | kReadingMore;
      nextTick(maybeReadMore_, stream, state);
    }
    return (flags & kEnded) === 0 && (state.length < state.highWaterMark || state.length === 0);
  }
  if ((flags & R_PUSH_FLOW_FAST_MASK) === R_PUSH_FLOW_FAST_WANT && state.length === 0) {
    flags &= R_NOT_READING;
    if ((flags & kMultiAwaitDrain) !== 0) state.awaitDrainWriters.clear();
    else state.awaitDrainWriters = null;
    state[kState] = flags | kDataEmitted;
    emitData(stream, chunk);
    flags = state[kState];
    if ((flags & R_MAYBE_READ_MASK) === kConstructed && !stream[kFromWebPumping] &&
        !(stream._read === transformRead && stream[kCallback] === null && stream.read === readableRead)) {
      state[kState] = flags | kReadingMore;
      nextTick(maybeReadMore_, stream, state);
    }
    return (flags & kEnded) === 0 && (state.length < state.highWaterMark || state.length === 0);
  }
  if ((flags & kEnded) !== 0) {
    errorOrDestroy(stream, ERR_STREAM_PUSH_AFTER_EOF());
    return false;
  }
  if ((flags & S_DESTROYED_OR_ERRORED) !== 0) return false;
  flags &= R_NOT_READING;
  state[kState] = flags;
  if ((flags & kDecoder) !== 0 && !keepEncoding) {
    chunk = state[kDecoderValue].write(chunk);
    if (chunk.length === 0) {
      maybeReadMore(stream, state);
      return canPushMore(state);
    }
  }
  addChunk(stream, state, chunk);
  return canPushMore(state);
}

function readableAddChunkPushByteMode(stream, state, chunk, encoding) {
  if (chunk === null) {
    state[kState] &= R_NOT_READING;
    onEofChunk(stream, state);
    return false;
  }
  let flags = state[kState];
  if (typeof chunk === 'string') {
    encoding = encoding || ((flags & kDefaultUTF8Encoding) !== 0 ? 'utf8' : state[kDefaultEncodingValue]);
    const stateEncoding = (flags & kEncoding) !== 0 ? state[kEncodingValue] : null;
    if (stateEncoding !== encoding) {
      chunk = Buffer.from(chunk, encoding);
      encoding = '';
    }
  } else if (chunk instanceof Buffer) {
    encoding = '';
  } else if ((nativeIsUint8Array !== null && nativeIsUint8Array(chunk)) || isArrayBufferView(chunk)) {
    chunk = uint8ArrayToBuffer(chunk);
    encoding = '';
  } else if (chunk !== undefined) {
    errorOrDestroy(stream, ERR_INVALID_ARG_TYPE(
      'chunk', ['string', 'Buffer', 'TypedArray', 'DataView'], chunk));
    return false;
  }
  if (!chunk || chunk.length <= 0) {
    flags &= R_NOT_READING;
    state[kState] = flags;
    if ((flags & R_MAYBE_READ_MASK) === kConstructed) {
      state[kState] = flags | kReadingMore;
      nextTick(maybeReadMore_, stream, state);
    }
    return (flags & kEnded) === 0 && (state.length < state.highWaterMark || state.length === 0);
  }
  if ((flags & kEnded) !== 0) {
    errorOrDestroy(stream, ERR_STREAM_PUSH_AFTER_EOF());
    return false;
  }
  if ((flags & S_DESTROYED_OR_ERRORED) !== 0) return false;
  flags &= R_NOT_READING;
  state[kState] = flags;
  if ((flags & kDecoder) !== 0 && !encoding) {
    chunk = state[kDecoderValue].write(chunk);
    if (chunk.length === 0) {
      maybeReadMore(stream, state);
      return canPushMore(state);
    }
  }
  addChunk(stream, state, chunk);
  return canPushMore(state);
}

function readableAddChunkPushObjectMode(stream, state, chunk, encoding) {
  if (chunk === null) {
    state[kState] &= R_NOT_READING;
    onEofChunk(stream, state);
    return false;
  }
  let flags = state[kState];
  if ((flags & kEnded) !== 0) {
    errorOrDestroy(stream, ERR_STREAM_PUSH_AFTER_EOF());
    return false;
  }
  if ((flags & S_DESTROYED_OR_ERRORED) !== 0) return false;
  flags &= R_NOT_READING;
  state[kState] = flags;
  if ((flags & kDecoder) !== 0 && !encoding) {
    chunk = state[kDecoderValue].write(chunk);
  }
  addChunk(stream, state, chunk);
  return canPushMore(state);
}

function canPushMore(state) {
  // We can push more data if we are below the highWaterMark. Also, if we
  // have no data yet, we can stand some more bytes. This is to work around
  // cases where hwm=0, such as the repl.
  return (state[kState] & kEnded) === 0 &&
    (state.length < state.highWaterMark || state.length === 0);
}

// 3-arg scalar push path (addToFront === false).
function addChunk(stream, state, chunk) {
  let flags = state[kState];
  if ((flags & R_FLOW_DIRECT_MASK) === R_FLOW_DIRECT_WANT && state.length === 0) {
    if ((flags & kMultiAwaitDrain) !== 0) state.awaitDrainWriters.clear();
    else state.awaitDrainWriters = null;
    state[kState] = flags | kDataEmitted;
    emitData(stream, chunk);
    flags = state[kState];
  } else {
    state.length += (flags & kObjectMode) !== 0 ? 1 : chunk.length;
    state.buffer.push(chunk);
    if ((flags & kNeedReadable) !== 0) {
      emitReadable(stream);
      flags = state[kState];
    }
  }
  if ((flags & R_MAYBE_READ_MASK) === kConstructed) {
    state[kState] = flags | kReadingMore;
    nextTick(maybeReadMore_, stream, state);
  }
}

// 3-arg scalar unshift path (addToFront === true).
function addChunkFront(stream, state, chunk) {
  let flags = state[kState];
  if ((flags & R_FLOW_DIRECT_MASK) === R_FLOW_DIRECT_WANT && state.length === 0) {
    if ((flags & kMultiAwaitDrain) !== 0) state.awaitDrainWriters.clear();
    else state.awaitDrainWriters = null;
    state[kState] = flags | kDataEmitted;
    emitData(stream, chunk);
    flags = state[kState];
  } else {
    state.length += (flags & kObjectMode) !== 0 ? 1 : chunk.length;
    if (state.bufferIndex > 0) state.buffer[--state.bufferIndex] = chunk;
    else state.buffer.unshift(chunk); // Slow path
    if ((flags & kNeedReadable) !== 0) {
      emitReadable(stream);
      flags = state[kState];
    }
  }
  if ((flags & R_MAYBE_READ_MASK) === kConstructed) {
    state[kState] = flags | kReadingMore;
    nextTick(maybeReadMore_, stream, state);
  }
}

Readable.prototype.isPaused = function () {
  const state = this._readableState;
  return (state[kState] & kPaused) !== 0 ||
    (state[kState] & (kHasFlowing | kFlowing)) === kHasFlowing;
};

// Backwards compatibility.
Readable.prototype.setEncoding = function (enc) {
  const state = this._readableState;
  const decoder = new StringDecoder(enc);
  state.decoder = decoder;
  // If setEncoding(null), decoder.encoding equals utf8.
  state.encoding = state.decoder.encoding;
  // Iterate over current buffer to convert already stored Buffers:
  let content = '';
  const buffer = state.buffer;
  for (let i = state.bufferIndex; i < buffer.length; i++) content += decoder.write(buffer[i]);
  if ((state[kState] & kEnded) !== 0) content += decoder.end();
  state.buffer.length = 0;
  state.bufferIndex = 0;
  if (content !== '') state.buffer.push(content);
  state.length = content.length;
  return this;
};

// Don't raise the hwm > 1GB.
const MAX_HWM = 0x40000000;
function computeNewHighWaterMark(n) {
  if (n > MAX_HWM) {
    // TODO(ronag): Throw ERR_VALUE_OUT_OF_RANGE.
    throw ERR_OUT_OF_RANGE('size', '<= 1GiB', n);
  } else {
    // Get the next highest power of 2 to prevent increasing hwm excessively in
    // tiny amounts.
    n--;
    n |= n >>> 1;
    n |= n >>> 2;
    n |= n >>> 4;
    n |= n >>> 8;
    n |= n >>> 16;
    n++;
  }
  return n;
}

// This function is designed to be inlinable, so please take care when making
// changes to the function body.
function howMuchToRead(n, state) {
  if (n <= 0 || (state.length === 0 && (state[kState] & kEnded) !== 0)) return 0;
  if ((state[kState] & kObjectMode) !== 0) return 1;
  if (NumberIsNaN(n)) {
    // Only flow one buffer at a time.
    if ((state[kState] & kFlowing) !== 0 && state.length) return state.buffer[state.bufferIndex].length;
    return state.length;
  }
  if (n <= state.length) return n;
  return (state[kState] & kEnded) !== 0 ? state.length : 0;
}

function callRead(stream, hwm) {
  try {
    stream._read(hwm);
  } catch (err) {
    errorOrDestroy(stream, err);
  }
}

// You can override either this method, or the async _read(n) below.
Readable.prototype.read = function (n) {
  const state = this._readableState;

  // Fast path for flow() / stream.read() (n === undefined): skip integer
  // parsing, hwm resize, read(0) handling, howMuchToRead() and fromList()
  // calls, and keep kState in a local register.
  if (n === undefined) {
    let flags = state[kState] & R_CLEAR_READABLE_MASK;
    state[kState] = flags;
    let stateLength = state.length;
    let want;
    if (stateLength === 0) {
      want = 0;
    } else if ((flags & kObjectMode) !== 0) {
      want = 1;
    } else if ((flags & kFlowing) !== 0) {
      want = state.buffer[state.bufferIndex].length;
    } else {
      want = stateLength;
    }

    if (want === 0 && (flags & kEnded) !== 0) {
      if (stateLength === 0) endReadable(this);
      return null;
    }

    if ((flags & R_CAN_READ_MASK) === kConstructed &&
        ((flags & kNeedReadable) !== 0 || stateLength === 0 || stateLength - want < state.highWaterMark)) {
      flags |= R_READING_SYNC;
      if (stateLength === 0) flags |= kNeedReadable;
      state[kState] = flags;
      callRead(this, state.highWaterMark);
      flags = state[kState] & R_NOT_SYNC;
      state[kState] = flags;
      stateLength = state.length;
      if ((flags & kReading) === 0) {
        if (stateLength === 0) {
          want = 0;
        } else if ((flags & kObjectMode) !== 0) {
          want = 1;
        } else if ((flags & kFlowing) !== 0) {
          want = state.buffer[state.bufferIndex].length;
        } else {
          want = stateLength;
        }
      }
    }

    let ret;
    if (want > 0 && stateLength > 0) {
      const buf = state.buffer;
      let idx = state.bufferIndex;
      const first = buf[idx];
      if ((flags & kObjectMode) !== 0 || ((flags & kDecoder) === 0 && want === first.length)) {
        ret = first;
        buf[idx++] = null;
        const len = buf.length;
        if (idx === len) {
          buf.length = 0;
          state.bufferIndex = 0;
        } else if (idx > 1024) {
          buf.splice(0, idx);
          state.bufferIndex = 0;
        } else {
          state.bufferIndex = idx;
        }
      } else {
        ret = fromList(want, state);
      }
    } else {
      ret = null;
    }

    if (ret === null) {
      if (stateLength <= state.highWaterMark) {
        flags |= kNeedReadable;
        state[kState] = flags;
      }
    } else {
      stateLength -= want;
      state.length = stateLength;
      if ((flags & kMultiAwaitDrain) !== 0) state.awaitDrainWriters.clear();
      else state.awaitDrainWriters = null;
    }

    if (stateLength === 0) {
      if ((flags & kEnded) === 0) {
        flags |= kNeedReadable;
        state[kState] = flags;
      } else {
        endReadable(this);
        flags = state[kState];
      }
    }

    if (ret !== null && (flags & S_ERROR_OR_CLOSE_EMITTED) === 0) {
      state[kState] = flags | kDataEmitted;
      emitData(this, ret);
    }

    return ret;
  }

  let flags = state[kState];
  if (n !== 0) {
    if (!NumberIsInteger(n)) n = NumberParseInt(n, 10);
    if (n > state.highWaterMark) state.highWaterMark = computeNewHighWaterMark(n);
    if (n !== 0) {
      flags &= R_CLEAR_READABLE_MASK;
      state[kState] = flags;
    }
  }
  const nOrig = n;

  // If we're doing read(0) to trigger a readable event, but we
  // already have a bunch of data in the buffer, then just trigger
  // the 'readable' event and move on.
  let stateLength = state.length;
  if (n === 0 &&
      (flags & kNeedReadable) !== 0 &&
      ((state.highWaterMark !== 0 ? stateLength >= state.highWaterMark : stateLength > 0) ||
       (flags & kEnded) !== 0)) {
    if (stateLength === 0 && (flags & kEnded) !== 0) endReadable(this);
    else emitReadable(this);
    return null;
  }

  n = howMuchToRead(n, state);

  // If we've ended, and we're now clear, then finish it up.
  if (n === 0 && (flags & kEnded) !== 0) {
    if (stateLength === 0) endReadable(this);
    return null;
  }

  let doRead = (flags & kNeedReadable) !== 0;
  if (stateLength === 0 || stateLength - n < state.highWaterMark) doRead = true;

  if ((flags & R_CAN_READ_MASK) !== kConstructed) {
    doRead = false;
  } else if (doRead) {
    flags |= R_READING_SYNC;
    if (stateLength === 0) flags |= kNeedReadable;
    state[kState] = flags;

    callRead(this, state.highWaterMark);
    flags = state[kState] & R_NOT_SYNC;
    state[kState] = flags;
    stateLength = state.length;

    if ((flags & kReading) === 0) n = howMuchToRead(nOrig, state);
  }

  let ret;
  if (n > 0) ret = fromList(n, state);
  else ret = null;

  if (ret === null) {
    if (stateLength <= state.highWaterMark) {
      flags |= kNeedReadable;
      state[kState] = flags;
    }
    n = 0;
  } else {
    stateLength -= n;
    state.length = stateLength;
    if ((flags & kMultiAwaitDrain) !== 0) state.awaitDrainWriters.clear();
    else state.awaitDrainWriters = null;
  }

  if (stateLength === 0) {
    if ((flags & kEnded) === 0) {
      flags |= kNeedReadable;
      state[kState] = flags;
    } else if (nOrig !== n) {
      endReadable(this);
      flags = state[kState];
    }
  }

  if (ret !== null && (flags & S_ERROR_OR_CLOSE_EMITTED) === 0) {
    state[kState] = flags | kDataEmitted;
    emitData(this, ret);
  }

  return ret;
};
const readableRead = Readable.prototype.read;

function onEofChunk(stream, state) {
  if ((state[kState] & kEnded) !== 0) return;
  const decoder = (state[kState] & kDecoder) !== 0 ? state[kDecoderValue] : null;
  if (decoder) {
    const chunk = decoder.end();
    if (chunk && chunk.length) {
      state.buffer.push(chunk);
      state.length += (state[kState] & kObjectMode) !== 0 ? 1 : chunk.length;
    }
  }
  state[kState] |= kEnded;

  if ((state[kState] & kSync) !== 0) {
    // If we are sync and have no data, wait until the next tick to emit
    // readable so that the 'end' event fires after.
    if ((state[kState] & R_FLOWING_OR_NEED_READABLE) !== 0 || hasReadableListeners(stream)) {
      emitReadable(stream);
    } else {
      state[kState] |= kEofReadablePending;
    }
  } else {
    // Emit 'readable' now to make sure it gets picked up.
    state[kState] = (state[kState] & R_NOT_NEED_READABLE) | kEmittedReadable;
    // We have to emit readable now that we are EOF. Modules
    // in the ecosystem (e.g. dicer) rely on this event being sync.
    emitReadable_(stream);
  }
}

// Don't emit readable right away in sync mode, because this can trigger
// another read() call => stack overflow.  This way, it might trigger
// a nextTick recursion warning, but that's not so bad.
function emitReadable(stream) {
  const state = stream._readableState;
  const flags = state[kState] & R_NOT_NEED_READABLE;
  if ((flags & kEmittedReadable) === 0) {
    state[kState] = flags | kEmittedReadable;
    nextTick(emitReadable_, stream);
  } else {
    state[kState] = flags;
  }
}

function emitReadable_(stream) {
  const state = stream._readableState;
  let flags = state[kState];
  if ((flags & S_DESTROYED_OR_ERRORED) === 0 &&
      (state.length || (flags & kEnded) !== 0)) {
    const emitFn = stream.emit;
    if (emitFn !== eventEmit || (stream._events !== undefined && stream._events.readable !== undefined)) {
      call1(emitFn, stream, 'readable');
    }
    flags = state[kState] & R_NOT_EMITTED_READABLE;
    state[kState] = flags;
  }

  // The stream needs another readable event if:
  // 1. It is not flowing, as the flow mechanism will take
  //    care of it.
  // 2. It is not ended.
  // 3. It is below the highWaterMark, so we can schedule
  //    another readable later.
  if ((flags & R_FLOWING_OR_ENDED) === 0 && state.length <= state.highWaterMark) {
    state[kState] = flags | kNeedReadable;
  }
  flow(stream, state);
}

// At this point, the user has presumably seen the 'readable' event,
// and called read() to consume some data.  that may have triggered
// in turn another _read(n) call, in which case reading = true if
// it's in progress.
// However, if we're not ended, or reading, and the length < hwm,
// then go ahead and try to read some more preemptively.
function maybeReadMore(stream, state) {
  const flags = state[kState];
  if ((flags & R_MAYBE_READ_MASK) === kConstructed) {
    state[kState] = flags | kReadingMore;
    nextTick(maybeReadMore_, stream, state);
  }
}

function maybeReadMore_(stream, state) {
  // Attempt to read more data if we should.
  while ((state[kState] & R_READING_OR_ENDED) === 0 &&
         (state.length < state.highWaterMark ||
          ((state[kState] & kFlowing) !== 0 && state.length === 0))) {
    const len = state.length;
    stream.read(0);
    if (len === state.length) {
      // Didn't get any data, stop spinning.
      break;
    }
  }
  state[kState] &= ~kReadingMore;
}

// Abstract method.  to be overridden in specific implementation classes.
// call cb(er, data) where data is <= n in length.
// for virtual (non-string, non-buffer) streams, "length" is somewhat
// arbitrary, and perhaps not very meaningful.
Readable.prototype._read = function (n) {
  throw ERR_METHOD_NOT_IMPLEMENTED('_read()');
};

Readable.prototype.pipe = function (dest, pipeOpts) {
  const src = this;
  const state = this._readableState;

  if (state.pipes.length === 1) {
    if ((state[kState] & kMultiAwaitDrain) === 0) {
      state[kState] |= kMultiAwaitDrain;
      state.awaitDrainWriters = new Set(state.awaitDrainWriters ? [state.awaitDrainWriters] : []);
    }
  }

  state.pipes.push(dest);

  const doEnd = (!pipeOpts || pipeOpts.end !== false) && !isProcessStdio(dest);

  const endFn = doEnd ? onend : unpipe;
  if ((state[kState] & kEndEmitted) !== 0) nextTick(endFn);
  else src.once('end', endFn);

  dest.on('unpipe', onunpipe);
  function onunpipe(readable, unpipeInfo) {
    if (readable === src) {
      if (unpipeInfo && unpipeInfo.hasUnpiped === false) {
        unpipeInfo.hasUnpiped = true;
        cleanup();
      }
    }
  }

  function onend() {
    dest.end();
  }

  let ondrain;

  let cleanedUp = false;
  function cleanup() {
    if (src[kSinglePipeData] === ondata) {
      src[kSinglePipeDest] = null;
      src[kSinglePipeData] = null;
      src[kSinglePipePause] = null;
    }
    // Cleanup event handlers once the pipe is broken.
    dest.removeListener('close', onclose);
    dest.removeListener('finish', onfinish);
    if (ondrain) dest.removeListener('drain', ondrain);
    dest.removeListener('error', onerror);
    dest.removeListener('unpipe', onunpipe);
    src.removeListener('end', onend);
    src.removeListener('end', unpipe);
    src.removeListener('data', ondata);

    cleanedUp = true;

    // If the reader is waiting for a drain event from this
    // specific writer, then it would cause it to never start
    // flowing again.
    // So, if this is awaiting a drain, then we just call it now.
    // If we don't know, then assume that we are waiting for one.
    if (ondrain && state.awaitDrainWriters &&
        (!dest._writableState || dest._writableState.needDrain)) {
      ondrain();
    }
  }

  function pause() {
    // If the user unpiped during `dest.write()`, it is possible
    // to get stuck in a permanently paused state if that write
    // also returned false.
    // => Check whether `dest` is still a piping destination.
    if (!cleanedUp) {
      if (state.pipes.length === 1 && state.pipes[0] === dest) {
        state.awaitDrainWriters = dest;
        state[kState] &= ~kMultiAwaitDrain;
      } else if (state.pipes.length > 1 && state.pipes.includes(dest)) {
        state.awaitDrainWriters.add(dest);
      }
      src.pause();
    }
    if (!ondrain) {
      // When the dest drains, it reduces the awaitDrain counter
      // on the source.  This would be more elegant with a .once()
      // handler in flow(), but adding and removing repeatedly is
      // too slow.
      ondrain = pipeOnDrain(src, dest);
      dest.on('drain', ondrain);
    }
  }

  src.on('data', ondata);
  if (state.pipes.length === 1) {
    src[kSinglePipeDest] = dest;
    src[kSinglePipeData] = ondata;
    src[kSinglePipePause] = pause;
  } else {
    src[kSinglePipeDest] = null;
    src[kSinglePipeData] = null;
    src[kSinglePipePause] = null;
  }
  function ondata(chunk) {
    try {
      const ret = dest.write(chunk);
      if (ret === false) pause();
    } catch (error) {
      dest.destroy(error);
    }
  }

  // If the dest has an error, then stop piping into it.
  // However, don't suppress the throwing behavior for this.
  function onerror(er) {
    unpipe();
    dest.removeListener('error', onerror);
    if (dest.listenerCount('error') === 0) {
      const s = dest._writableState || dest._readableState;
      if (s && !s.errorEmitted) {
        // User incorrectly emitted 'error' directly on the stream.
        errorOrDestroy(dest, er);
      } else {
        dest.emit('error', er);
      }
    }
  }

  // Make sure our error handler is attached before userland ones.
  prependListener(dest, 'error', onerror);

  // Both close and finish should trigger unpipe, but only once.
  function onclose() {
    dest.removeListener('finish', onfinish);
    unpipe();
  }
  dest.once('close', onclose);
  function onfinish() {
    dest.removeListener('close', onclose);
    unpipe();
  }
  dest.once('finish', onfinish);

  function unpipe() {
    src.unpipe(dest);
  }

  // Tell the dest that it's being piped to.
  dest.emit('pipe', src);

  // Start the flow if it hasn't been started already.

  if (dest.writableNeedDrain === true) {
    pause();
  } else if ((state[kState] & kFlowing) === 0) {
    src.resume();
  }

  return dest;
};

function isProcessStdio(dest) {
  // process.stdout/stderr are created lazily; only compare once they exist.
  const p = processObject;
  if (p == null) return false;
  const out = ObjectGetOwnPropertyDescriptor(p, 'stdout');
  if (out !== undefined && 'value' in out && out.value === dest) return true;
  const err = ObjectGetOwnPropertyDescriptor(p, 'stderr');
  return err !== undefined && 'value' in err && err.value === dest;
}

function pipeOnDrain(src, dest) {
  return function pipeOnDrainFunctionResult() {
    const state = src._readableState;

    // `ondrain` will call directly,
    // `this` maybe not a reference to dest,
    // so we use the real dest here.
    if (state.awaitDrainWriters === dest) {
      state.awaitDrainWriters = null;
    } else if ((state[kState] & kMultiAwaitDrain) !== 0) {
      state.awaitDrainWriters.delete(dest);
    }

    if ((!state.awaitDrainWriters || state.awaitDrainWriters.size === 0) &&
        (state[kState] & kDataListening) !== 0) {
      src.resume();
    }
  };
}

Readable.prototype.unpipe = function (dest) {
  const state = this._readableState;
  const unpipeInfo = { hasUnpiped: false };

  // If we're not piping anywhere, then do nothing.
  if (state.pipes.length === 0) return this;

  if (!dest) {
    // remove all.
    const dests = state.pipes;
    state.pipes = [];
    this.pause();

    for (let i = 0; i < dests.length; i++) dests[i].emit('unpipe', this, { hasUnpiped: false });
    return this;
  }

  // Try to find the right one.
  const index = state.pipes.indexOf(dest);
  if (index === -1) return this;

  state.pipes.splice(index, 1);

  if (state.pipes.length === 0) this.pause();

  dest.emit('unpipe', this, unpipeInfo);

  return this;
};

const streamProto = Stream.prototype;

// Set up data events if they are asked for
// Ensure readable listeners eventually get something.
Readable.prototype.on = function (ev, fn) {
  const res = call2(streamProto.on, this, ev, fn);

  if (ev === 'data') {
    const state = this._readableState;
    if (this.listenerCount === eventListenerCount) {
      let flags = state[kState] | kDataListening;
      if ((flags & kReadableListening) === 0) {
        const events = this._events;
        if (events !== undefined) {
          const list = events.readable;
          if (list !== undefined && (typeof list === 'function' || list.length > 0)) {
            flags |= kReadableListening;
          }
        }
      }
      state[kState] = flags;
      if ((flags & R_HAS_FLOWING_MASK) !== kHasFlowing) this.resume();
    } else {
      state[kState] |= kDataListening;
      state[kState] |= this.listenerCount('readable') > 0 ? kReadableListening : 0;
      if ((state[kState] & R_HAS_FLOWING_MASK) !== kHasFlowing) this.resume();
    }
  } else if (ev === 'readable') {
    const state = this._readableState;
    const flags = state[kState];
    if ((flags & R_END_EMITTED_OR_READABLE_LISTENING) === 0) {
      state[kState] = (flags | R_READABLE_LISTEN_SET) & R_READABLE_LISTEN_CLEAR;
      if (state.length) {
        emitReadable(this);
      } else {
        if ((flags & kEofReadablePending) !== 0) {
          state[kState] &= ~kEofReadablePending;
          emitReadable(this);
        }
        if ((state[kState] & kReading) === 0) nextTick(nReadingNextTick, this);
      }
    }
  }

  return res;
};
Readable.prototype.addListener = Readable.prototype.on;

Readable.prototype.removeListener = function (ev, fn) {
  const res = call2(streamProto.removeListener, this, ev, fn);

  if (ev === 'readable') {
    // We need to check if there is someone still listening to
    // readable and reset the state. However this needs to happen
    // after readable has been emitted but before I/O (nextTick) to
    // support once('readable', fn) cycles. This means that calling
    // resume within the same tick will have no
    // effect.
    nextTick(updateReadableListening, this);
  } else if (ev === 'data' && !hasDataListeners(this)) {
    this._readableState[kState] &= ~kDataListening;
  }

  return res;
};
Readable.prototype.off = Readable.prototype.removeListener;

Readable.prototype.removeAllListeners = function (ev) {
  const res = Stream.prototype.removeAllListeners.apply(this, arguments);

  if (ev === 'readable' || ev === undefined) {
    // We need to check if there is someone still listening to
    // readable and reset the state. However this needs to happen
    // after readable has been emitted but before I/O (nextTick) to
    // support once('readable', fn) cycles. This means that calling
    // resume within the same tick will have no
    // effect.
    nextTick(updateReadableListening, this);
  }

  return res;
};

function updateReadableListening(self) {
  const state = self._readableState;
  let flags = state[kState];

  if (hasReadableListeners(self)) flags |= kReadableListening;
  else flags &= ~kReadableListening;

  if ((flags & (kHasPaused | kPaused | kResumeScheduled)) === (kHasPaused | kResumeScheduled)) {
    // Flowing needs to be set to true now, otherwise
    // the upcoming resume will not flow.
    state[kState] = flags | kHasFlowing | kFlowing;

    // Crude way to check if we should resume.
  } else if ((flags & kDataListening) !== 0) {
    state[kState] = flags;
    self.resume();
  } else if ((flags & kReadableListening) === 0) {
    state[kState] = flags & ~(kHasFlowing | kFlowing);
  } else {
    state[kState] = flags;
  }
}

function nReadingNextTick(self) {
  self.read(0);
}

// pause() and resume() are remnants of the legacy readable stream API
// If the user uses them, then switch into old mode.
Readable.prototype.resume = function () {
  const state = this._readableState;
  let flags = state[kState];
  if ((flags & kFlowing) === 0) {
    // We flow only if there is no one listening
    // for readable, but we still have to call
    // resume().
    flags |= kHasFlowing;
    if ((flags & kReadableListening) === 0) flags |= kFlowing;
    else flags &= R_NOT_FLOWING;
    if ((flags & kResumeScheduled) === 0) {
      flags |= kResumeScheduled;
      state[kState] = (flags | kHasPaused) & R_NOT_PAUSED;
      nextTick(resume_, this, state);
      return this;
    }
  }
  state[kState] = (flags | kHasPaused) & R_NOT_PAUSED;
  return this;
};

function resume(stream, state) {
  const flags = state[kState];
  if ((flags & kResumeScheduled) === 0) {
    state[kState] = flags | kResumeScheduled;
    nextTick(resume_, stream, state);
  }
}

function resume_(stream, state) {
  if ((state[kState] & kReading) === 0) stream.read(0);

  state[kState] &= R_NOT_RESUME_SCHEDULED;
  const emitFn = stream.emit;
  if (emitFn !== eventEmit || (stream._events !== undefined && stream._events.resume !== undefined)) {
    call1(emitFn, stream, 'resume');
  }
  flow(stream, state);
  if ((state[kState] & R_FLOWING_OR_READING) === kFlowing) stream.read(0);
}

Readable.prototype.pause = function () {
  const state = this._readableState;
  const flags = state[kState];
  if ((flags & R_HAS_FLOWING_MASK) !== kHasFlowing) {
    state[kState] = (flags | kHasFlowing) & R_NOT_FLOWING;
    const emitFn = this.emit;
    if (emitFn !== eventEmit || (this._events !== undefined && this._events.pause !== undefined)) {
      call1(emitFn, this, 'pause');
    }
  }
  state[kState] |= R_HAS_PAUSED_SET;
  return this;
};

function flow(stream, state) {
  if (state === undefined) state = stream._readableState;
  while ((state[kState] & kFlowing) !== 0 && stream.read() !== null);
}

// Wrap an old-style stream as the async data source.
// This is *not* part of the readable stream interface.
// It is an ugly unfortunate mess of history.
Readable.prototype.wrap = function (stream) {
  let paused = false;

  // TODO (ronag): Should this.destroy(err) emit
  // 'error' on the wrapped stream? Would require
  // a static factory method, e.g. Readable.wrap(stream).

  stream.on('data', (chunk) => {
    if (!this.push(chunk) && stream.pause) {
      paused = true;
      stream.pause();
    }
  });

  stream.on('end', () => {
    this.push(null);
  });

  stream.on('error', (err) => {
    errorOrDestroy(this, err);
  });

  stream.on('close', () => {
    this.destroy();
  });

  stream.on('destroy', () => {
    this.destroy();
  });

  this._read = () => {
    if (paused && stream.resume) {
      paused = false;
      stream.resume();
    }
  };

  // Proxy all the other methods. Important when wrapping filters and duplexes.
  const streamKeys = ObjectKeys(stream);
  for (let j = 0; j < streamKeys.length; j++) {
    const i = streamKeys[j];
    if (this[i] === undefined && typeof stream[i] === 'function') {
      this[i] = stream[i].bind(stream);
    }
  }

  return this;
};

Readable.prototype[SymbolAsyncIterator] = function () {
  return streamToAsyncIterator(this);
};

Readable.prototype.iterator = function (options) {
  if (options !== undefined) validateObject(options, 'options');
  return streamToAsyncIterator(this, options);
};

function streamToAsyncIterator(stream, options) {
  if (typeof stream.read !== 'function') {
    stream = Readable.wrap(stream, { objectMode: true });
  }

  const iter = createAsyncIterator(stream, options);
  iter.stream = stream;
  return iter;
}

async function* createAsyncIterator(stream, options) {
  let callback = nop;

  function next(resolve) {
    if (this === stream) {
      callback();
      callback = nop;
    } else {
      callback = resolve;
    }
  }

  stream.on('readable', next);

  let error;
  const cleanup = eos(stream, { writable: false }, (err) => {
    error = err ? aggregateTwoErrors(error, err) : null;
    callback();
    callback = nop;
  });

  try {
    while (true) {
      const chunk = stream.destroyed ? null : stream.read();
      if (chunk !== null) {
        yield chunk;
      } else if (error) {
        throw error;
      } else if (error === null) {
        return;
      } else {
        await new Promise(next);
      }
    }
  } catch (err) {
    error = aggregateTwoErrors(error, err);
    throw error;
  } finally {
    const preserveHalfOpenDuplex =
      error === null &&
      stream.allowHalfOpen === true &&
      stream.writable === true &&
      stream.writableEnded !== true;
    if (
      (error || options == null || options.destroyOnReturn !== false) &&
      (error === undefined || stream._readableState.autoDestroy) &&
      !preserveHalfOpenDuplex
    ) {
      destroyer(stream, null);
    } else {
      stream.off('readable', next);
      cleanup();
    }
  }
}

Readable.prototype.compose = function compose(stream, options) {
  if (options != null) validateObject(options, 'options');
  if (options != null && options.signal != null) validateAbortSignal(options.signal, 'options.signal');
  const composedStream = composeImpl(this, stream);
  if (options != null && options.signal) {
    // Not validating as we already validated before
    addAbortSignalNoValidate(options.signal, composedStream);
  }
  return composedStream;
};

// Making it explicit these properties are not enumerable
// because otherwise some prototype manipulation in
// userland will fail.
ObjectDefineProperties(Readable.prototype, {
  readable: {
    __proto__: null,
    configurable: true,
    get() {
      const r = this._readableState;
      // r.readable === false means that this is part of a Duplex stream
      // where the readable side was disabled upon construction.
      // Compat. The user might manually disable readable side through
      // deprecated setter.
      return !!r && r.readable !== false && !r.destroyed && !r.errorEmitted && !r.endEmitted;
    },
    set(val) {
      // Backwards compat.
      if (this._readableState) this._readableState.readable = !!val;
    },
  },
  readableDidRead: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return this._readableState.dataEmitted; },
  },
  readableAborted: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() {
      return !!(
        this._readableState.readable !== false &&
        (this._readableState.destroyed || this._readableState.errored) &&
        !this._readableState.endEmitted
      );
    },
  },
  readableHighWaterMark: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return this._readableState.highWaterMark; },
  },
  readableBuffer: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return this._readableState && this._readableState.buffer; },
  },
  readableFlowing: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return this._readableState.flowing; },
    set(state) {
      if (this._readableState) this._readableState.flowing = state;
    },
  },
  readableLength: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return this._readableState.length; },
  },
  readableObjectMode: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return this._readableState ? this._readableState.objectMode : false; },
  },
  readableEncoding: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return this._readableState ? this._readableState.encoding : null; },
  },
  errored: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return this._readableState ? this._readableState.errored : null; },
  },
  closed: {
    __proto__: null,
    configurable: true,
    get() { return this._readableState ? this._readableState.closed : false; },
  },
  destroyed: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return this._readableState ? this._readableState.destroyed : false; },
    set(value) {
      // We ignore the value if the stream
      // has not been initialized yet.
      if (!this._readableState) return;
      // Backward compatibility, the user is explicitly
      // managing destroyed.
      this._readableState.destroyed = value;
    },
  },
  readableEnded: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return this._readableState ? this._readableState.endEmitted : false; },
  },
});

// Pluck off n bytes from an array of buffers.
// Length is the combined lengths of all the buffers in the list.
// This function is designed to be inlinable, so please take care when making
// changes to the function body.
function fromList(n, state) {
  // nothing buffered.
  const stateLength = state.length;
  if (stateLength === 0) return null;

  let idx = state.bufferIndex;
  let ret;

  const buf = state.buffer;
  const len = buf.length;

  if ((state[kState] & kObjectMode) !== 0) {
    ret = buf[idx];
    buf[idx++] = null;
  } else if (!n || n >= stateLength) {
    // Read it all, truncate the list.
    if ((state[kState] & kDecoder) !== 0) {
      ret = '';
      while (idx < len) {
        ret += buf[idx];
        buf[idx++] = null;
      }
    } else if (len - idx === 0) {
      ret = new FastBuffer();
    } else if (len - idx === 1) {
      ret = buf[idx];
      buf[idx++] = null;
    } else {
      ret = Buffer.allocUnsafe(stateLength);

      let i = 0;
      while (idx < len) {
        const data = buf[idx];
        ret.set(data, i);
        i += data.length;
        buf[idx++] = null;
      }
    }
  } else {
    const first = buf[idx];
    const firstLength = first.length;
    if (n < firstLength) {
      // `slice` is the same for buffers and strings.
      ret = first.slice(0, n);
      buf[idx] = first.slice(n);
    } else if (n === firstLength) {
      // First chunk is a perfect match.
      ret = first;
      buf[idx++] = null;
    } else if ((state[kState] & kDecoder) !== 0) {
      ret = '';
      while (idx < len) {
        const str = buf[idx];
        const strLength = str.length;
        if (n > strLength) {
          ret += str;
          n -= strLength;
          buf[idx++] = null;
        } else {
          if (n === strLength) {
            ret += str;
            buf[idx++] = null;
          } else {
            ret += str.slice(0, n);
            buf[idx] = str.slice(n);
          }
          break;
        }
      }
    } else {
      ret = Buffer.allocUnsafe(n);

      const retLen = n;
      while (idx < len) {
        const data = buf[idx];
        const dataLength = data.length;
        if (n > dataLength) {
          ret.set(data, retLen - n);
          n -= dataLength;
          buf[idx++] = null;
        } else {
          if (n === dataLength) {
            ret.set(data, retLen - n);
            buf[idx++] = null;
          } else {
            ret.set(new FastBuffer(data.buffer, data.byteOffset, n), retLen - n);
            buf[idx] = new FastBuffer(data.buffer, data.byteOffset + n, dataLength - n);
          }
          break;
        }
      }
    }
  }

  if (idx === len) {
    state.buffer.length = 0;
    state.bufferIndex = 0;
  } else if (idx > 1024) {
    state.buffer.splice(0, idx);
    state.bufferIndex = 0;
  } else {
    state.bufferIndex = idx;
  }

  return ret;
}
Readable._fromList = fromList;

function endReadable(stream) {
  const state = stream._readableState;
  const flags = state[kState];
  if ((flags & R_END_EMITTED_OR_SCHEDULED) === 0) {
    state[kState] = flags | R_ENDED_AND_SCHEDULED;
    nextTick(endReadableNT, state, stream);
  }
}

function endReadableNT(state, stream) {
  let flags = state[kState] & R_NOT_END_SCHEDULED;
  state[kState] = flags;

  // Check that we didn't get one last unshift.
  if ((flags & R_END_CHECK_MASK) === 0 && state.length === 0) {
    state[kState] = flags | kEndEmitted;
    const emitFn = stream.emit;
    if (emitFn !== eventEmit || (stream._events !== undefined && stream._events.end !== undefined)) {
      call1(emitFn, stream, 'end');
    }

    if (stream.allowHalfOpen === false && stream.writable) {
      nextTick(endWritableNT, stream);
    } else if ((state[kState] & kAutoDestroy) !== 0) {
      // In case of duplex streams we need a way to detect
      // if the writable side is ready for autoDestroy as well.
      const wState = stream._writableState;
      const autoDestroy = !wState || (
        (wState[kState] & kAutoDestroy) !== 0 &&
        // We don't expect the writable to ever 'finish'
        // if writable is explicitly set to false.
        ((wState[kState] & W_FINISHED) !== 0 || (wState[kState] & W_HAS_AND_WRITABLE) === W_HAS_WRITABLE)
      );

      if (autoDestroy) stream.destroy();
    }
  }
}

function endWritableNT(stream) {
  const writable = stream.writable && !stream.writableEnded && !stream.destroyed;
  if (writable) stream.end();
}

Readable.from = function (iterable, opts) {
  return from(Readable, iterable, opts);
};

Readable.fromWeb = function (readableStream, options) {
  return newStreamReadableFromReadableStream(readableStream, options);
};

Readable.toWeb = function (streamReadable, options) {
  return newReadableStreamFromStreamReadable(streamReadable, options);
};

Readable.wrap = function (src, options) {
  return new Readable({
    objectMode: src.readableObjectMode ?? src.objectMode ?? true,
    ...options,
    destroy(err, callback) {
      destroyer(src, err);
      callback(err);
    },
  }).wrap(src);
};

// ---------------------------------------------------------------------------
// internal/streams/from

function from(Readable, iterable, opts) {
  let iterator;
  if (typeof iterable === 'string' || iterable instanceof Buffer) {
    return new Readable({
      objectMode: true,
      ...opts,
      read() {
        this.push(iterable);
        this.push(null);
      },
    });
  }

  let isAsync;
  if (iterable != null && iterable[SymbolAsyncIterator]) {
    isAsync = true;
    iterator = iterable[SymbolAsyncIterator]();
  } else if (iterable != null && iterable[SymbolIterator]) {
    isAsync = false;
    iterator = iterable[SymbolIterator]();
  } else {
    throw ERR_INVALID_ARG_TYPE('iterable', ['Iterable'], iterable);
  }

  const readable = new Readable({
    objectMode: true,
    highWaterMark: 1,
    // TODO(ronag): What options should be allowed?
    ...opts,
  });

  const originalDestroy = readable._destroy;

  // Flag to protect against _read
  // being called before last iteration completion.
  let reading = false;
  let isAsyncValues = false;

  readable._read = function () {
    if (!reading) {
      reading = true;

      if (isAsync) nextAsync();
      else if (isAsyncValues) nextSyncWithAsyncValues();
      else nextSyncWithSyncValues();
    }
  };

  readable._destroy = function (error, cb) {
    originalDestroy.call(this, error, (destroyError) => {
      const combinedError = destroyError || error;
      close(combinedError).then(
        () => nextTick(cb, combinedError),
        (closeError) => nextTick(cb, aggregateTwoErrors(combinedError, closeError)),
      );
    });
  };

  async function close(error) {
    const hadError = (error !== undefined) && (error !== null);
    const hasThrow = typeof iterator.throw === 'function';
    if (hadError && hasThrow) {
      const { value, done } = await iterator.throw(error);
      await value;
      if (done) return;
    }
    if (typeof iterator.return === 'function') {
      const { value } = await iterator.return();
      await value;
    }
  }

  // There are a lot of duplication here, it's on purpose for performance
  // reasons - to avoid await when not needed.

  function nextSyncWithSyncValues() {
    for (;;) {
      try {
        const { value, done } = iterator.next();

        if (done) {
          readable.push(null);
          return;
        }

        if (value && typeof value.then === 'function') {
          return changeToAsyncValues(value);
        }

        if (value === null) {
          reading = false;
          throw ERR_STREAM_NULL_VALUES();
        }

        if (readable.push(value)) continue;

        reading = false;
      } catch (err) {
        readable.destroy(err);
      }
      break;
    }
  }

  async function changeToAsyncValues(value) {
    isAsyncValues = true;

    try {
      const res = await value;

      if (res === null) {
        reading = false;
        throw ERR_STREAM_NULL_VALUES();
      }

      if (readable.push(res)) {
        nextSyncWithAsyncValues();
        return;
      }

      reading = false;
    } catch (err) {
      readable.destroy(err);
    }
  }

  async function nextSyncWithAsyncValues() {
    for (;;) {
      try {
        const { value, done } = iterator.next();

        if (done) {
          readable.push(null);
          return;
        }

        const res = (value && typeof value.then === 'function') ? await value : value;

        if (res === null) {
          reading = false;
          throw ERR_STREAM_NULL_VALUES();
        }

        if (readable.push(res)) continue;

        reading = false;
      } catch (err) {
        readable.destroy(err);
      }
      break;
    }
  }

  async function nextAsync() {
    for (;;) {
      try {
        const { value, done } = await iterator.next();

        if (done) {
          readable.push(null);
          return;
        }

        if (value === null) {
          reading = false;
          throw ERR_STREAM_NULL_VALUES();
        }

        if (readable.push(value)) continue;

        reading = false;
      } catch (err) {
        readable.destroy(err);
      }
      break;
    }
  }
  return readable;
}

// ---------------------------------------------------------------------------
// internal/streams/writable

const kOnFinishedValue = Symbol('kOnFinishedValue');
const kWriteCbValue = Symbol('kWriteCbValue');
const kAfterWriteTickInfoValue = Symbol('kAfterWriteTickInfoValue');
const kBufferedValue = Symbol('kBufferedValue');

// Writable-only flags (bits 9..30; bits 0..8 are shared above).
const W_SYNC = 1 << 9;
const W_FINAL_CALLED = 1 << 10;
const W_NEED_DRAIN = 1 << 11;
const W_ENDING = 1 << 12;
const W_FINISHED = 1 << 13;
const W_DECODE_STRINGS = 1 << 14;
const W_WRITING = 1 << 15;
const W_BUFFER_PROCESSING = 1 << 16;
const W_PREFINISHED = 1 << 17;
const W_ALL_BUFFERS = 1 << 18;
const W_ALL_NOOP = 1 << 19;
const W_ON_FINISHED = 1 << 20;
const W_HAS_WRITABLE = 1 << 21;
const W_WRITABLE = 1 << 22;
const W_CORKED = 1 << 23;
const W_DEFAULT_UTF8_ENCODING = 1 << 24;
const W_WRITE_CB = 1 << 25;
const W_EXPECT_WRITE_CB = 1 << 26;
const W_AFTER_WRITE_TICK_INFO = 1 << 27;
const W_AFTER_WRITE_PENDING = 1 << 28;
const W_BUFFERED = 1 << 29;
const W_ENDED = 1 << 30;
const W_HTTP_INITIAL = W_SYNC | kConstructed | kEmitClose | W_DECODE_STRINGS |
  W_DEFAULT_UTF8_ENCODING | W_ALL_BUFFERS | W_ALL_NOOP;
// The same state once end() returns after its only packet was accepted.
const W_HTTP_SENT = (W_HTTP_INITIAL & ~W_SYNC) | W_ENDING | W_FINAL_CALLED | W_PREFINISHED | W_ENDED;
// Precomputed combined WritableState bitmasks.
const W_HTTP_DESTROY_MASK = kDestroyed | kConstructed | W_BUFFERED | W_ON_FINISHED;
const W_FAST_WRITE_MASK = W_WRITING | kErrored | W_CORKED | kConstructed;
const W_PASSTHROUGH_FAST_MASK = W_FAST_WRITE_MASK | W_ENDING | kDestroyed | kObjectMode;
const W_START_WRITE = W_WRITING | W_SYNC | W_EXPECT_WRITE_CB;
const W_END_WRITE_MASK = ~(W_WRITING | W_EXPECT_WRITE_CB | W_WRITE_CB);
const W_ONWRITE_SYNC_FAST_MASK = W_EXPECT_WRITE_CB | W_SYNC | W_WRITE_CB | W_BUFFERED |
  W_NEED_DRAIN | kObjectMode | W_ENDING | kDestroyed | kErrored;
const W_ONWRITE_SYNC_FAST_WANT = W_EXPECT_WRITE_CB | W_SYNC;
const W_NOT_SYNC = ~W_SYNC;
const W_NOT_ALL_BUFFERS = ~W_ALL_BUFFERS;
const W_NOT_ALL_NOOP = ~W_ALL_NOOP;
const W_HAS_AND_WRITABLE = W_HAS_WRITABLE | W_WRITABLE;
const W_AFTER_WRITE_TICK_SET = W_AFTER_WRITE_PENDING | W_AFTER_WRITE_TICK_INFO;
const W_NEED_DRAIN_MASK = W_ENDING | W_NEED_DRAIN | kDestroyed;
const W_NEED_FINISH_MASK = W_ENDING | kDestroyed | kConstructed | W_FINISHED | W_WRITING |
  kErrorEmitted | kCloseEmitted | kErrored | W_BUFFERED;
const W_NEED_FINISH_WANT = W_ENDING | kConstructed;
const W_PREFINISH_OR_FINAL = W_PREFINISHED | W_FINAL_CALLED;
const W_FINAL_SYNC = W_FINAL_CALLED | W_SYNC;
const W_ENDING_OR_ERRORED = W_ENDING | kErrored;
const W_CLEAR_BUF_MASK = kDestroyed | W_BUFFER_PROCESSING | W_CORKED | W_BUFFERED | kConstructed;
const W_CLEAR_BUF_WANT = W_BUFFERED | kConstructed;

// node:http validates all the constructors and prototypes before entering
// these initializers. Build the ordinary stream states in their final shapes,
// skipping option bags, subclass checks and listener registration. Their
// own data properties are observable, even for an unread request or a
// one-packet reply. Never share a buffer, pipe list or callback across calls.
function initHttpReadable(stream) {
  const state = {
    highWaterMark: defaultHighWaterMarkBytes, buffer: [], bufferIndex: 0,
    length: 0, pipes: [], awaitDrainWriters: null,
  };
  setPrototypeOf(state, ReadableState.prototype);
  state[kState] = R_HTTP_INITIAL;
  stream._readableState = state;
  initHttpEvents(stream);
}

let onwriteMap = null;

function initHttpWritable(stream, finish) {
  const state = {
    highWaterMark: defaultHighWaterMarkBytes, length: 0, corked: 0,
    writelen: 0, bufferedIndex: 0, pendingcb: 0,
  };
  setPrototypeOf(state, WritableState.prototype);
  state[kState] = W_HTTP_INITIAL;
  state[kStream] = stream;
  stream._writableState = state;
  initHttpEvents(stream, finish);
}

function connectHttpWritable(stream) {
  return stream._writableState.onwrite;
}

function WritableState(options, stream, isDuplex) {
  if (options === httpOutgoing) {
    this[kState] = W_HTTP_INITIAL;
    this[kStream] = stream;
    this.highWaterMark = defaultHighWaterMarkBytes;
    this.length = 0;
    this.corked = 0;
    this.writelen = 0;
    this.bufferedIndex = 0;
    this.pendingcb = 0;
    return;
  }
  this[kState] = W_SYNC | kConstructed | kEmitClose | kAutoDestroy;
  this[kStream] = stream;

  // Object stream flag to indicate whether or not this stream
  // contains buffers or objects.
  if (options && options.objectMode) this[kState] |= kObjectMode;
  if (isDuplex && options && options.writableObjectMode) this[kState] |= kObjectMode;

  // The point at which write() starts returning false
  // Note: 0 is a valid value, means that we always return false if
  // the entire buffer is not flushed immediately on write().
  this.highWaterMark = options ?
    getHighWaterMark(this, options, 'writableHighWaterMark', isDuplex) :
    getDefaultHighWaterMark(false);

  // Should we decode strings into buffers before passing to _write?
  // this is here so that some node-core streams can optimize string
  // handling at a lower level.
  if (!options || options.decodeStrings !== false) this[kState] |= W_DECODE_STRINGS;

  // Should close be emitted on destroy. Defaults to true.
  if (options && options.emitClose === false) this[kState] &= ~kEmitClose;

  // Should .destroy() be called after 'end' (and potentially 'finish').
  if (options && options.autoDestroy === false) this[kState] &= ~kAutoDestroy;

  // Crypto is kind of old and crusty.  Historically, its default string
  // encoding is 'binary' so we have to make this configurable.
  // Everything else in the universe uses 'utf8', though.
  const defaultEncoding = options ? options.defaultEncoding : null;
  if (defaultEncoding == null || defaultEncoding === 'utf8' || defaultEncoding === 'utf-8') {
    this[kState] |= W_DEFAULT_UTF8_ENCODING;
  } else if (Buffer.isEncoding(defaultEncoding)) {
    this[kState] &= ~W_DEFAULT_UTF8_ENCODING;
    this[kDefaultEncodingValue] = defaultEncoding;
  } else {
    throw ERR_UNKNOWN_ENCODING(defaultEncoding);
  }

  // Not an actual buffer we keep track of, but a measurement
  // of how much we're waiting to get pushed to some underlying
  // socket or file.
  this.length = 0;

  // When true all writes will be buffered until .uncork() call.
  this.corked = 0;

  // The amount that is being written when _write is called.
  this.writelen = 0;

  resetBuffer(this);

  // Number of pending user-supplied write callbacks
  // this must be 0 before 'finish' can be emitted.
  this.pendingcb = 0;

  // Non-HTTP streams bind own `onwrite` directly for O(1) monomorphic slot reads
  // during multi-chunk streaming; HTTP responses (`httpOutgoing`) keep `onwrite`
  // lazy on WritableState.prototype so one-shot and coalesced responses allocate
  // zero closures per request.
  this.onwrite = onwrite.bind(undefined, stream);
}

ObjectDefineProperties(WritableState.prototype, {
  objectMode: makeBitMapDescriptor(kObjectMode),
  finalCalled: makeBitMapDescriptor(W_FINAL_CALLED),
  needDrain: makeBitMapDescriptor(W_NEED_DRAIN),
  ending: makeBitMapDescriptor(W_ENDING),
  ended: makeBitMapDescriptor(W_ENDED),
  finished: makeBitMapDescriptor(W_FINISHED),
  destroyed: makeBitMapDescriptor(kDestroyed),
  decodeStrings: makeBitMapDescriptor(W_DECODE_STRINGS),
  writing: makeBitMapDescriptor(W_WRITING),
  sync: makeBitMapDescriptor(W_SYNC),
  bufferProcessing: makeBitMapDescriptor(W_BUFFER_PROCESSING),
  constructed: makeBitMapDescriptor(kConstructed),
  prefinished: makeBitMapDescriptor(W_PREFINISHED),
  errorEmitted: makeBitMapDescriptor(kErrorEmitted),
  emitClose: makeBitMapDescriptor(kEmitClose),
  autoDestroy: makeBitMapDescriptor(kAutoDestroy),
  closed: makeBitMapDescriptor(kClosed),
  closeEmitted: makeBitMapDescriptor(kCloseEmitted),
  allBuffers: makeBitMapDescriptor(W_ALL_BUFFERS),
  allNoop: makeBitMapDescriptor(W_ALL_NOOP),
  errored: makeErroredDescriptor(),
  writable: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return (this[kState] & W_HAS_WRITABLE) !== 0 ? (this[kState] & W_WRITABLE) !== 0 : undefined; },
    set(value) {
      if (value == null) {
        this[kState] &= ~(W_HAS_WRITABLE | W_WRITABLE);
      } else if (value) {
        this[kState] |= (W_HAS_WRITABLE | W_WRITABLE);
      } else {
        this[kState] |= W_HAS_WRITABLE;
        this[kState] &= ~W_WRITABLE;
      }
    },
  },
  defaultEncoding: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return (this[kState] & W_DEFAULT_UTF8_ENCODING) !== 0 ? 'utf8' : this[kDefaultEncodingValue]; },
    set(value) {
      if (value === 'utf8' || value === 'utf-8') {
        this[kState] |= W_DEFAULT_UTF8_ENCODING;
      } else {
        this[kState] &= ~W_DEFAULT_UTF8_ENCODING;
        this[kDefaultEncodingValue] = value;
      }
    },
  },
  writecb: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return (this[kState] & W_WRITE_CB) !== 0 ? this[kWriteCbValue] : nop; },
    set(value) {
      if (value) {
        this[kWriteCbValue] = value;
        this[kState] |= W_WRITE_CB;
      } else {
        if ((this[kState] & W_WRITE_CB) !== 0) this[kWriteCbValue] = null;
        this[kState] &= ~W_WRITE_CB;
      }
    },
  },
  afterWriteTickInfo: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return (this[kState] & W_AFTER_WRITE_TICK_INFO) !== 0 ? this[kAfterWriteTickInfoValue] : null; },
    set(value) {
      this[kAfterWriteTickInfoValue] = value;
      if (value) this[kState] |= W_AFTER_WRITE_TICK_INFO;
      else this[kState] &= ~W_AFTER_WRITE_TICK_INFO;
    },
  },
  buffered: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() { return (this[kState] & W_BUFFERED) !== 0 ? this[kBufferedValue] : []; },
    set(value) {
      this[kBufferedValue] = value;
      if (value) this[kState] |= W_BUFFERED;
      else this[kState] &= ~W_BUFFERED;
    },
  },
  bufferedRequestCount: {
    __proto__: null,
    configurable: true,
    get() {
      return (this[kState] & W_BUFFERED) === 0 ? 0 : this[kBufferedValue].length - this.bufferedIndex;
    },
  },
  onwrite: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() {
      let fn = onwriteMap !== null ? onwriteMap.get(this) : undefined;
      if (fn === undefined) {
        const stream = this[kStream];
        if (stream === undefined) return undefined;
        fn = (er) => onwrite(stream, er);
        if (onwriteMap === null) onwriteMap = new WeakMap();
        onwriteMap.set(this, fn);
      }
      return fn;
    },
    set(value) {
      ObjectDefineProperty(this, 'onwrite', {
        __proto__: null, value, writable: true, enumerable: true, configurable: true,
      });
    },
  },
});

function resetBuffer(state) {
  state[kBufferedValue] = null;
  state.bufferedIndex = 0;
  state[kState] |= W_ALL_BUFFERS | W_ALL_NOOP;
  state[kState] &= ~W_BUFFERED;
}

WritableState.prototype.getBuffer = function getBuffer() {
  return (this[kState] & W_BUFFERED) === 0 ? [] : this.buffered.slice(this.bufferedIndex);
};

WritableState.prototype[kOnConstructed] = function onConstructed(stream) {
  if ((this[kState] & W_WRITING) === 0) clearBuffer(stream, this);
  if ((this[kState] & W_ENDING) !== 0) finishMaybe(stream, this);
};

function Writable(options) {
  if (!(this instanceof Writable)) return new Writable(options);

  this._writableState = new WritableState(options, this, false);

  if (options === httpOutgoing) {
    options = { autoDestroy: false, emitClose: true, decodeStrings: true };
  } else if (options) {
    if (typeof options.write === 'function') this._write = options.write;
    if (typeof options.writev === 'function') this._writev = options.writev;
    if (typeof options.destroy === 'function') this._destroy = options.destroy;
    if (typeof options.final === 'function') this._final = options.final;
    if (typeof options.construct === 'function') this._construct = options.construct;
    if (options.signal) addAbortSignal(options.signal, this);
  }

  Stream.call(this, options);

  if (this._construct != null) {
    construct(this, () => {
      this._writableState[kOnConstructed](this);
    });
  }
}
ObjectSetPrototypeOf(Writable.prototype, Stream.prototype);
ObjectSetPrototypeOf(Writable, Stream);
Writable.WritableState = WritableState;

// Duplex streams are instanceof Writable even though their prototype chain
// only runs through Readable.
ObjectDefineProperty(Writable, SymbolHasInstance, {
  __proto__: null,
  configurable: true,
  value: function (instance) {
    if (FunctionPrototypeSymbolHasInstance.call(this, instance)) return true;
    if (this !== Writable) return false;
    return !!(instance && instance._writableState instanceof WritableState);
  },
});

// Otherwise people can pipe Writable streams, which is just wrong.
Writable.prototype.pipe = function () {
  errorOrDestroy(this, ERR_STREAM_CANNOT_PIPE());
};

function _write(stream, chunk, encoding, cb) {
  const state = stream._writableState;

  if (cb == null || typeof cb !== 'function') cb = nop;

  if (chunk === null) throw ERR_STREAM_NULL_VALUES();

  const flags = state[kState];
  if ((flags & kObjectMode) === 0) {
    if (typeof chunk === 'string') {
      if (!encoding) {
        encoding = (flags & W_DEFAULT_UTF8_ENCODING) !== 0 ? 'utf8' : state[kDefaultEncodingValue];
      } else if (encoding === 'buffer' || !Buffer.isEncoding(encoding)) {
        throw ERR_UNKNOWN_ENCODING(encoding);
      }
      if ((flags & W_DECODE_STRINGS) !== 0) {
        chunk = Buffer.from(chunk, encoding);
        encoding = 'buffer';
      }
    } else {
      if (encoding && encoding !== 'buffer' && !Buffer.isEncoding(encoding)) {
        throw ERR_UNKNOWN_ENCODING(encoding);
      }
      if (chunk instanceof Buffer) {
        encoding = 'buffer';
      } else if ((nativeIsUint8Array !== null && nativeIsUint8Array(chunk)) || isArrayBufferView(chunk)) {
        chunk = uint8ArrayToBuffer(chunk);
        encoding = 'buffer';
      } else {
        throw ERR_INVALID_ARG_TYPE('chunk', ['string', 'Buffer', 'TypedArray', 'DataView'], chunk);
      }
    }
  }

  let err;
  if ((flags & W_ENDING) !== 0) {
    err = ERR_STREAM_WRITE_AFTER_END();
  } else if ((flags & kDestroyed) !== 0) {
    err = ERR_STREAM_DESTROYED('write');
  }

  if (err) {
    nextTick(cb, err);
    errorOrDestroy(stream, err, true);
    return err;
  }
  state.pendingcb++;
  return writeOrBuffer(stream, state, chunk, encoding, cb);
}

// 3-arg scalar fast path for Writable.prototype.write(chunk) with no encoding/cb.
function writeDefault(stream, state, chunk) {
  if (chunk === null) throw ERR_STREAM_NULL_VALUES();
  let flags = state[kState];
  let encoding = 'buffer';
  if ((flags & kObjectMode) === 0) {
    if (typeof chunk === 'object' && ObjectGetPrototypeOf(chunk) === FastBufferProto) {
      // Already a FastBuffer.
    } else if (typeof chunk === 'string') {
      encoding = (flags & W_DEFAULT_UTF8_ENCODING) !== 0 ? 'utf8' : state[kDefaultEncodingValue];
      if ((flags & W_DECODE_STRINGS) !== 0) {
        chunk = Buffer.from(chunk, encoding);
        encoding = 'buffer';
      }
    } else if (chunk instanceof Buffer) {
      // Subclass of Buffer.
    } else if ((nativeIsUint8Array !== null && nativeIsUint8Array(chunk)) || isArrayBufferView(chunk)) {
      chunk = uint8ArrayToBuffer(chunk);
    } else {
      throw ERR_INVALID_ARG_TYPE('chunk', ['string', 'Buffer', 'TypedArray', 'DataView'], chunk);
    }
  } else {
    encoding = undefined;
  }

  let err;
  if ((flags & W_ENDING) !== 0) {
    err = ERR_STREAM_WRITE_AFTER_END();
  } else if ((flags & kDestroyed) !== 0) {
    err = ERR_STREAM_DESTROYED('write');
  }
  if (err) {
    nextTick(nop, err);
    errorOrDestroy(stream, err, true);
    return false;
  }

  // Fused PassThrough byte-streaming fast path: avoid virtual _write / push /
  // state.onwrite closure / duplicate Buffer checks while keeping exact state
  // flags during emitData for re-entrant listeners.
  if ((flags & W_PASSTHROUGH_FAST_MASK) === kConstructed &&
      encoding === 'buffer' &&
      stream._write === transformWrite &&
      stream._transform === passThroughTransform &&
      stream.push === readablePush) {
    const rState = stream._readableState;
    const rFlags = rState[kState];
    const len = chunk.length;
    if (len > 0 && (rFlags & R_PUSH_FLOW_FAST_MASK) === R_PUSH_FLOW_FAST_WANT && rState.length === 0) {
      state.pendingcb++;
      state.length += len;
      state.writelen = len;
      state[kState] = flags | W_START_WRITE;

      let rf = rFlags & R_NOT_READING;
      if ((rf & kMultiAwaitDrain) !== 0) rState.awaitDrainWriters.clear();
      else rState.awaitDrainWriters = null;
      rState[kState] = rf | kDataEmitted;

      emitData(stream, chunk);

      rf = rState[kState];
      if ((rf & R_MAYBE_READ_MASK) === kConstructed &&
          !(stream._read === transformRead && stream[kCallback] === null && stream.read === readableRead)) {
        rState[kState] = rf | kReadingMore;
        nextTick(maybeReadMore_, stream, rState);
      }

      let wf = state[kState];
      if ((rf & kEnded) !== 0) {
        nextTick(state.onwrite);
      } else if ((wf & W_ENDED) === 0 && rState.length !== 0 && rState.length >= rState.highWaterMark) {
        stream[kCallback] = state.onwrite;
      } else if ((wf & W_ONWRITE_SYNC_FAST_MASK) === W_ONWRITE_SYNC_FAST_WANT) {
        wf &= (W_END_WRITE_MASK & W_NOT_SYNC);
        state[kState] = wf;
        state.length -= state.writelen;
        state.writelen = 0;
        state.pendingcb--;
        const ret = state.length < state.highWaterMark || state.length === 0;
        if (!ret) state[kState] = wf | W_NEED_DRAIN;
        return ret;
      } else {
        onwrite(stream);
      }

      wf = state[kState] & W_NOT_SYNC;
      state[kState] = wf;
      const ret = state.length < state.highWaterMark || state.length === 0;
      if (!ret) {
        wf |= W_NEED_DRAIN;
        state[kState] = wf;
      }
      return ret && (wf & S_DESTROYED_OR_ERRORED) === 0;
    }
  }

  state.pendingcb++;
  const len = (flags & kObjectMode) !== 0 ? 1 : chunk.length;
  state.length += len;

  if ((flags & W_FAST_WRITE_MASK) !== kConstructed) {
    if ((flags & W_BUFFERED) === 0) {
      flags |= W_BUFFERED;
      state[kBufferedValue] = [];
    }
    state[kBufferedValue].push({ chunk, encoding, callback: nop });
    if ((flags & W_ALL_BUFFERS) !== 0 && encoding !== 'buffer') flags &= W_NOT_ALL_BUFFERS;
    state[kState] = flags;
  } else {
    state.writelen = len;
    state[kState] = flags | W_START_WRITE;
    stream._write(chunk, encoding, state.onwrite);
    flags = state[kState] & W_NOT_SYNC;
    state[kState] = flags;
  }

  const ret = state.length < state.highWaterMark || state.length === 0;
  if (!ret) {
    flags |= W_NEED_DRAIN;
    state[kState] = flags;
  }
  return ret && (flags & S_DESTROYED_OR_ERRORED) === 0;
}

Writable.prototype.write = function (chunk, encoding, cb) {
  if (encoding === undefined && cb === undefined) {
    return writeDefault(this, this._writableState, chunk);
  }
  if (encoding != null && typeof encoding === 'function') {
    cb = encoding;
    encoding = null;
  }
  return _write(this, chunk, encoding, cb) === true;
};

Writable.prototype.cork = function () {
  const state = this._writableState;
  state[kState] |= W_CORKED;
  state.corked++;
};

Writable.prototype.uncork = function () {
  const state = this._writableState;
  if (state.corked) {
    state.corked--;
    if (!state.corked) state[kState] &= ~W_CORKED;
    if ((state[kState] & W_WRITING) === 0) clearBuffer(this, state);
  }
};

Writable.prototype.setDefaultEncoding = function setDefaultEncoding(encoding) {
  // node::ParseEncoding() requires lower case.
  if (typeof encoding === 'string') encoding = encoding.toLowerCase();
  if (!Buffer.isEncoding(encoding)) throw ERR_UNKNOWN_ENCODING(encoding);
  this._writableState.defaultEncoding = encoding;
  return this;
};

// If we're already writing something, then just put this
// in the queue, and wait our turn.  Otherwise, call _write
// If we return false, then we need a drain event, so set that flag.
function writeOrBuffer(stream, state, chunk, encoding, callback) {
  let flags = state[kState];
  const len = (flags & kObjectMode) !== 0 ? 1 : chunk.length;

  state.length += len;

  if ((flags & W_FAST_WRITE_MASK) !== kConstructed) {
    if ((flags & W_BUFFERED) === 0) {
      flags |= W_BUFFERED;
      state[kBufferedValue] = [];
    }

    state[kBufferedValue].push({ chunk, encoding, callback });
    if ((flags & W_ALL_BUFFERS) !== 0 && encoding !== 'buffer') flags &= W_NOT_ALL_BUFFERS;
    if ((flags & W_ALL_NOOP) !== 0 && callback !== nop) flags &= W_NOT_ALL_NOOP;
    state[kState] = flags;
  } else {
    state.writelen = len;
    if (callback !== nop) {
      state[kWriteCbValue] = callback;
      flags |= W_WRITE_CB;
    }
    state[kState] = flags | W_START_WRITE;
    stream._write(chunk, encoding, state.onwrite);
    flags = state[kState] & W_NOT_SYNC;
    state[kState] = flags;
  }

  const ret = state.length < state.highWaterMark || state.length === 0;

  if (!ret) {
    flags |= W_NEED_DRAIN;
    state[kState] = flags;
  }

  // Return false if errored or destroyed in order to break
  // any synchronous while(stream.write(data)) loops.
  return ret && (flags & S_DESTROYED_OR_ERRORED) === 0;
}

function doWrite(stream, state, writev, len, chunk, encoding, cb) {
  let flags = state[kState];
  state.writelen = len;
  if (cb !== nop) {
    state[kWriteCbValue] = cb;
    flags |= W_WRITE_CB;
  }
  state[kState] = flags | W_START_WRITE;
  if ((flags & kDestroyed) !== 0) state.onwrite(ERR_STREAM_DESTROYED('write'));
  else if (writev) stream._writev(chunk, state.onwrite);
  else stream._write(chunk, encoding, state.onwrite);
  state[kState] &= W_NOT_SYNC;
}

function onwriteError(stream, state, er, cb) {
  --state.pendingcb;

  cb(er);
  // Ensure callbacks are invoked even when autoDestroy is
  // not enabled. Passing `er` here doesn't make sense since
  // it's related to one specific write, not to the buffered
  // writes.
  errorBuffer(state);
  // This can emit error, but error must always follow cb.
  errorOrDestroy(stream, er);
}

function onwrite(stream, er) {
  const state = stream._writableState;
  let flags = state[kState];

  if (!er && (flags & W_ONWRITE_SYNC_FAST_MASK) === W_ONWRITE_SYNC_FAST_WANT) {
    state[kState] = flags & W_END_WRITE_MASK;
    state.length -= state.writelen;
    state.writelen = 0;
    state.pendingcb--;
    return;
  }

  if ((flags & W_EXPECT_WRITE_CB) === 0) {
    errorOrDestroy(stream, ERR_MULTIPLE_CALLBACK());
    return;
  }

  const sync = (flags & W_SYNC) !== 0;
  let cb = nop;
  if ((flags & W_WRITE_CB) !== 0) {
    cb = state[kWriteCbValue];
    state[kWriteCbValue] = null;
  }
  flags &= W_END_WRITE_MASK;
  state[kState] = flags;
  state.length -= state.writelen;
  state.writelen = 0;

  if (er) {
    // Avoid V8 leak, https://github.com/nodejs/node/pull/34103#issuecomment-652002364
    er.stack; // eslint-disable-line no-unused-expressions

    if ((flags & kErrored) === 0) {
      state[kErroredValue] = er;
      state[kState] = flags | kErrored;
    }

    // In case of duplex streams we need to notify the readable side of the
    // error.
    if (stream._readableState && !stream._readableState.errored) {
      stream._readableState.errored = er;
    }

    if (sync) nextTick(onwriteError, stream, state, er, cb);
    else onwriteError(stream, state, er, cb);
  } else {
    if ((flags & W_BUFFERED) !== 0) {
      clearBuffer(stream, state);
      flags = state[kState];
    }

    if (sync) {
      const needDrain = (flags & W_NEED_DRAIN) !== 0 && state.length === 0;
      // Node.js evaluates `state & kDestroyed !== 0` here, which by operator
      // precedence tests the object-mode bit; keep that for identical timing.
      const needTick = needDrain || (flags & 1) !== 0 || cb !== nop;

      // It is a common case that the callback passed to .write() is always
      // the same. In that case, we do not schedule a new nextTick(), but
      // rather just increase a counter, to improve performance and avoid
      // memory allocations.
      if (cb === nop) {
        if ((flags & W_AFTER_WRITE_PENDING) === 0 && needTick) {
          nextTick(afterWrite, stream, state, 1, cb);
          state[kState] = flags | W_AFTER_WRITE_PENDING;
        } else {
          state.pendingcb--;
          if ((flags & W_ENDING) !== 0) finishMaybe(stream, state, true);
        }
      } else if ((flags & W_AFTER_WRITE_TICK_INFO) !== 0 &&
                 state[kAfterWriteTickInfoValue].cb === cb) {
        state[kAfterWriteTickInfoValue].count++;
      } else if (needTick) {
        state[kAfterWriteTickInfoValue] = { count: 1, cb, stream, state };
        nextTick(afterWriteTick, state[kAfterWriteTickInfoValue]);
        state[kState] = flags | W_AFTER_WRITE_TICK_SET;
      } else {
        state.pendingcb--;
        if ((flags & W_ENDING) !== 0) finishMaybe(stream, state, true);
      }
    } else {
      afterWrite(stream, state, 1, cb);
    }
  }
}

function afterWriteTick({ stream, state, count, cb }) {
  state[kState] &= ~W_AFTER_WRITE_TICK_INFO;
  state[kAfterWriteTickInfoValue] = null;
  return afterWrite(stream, state, count, cb);
}

function afterWrite(stream, state, count, cb) {
  state[kState] &= ~W_AFTER_WRITE_PENDING;

  const needDrain = (state[kState] & (W_ENDING | W_NEED_DRAIN | kDestroyed)) === W_NEED_DRAIN &&
    state.length === 0;
  if (needDrain) {
    state[kState] &= ~W_NEED_DRAIN;
    stream.emit('drain');
  }

  while (count-- > 0) {
    state.pendingcb--;
    cb(null);
  }

  if ((state[kState] & kDestroyed) !== 0) errorBuffer(state);

  if ((state[kState] & W_ENDING) !== 0) finishMaybe(stream, state, true);
}

// If there's something in the buffer waiting, then invoke callbacks.
function errorBuffer(state) {
  if ((state[kState] & W_WRITING) !== 0) return;

  if ((state[kState] & W_BUFFERED) !== 0) {
    const buffered = state[kBufferedValue];
    for (let n = state.bufferedIndex; n < buffered.length; ++n) {
      const { chunk, callback } = buffered[n];
      const len = (state[kState] & kObjectMode) !== 0 ? 1 : chunk.length;
      state.length -= len;
      callback(state.errored ?? ERR_STREAM_DESTROYED('write'));
    }
  }

  callFinishedCallbacks(state, state.errored ?? ERR_STREAM_DESTROYED('end'));

  resetBuffer(state);
}

// If there's something in the buffer waiting, then process it.
function clearBuffer(stream, state) {
  if ((state[kState] & (kDestroyed | W_BUFFER_PROCESSING | W_CORKED | W_BUFFERED | kConstructed)) !==
      (W_BUFFERED | kConstructed)) {
    return;
  }

  const objectMode = (state[kState] & kObjectMode) !== 0;
  const buffered = state[kBufferedValue];
  const bufferedIndex = state.bufferedIndex;
  const bufferedLength = buffered.length - bufferedIndex;

  if (!bufferedLength) return;

  let i = bufferedIndex;

  state[kState] |= W_BUFFER_PROCESSING;
  if (bufferedLength > 1 && stream._writev) {
    state.pendingcb -= bufferedLength - 1;

    const callback = (state[kState] & W_ALL_NOOP) !== 0 ? nop : (err) => {
      for (let n = i; n < buffered.length; ++n) buffered[n].callback(err);
    };
    // Make a copy of `buffered` if it's going to be used by `callback` above,
    // since `doWrite` will mutate the array.
    const chunks = (state[kState] & W_ALL_NOOP) !== 0 && i === 0 ? buffered : buffered.slice(i);
    chunks.allBuffers = (state[kState] & W_ALL_BUFFERS) !== 0;

    doWrite(stream, state, true, state.length, chunks, '', callback);

    resetBuffer(state);
  } else {
    do {
      const { chunk, encoding, callback } = buffered[i];
      buffered[i++] = null;
      const len = objectMode ? 1 : chunk.length;
      doWrite(stream, state, false, len, chunk, encoding, callback);
    } while (i < buffered.length && (state[kState] & W_WRITING) === 0);

    if (i === buffered.length) {
      resetBuffer(state);
    } else if (i > 256 && i * 2 >= buffered.length) {
      buffered.splice(0, i);
      state.bufferedIndex = 0;
    } else {
      state.bufferedIndex = i;
    }
  }
  state[kState] &= ~W_BUFFER_PROCESSING;
}

Writable.prototype._write = function (chunk, encoding, cb) {
  if (this._writev) {
    this._writev([{ chunk, encoding }], cb);
  } else {
    throw ERR_METHOD_NOT_IMPLEMENTED('_write()');
  }
};

Writable.prototype._writev = null;

const W_HTTP_FAST_MASK = W_WRITING | W_CORKED | W_ENDING | kDestroyed | kErrored |
  kObjectMode | W_BUFFERED | W_NEED_DRAIN | kConstructed;

function canFastHttpWrite(state) {
  const flags = state[kState];
  if ((flags & W_HTTP_FAST_MASK) !== kConstructed || state.length !== 0) return false;
  if ((flags & W_SYNC) !== 0) state[kState] = flags & ~W_SYNC;
  return true;
}

// For a listener's one-packet response, the host accepts the entire write
// synchronously. Only a pristine byte stream using the default UTF-8 codec
// can skip the write queue. W_SYNC is cleared after the very first write.
function canEndInOnePacket(state) {
  return state[kState] === W_HTTP_INITIAL && state.length === 0 && state.pendingcb === 0;
}

Writable.prototype.end = function (chunk, encoding, cb) {
  const state = this._writableState;

  if (typeof chunk === 'function') {
    cb = chunk;
    chunk = null;
    encoding = null;
  } else if (typeof encoding === 'function') {
    cb = encoding;
    encoding = null;
  }

  let err;

  if (chunk != null) {
    const ret = _write(this, chunk, encoding);
    if (ret instanceof Error) err = ret;
  }

  // .end() fully uncorks.
  if ((state[kState] & W_CORKED) !== 0) {
    state.corked = 1;
    this.uncork();
  }

  if (err) {
    // Do nothing...
  } else if ((state[kState] & (W_ENDING | kErrored)) === 0) {
    // This is forgiving in terms of unnecessary calls to end() and can hide
    // logic errors. However, usually such errors are harmless and causing a
    // hard error can be disproportionately destructive. It is not always
    // trivial for the user to determine whether end() needs to be called
    // or not.

    state[kState] |= W_ENDING;
    finishMaybe(this, state, true);
    state[kState] |= W_ENDED;
  } else if ((state[kState] & W_FINISHED) !== 0) {
    err = ERR_STREAM_ALREADY_FINISHED('end');
  } else if ((state[kState] & kDestroyed) !== 0) {
    err = ERR_STREAM_DESTROYED('end');
  }

  if (typeof cb === 'function') {
    if (err) {
      nextTick(cb, err);
    } else if ((state[kState] & kErrored) !== 0) {
      nextTick(cb, state[kErroredValue]);
    } else if ((state[kState] & W_FINISHED) !== 0) {
      nextTick(cb, null);
    } else {
      state[kState] |= W_ON_FINISHED;
      if (state[kOnFinishedValue] == null) state[kOnFinishedValue] = [];
      state[kOnFinishedValue].push(cb);
    }
  }

  return this;
};

function needFinish(state) {
  return (state[kState] & W_NEED_FINISH_MASK) === W_NEED_FINISH_WANT && state.length === 0;
}

function onFinish(stream, state, err) {
  if ((state[kState] & W_PREFINISHED) !== 0) {
    errorOrDestroy(stream, err ?? ERR_MULTIPLE_CALLBACK());
    return;
  }
  state.pendingcb--;
  if (err) {
    callFinishedCallbacks(state, err);
    errorOrDestroy(stream, err, (state[kState] & W_SYNC) !== 0);
  } else if (needFinish(state)) {
    state[kState] |= W_PREFINISHED;
    const emitFn = stream.emit;
    if (emitFn !== eventEmit || (stream._events !== undefined && stream._events.prefinish !== undefined)) {
      call1(emitFn, stream, 'prefinish');
    }
    // Backwards compat. Don't check state.sync here.
    // Some streams assume 'finish' will be emitted
    // asynchronously relative to _final callback.
    state.pendingcb++;
    nextTick(finish, stream, state);
  }
}

let httpFinal, sendHttpResponse;
function registerHttpFinal(final, send) {
  httpFinal = final;
  sendHttpResponse = send;
}

function finalCallback(stream, state) {
  return (err) => onFinish(stream, state, err);
}

function prefinish(stream, state) {
  const flags = state[kState];
  if ((flags & W_PREFINISH_OR_FINAL) !== 0) return;

  const final = stream._final;
  if (typeof final === 'function' && (flags & kDestroyed) === 0) {
    state[kState] = flags | W_FINAL_SYNC;
    state.pendingcb++;

    try {
      if (final === httpFinal) {
        // Preserve both observable lookups. An accessor can return a
        // different method once pendingcb and sync have been updated.
        const method = stream._final;
        if (method === final) {
          sendHttpResponse(stream);
          onFinish(stream, state);
        } else {
          call1(method, stream, finalCallback(stream, state));
        }
      } else {
        stream._final(finalCallback(stream, state));
      }
    } catch (err) {
      onFinish(stream, state, err);
    }

    state[kState] &= W_NOT_SYNC;
  } else {
    state[kState] = flags | W_PREFINISH_OR_FINAL;
    const emitFn = stream.emit;
    if (emitFn !== eventEmit || (stream._events !== undefined && stream._events.prefinish !== undefined)) {
      call1(emitFn, stream, 'prefinish');
    }
  }
}

function finishMaybe(stream, state, sync) {
  if (needFinish(state)) {
    prefinish(stream, state);
    if (state.pendingcb === 0) {
      if (sync) {
        state.pendingcb++;
        nextTick(finishMaybeNT, stream, state);
      } else if (needFinish(state)) {
        state.pendingcb++;
        finish(stream, state);
      }
    }
  }
}

function finishMaybeNT(stream, state) {
  if (needFinish(state)) finish(stream, state);
  else state.pendingcb--;
}

function finish(stream, state) {
  state.pendingcb--;
  const flags = state[kState] | W_FINISHED;
  state[kState] = flags;

  if ((flags & W_ON_FINISHED) !== 0) callFinishedCallbacks(state, null);

  const emitFn = stream.emit;
  if (emitFn !== eventEmit || (stream._events !== undefined && stream._events.finish !== undefined)) {
    call1(emitFn, stream, 'finish');
  }

  if ((state[kState] & kAutoDestroy) !== 0) {
    // In case of duplex streams we need a way to detect
    // if the readable side is ready for autoDestroy as well.
    const rState = stream._readableState;
    const autoDestroy = !rState || (
      (rState[kState] & kAutoDestroy) !== 0 &&
      // We don't expect the readable to ever 'end'
      // if readable is explicitly set to false.
      ((rState[kState] & kEndEmitted) !== 0 || rState.readable === false)
    );
    if (autoDestroy) stream.destroy();
  }
}

// The rest of end() after __es.node_http_end wrote W_HTTP_SENT and counted
// one pending callback: queue 'finish', then register the callback.
function finishHttpPacket(stream, cb) {
  const state = stream._writableState;
  nextTick(finish, stream, state);
  if (typeof cb === 'function') {
    state[kState] |= W_ON_FINISHED;
    state[kOnFinishedValue] = [cb];
  }
}

function callFinishedCallbacks(state, err) {
  if ((state[kState] & W_ON_FINISHED) === 0) return;

  const onfinishCallbacks = state[kOnFinishedValue];
  state[kOnFinishedValue] = null;
  state[kState] &= ~W_ON_FINISHED;
  for (let i = 0; i < onfinishCallbacks.length; i++) onfinishCallbacks[i](err);
}

ObjectDefineProperties(Writable.prototype, {
  closed: {
    __proto__: null,
    configurable: true,
    get() { return this._writableState ? (this._writableState[kState] & kClosed) !== 0 : false; },
  },
  destroyed: {
    __proto__: null,
    configurable: true,
    get() { return this._writableState ? (this._writableState[kState] & kDestroyed) !== 0 : false; },
    set(value) {
      // Backward compatibility, the user is explicitly managing destroyed.
      if (!this._writableState) return;
      if (value) this._writableState[kState] |= kDestroyed;
      else this._writableState[kState] &= ~kDestroyed;
    },
  },
  writable: {
    __proto__: null,
    configurable: true,
    get() {
      const w = this._writableState;
      // w.writable === false means that this is part of a Duplex stream
      // where the writable side was disabled upon construction.
      // Compat. The user might manually disable writable side through
      // deprecated setter.
      return !!w && w.writable !== false &&
        (w[kState] & (W_ENDING | W_ENDED | kDestroyed | kErrored)) === 0;
    },
    set(val) {
      // Backwards compatible.
      if (this._writableState) this._writableState.writable = !!val;
    },
  },
  writableFinished: {
    __proto__: null,
    configurable: true,
    get() {
      const state = this._writableState;
      return state ? (state[kState] & W_FINISHED) !== 0 : false;
    },
  },
  writableObjectMode: {
    __proto__: null,
    configurable: true,
    get() {
      const state = this._writableState;
      return state ? (state[kState] & kObjectMode) !== 0 : false;
    },
  },
  writableBuffer: {
    __proto__: null,
    configurable: true,
    get() {
      const state = this._writableState;
      return state && state.getBuffer();
    },
  },
  writableEnded: {
    __proto__: null,
    configurable: true,
    get() {
      const state = this._writableState;
      return state ? (state[kState] & W_ENDING) !== 0 : false;
    },
  },
  writableNeedDrain: {
    __proto__: null,
    configurable: true,
    get() {
      const state = this._writableState;
      return state ? (state[kState] & (kDestroyed | W_ENDING | W_NEED_DRAIN)) === W_NEED_DRAIN : false;
    },
  },
  writableHighWaterMark: {
    __proto__: null,
    configurable: true,
    get() {
      const state = this._writableState;
      return state == null ? undefined : state.highWaterMark;
    },
  },
  writableCorked: {
    __proto__: null,
    configurable: true,
    get() {
      const state = this._writableState;
      return state ? state.corked : 0;
    },
  },
  writableLength: {
    __proto__: null,
    configurable: true,
    get() {
      const state = this._writableState;
      return state == null ? undefined : state.length;
    },
  },
  errored: {
    __proto__: null,
    enumerable: false,
    configurable: true,
    get() {
      const state = this._writableState;
      return state ? state.errored : null;
    },
  },
  writableAborted: {
    __proto__: null,
    configurable: true,
    get() {
      const state = this._writableState;
      return (
        (state[kState] & (W_HAS_WRITABLE | W_WRITABLE)) !== W_HAS_WRITABLE &&
        (state[kState] & (kDestroyed | kErrored)) !== 0 &&
        (state[kState] & W_FINISHED) === 0
      );
    },
  },
});

Writable.prototype.destroy = function (err, cb) {
  const state = this._writableState;

  // Invoke pending callbacks.
  if ((state[kState] & (W_BUFFERED | W_ON_FINISHED)) !== 0 && (state[kState] & kDestroyed) === 0) {
    nextTick(errorBuffer, state);
  }

  destroy.call(this, err, cb);
  return this;
};

Writable.prototype._undestroy = undestroy;
Writable.prototype._destroy = function (err, cb) {
  cb(err);
};

Writable.prototype[EE.captureRejectionSymbol] = function (err) {
  this.destroy(err);
};

Writable.fromWeb = function (writableStream, options) {
  return newStreamWritableFromWritableStream(writableStream, options);
};

Writable.toWeb = function (streamWritable) {
  return newWritableStreamFromStreamWritable(streamWritable);
};

Writable.prototype[kAsyncDispose] = async function () {
  let error;
  if (!this.destroyed) {
    error = this.writableFinished ? null : new AbortError();
    this.destroy(error);
  }
  await new Promise((resolve, reject) =>
    eos(this, (err) => (err && err.name !== 'AbortError' ? reject(err) : resolve(null))),
  );
};

// ---------------------------------------------------------------------------
// internal/streams/duplex
//
// A Duplex is a Readable whose prototype also carries the Writable methods
// (Writable[Symbol.hasInstance] makes it `instanceof Writable`).

function Duplex(options) {
  if (!(this instanceof Duplex)) return new Duplex(options);

  this._readableState = new ReadableState(options, this, true);
  this._writableState = new WritableState(options, this, true);

  if (options) {
    this.allowHalfOpen = options.allowHalfOpen !== false;

    if (options.readable === false) {
      this._readableState.readable = false;
      this._readableState.ended = true;
      this._readableState.endEmitted = true;
    }

    if (options.writable === false) {
      this._writableState.writable = false;
      this._writableState.ending = true;
      this._writableState.ended = true;
      this._writableState.finished = true;
    }

    if (typeof options.read === 'function') this._read = options.read;
    if (typeof options.write === 'function') this._write = options.write;
    if (typeof options.writev === 'function') this._writev = options.writev;
    if (typeof options.destroy === 'function') this._destroy = options.destroy;
    if (typeof options.final === 'function') this._final = options.final;
    if (typeof options.construct === 'function') this._construct = options.construct;
    if (options.signal) addAbortSignal(options.signal, this);
  } else {
    this.allowHalfOpen = true;
  }

  Stream.call(this, options);

  if (this._construct != null) {
    construct(this, () => {
      this._readableState[kOnConstructed](this);
      this._writableState[kOnConstructed](this);
    });
  }
}
ObjectSetPrototypeOf(Duplex.prototype, Readable.prototype);
ObjectSetPrototypeOf(Duplex, Readable);

{
  const keys = ObjectKeys(Writable.prototype);
  // Allow the keys array to be GC'ed.
  for (let i = 0; i < keys.length; i++) {
    const method = keys[i];
    if (!Duplex.prototype[method]) Duplex.prototype[method] = Writable.prototype[method];
  }
}

// Use the `destroy` method of `Writable`.
Duplex.prototype.destroy = Writable.prototype.destroy;

{
  const descriptor = (name) => ({ __proto__: null, ...ObjectGetOwnPropertyDescriptor(Writable.prototype, name) });
  ObjectDefineProperties(Duplex.prototype, {
    writable: descriptor('writable'),
    writableHighWaterMark: descriptor('writableHighWaterMark'),
    writableObjectMode: descriptor('writableObjectMode'),
    writableBuffer: descriptor('writableBuffer'),
    writableLength: descriptor('writableLength'),
    writableFinished: descriptor('writableFinished'),
    writableCorked: descriptor('writableCorked'),
    writableEnded: descriptor('writableEnded'),
    writableNeedDrain: descriptor('writableNeedDrain'),
    destroyed: {
      __proto__: null,
      configurable: true,
      get() {
        if (this._readableState === undefined || this._writableState === undefined) return false;
        return this._readableState.destroyed && this._writableState.destroyed;
      },
      set(value) {
        // Backward compatibility, the user is explicitly
        // managing destroyed.
        if (this._readableState && this._writableState) {
          this._readableState.destroyed = value;
          this._writableState.destroyed = value;
        }
      },
    },
  });
}

Duplex.fromWeb = function (pair, options) {
  return newStreamDuplexFromReadableWritablePair(pair, options);
};

Duplex.toWeb = function (duplex, options) {
  return newReadableWritablePairFromDuplex(duplex, options);
};

Duplex.from = function (body) {
  return duplexify(body, 'body');
};

// ---------------------------------------------------------------------------
// internal/streams/transform
//
// A Transform's writable side feeds _transform(); its readable side carries
// what the transform pushes. The writable side's callback is held while the
// readable buffer is at its highWaterMark, which applies backpressure.

const kCallback = Symbol('kCallback');

function Transform(options) {
  if (!(this instanceof Transform)) return new Transform(options);

  // TODO (ronag): This should preferably always be
  // applied but would be semver-major. Or even better;
  // make Transform a Readable with the Writable interface.
  const readableHighWaterMark = options ?
    getHighWaterMark(this, options, 'readableHighWaterMark', true) : null;
  if (readableHighWaterMark === 0) {
    // A Duplex will buffer both on the writable and readable side while
    // a Transform just wants to buffer hwm number of elements. To avoid
    // buffering twice we disable buffering on the writable side.
    options = {
      ...options,
      highWaterMark: null,
      readableHighWaterMark,
      writableHighWaterMark: options.writableHighWaterMark || 0,
    };
  }

  Duplex.call(this, options);

  // We have implemented the _read method, and done the other things
  // that Readable wants before the first _read call, so unset the
  // sync guard flag.
  this._readableState[kState] &= ~kSync;

  this[kCallback] = null;

  if (options) {
    if (typeof options.transform === 'function') this._transform = options.transform;
    if (typeof options.flush === 'function') this._flush = options.flush;
  }

  // When the writable side finishes, then flush out anything remaining.
  // Backwards compat. Some Transform streams incorrectly implement _final
  // instead of or in addition to _flush. By using 'prefinish' instead of
  // implementing _final we continue supporting this unfortunate use case.
  this.on('prefinish', transformPrefinish);
}
ObjectSetPrototypeOf(Transform.prototype, Duplex.prototype);
ObjectSetPrototypeOf(Transform, Duplex);

function transformFinal(cb) {
  if (typeof this._flush === 'function' && !this.destroyed) {
    this._flush((er, data) => {
      if (er) {
        if (cb) cb(er);
        else this.destroy(er);
        return;
      }

      if (data != null) this.push(data);
      this.push(null);
      if (cb) cb();
    });
  } else {
    this.push(null);
    if (cb) cb();
  }
}

function transformPrefinish() {
  if (this._final !== transformFinal) call0(transformFinal, this);
}

Transform.prototype._final = transformFinal;

Transform.prototype._transform = function (chunk, encoding, callback) {
  throw ERR_METHOD_NOT_IMPLEMENTED('_transform()');
};

function passThroughTransform(chunk, encoding, cb) {
  cb(null, chunk);
}

function transformWrite(chunk, encoding, callback) {
  const rState = this._readableState;
  const wState = this._writableState;
  const length = rState.length;
  const transform = this._transform;

  // Fast path for PassThrough (zero closure allocation, zero indirect _transform call).
  if (transform === passThroughTransform) {
    if (chunk != null) this.push(chunk);
    if ((rState[kState] & kEnded) !== 0) {
      nextTick(callback);
    } else if (
      (wState[kState] & W_ENDED) !== 0 ||
      length === rState.length ||
      rState.length < rState.highWaterMark
    ) {
      callback();
    } else {
      this[kCallback] = callback;
    }
    return;
  }

  call3(transform, this, chunk, encoding, (err, val) => {
    if (err) {
      callback(err);
      return;
    }

    if (val != null) this.push(val);

    if ((rState[kState] & kEnded) !== 0) {
      // If user has called this.push(null) we have to
      // delay the callback to properly propagate the new
      // state.
      nextTick(callback);
    } else if (
      (wState[kState] & W_ENDED) !== 0 || // Backwards compat.
      length === rState.length || // Backwards compat.
      rState.length < rState.highWaterMark
    ) {
      callback();
    } else {
      this[kCallback] = callback;
    }
  });
}
Transform.prototype._write = transformWrite;

function transformRead() {
  if (this[kCallback]) {
    const callback = this[kCallback];
    this[kCallback] = null;
    callback();
  }
}
Transform.prototype._read = transformRead;

// ---------------------------------------------------------------------------
// internal/streams/passthrough

function PassThrough(options) {
  if (!(this instanceof PassThrough)) return new PassThrough(options);
  Transform.call(this, options);
}
ObjectSetPrototypeOf(PassThrough.prototype, Transform.prototype);
ObjectSetPrototypeOf(PassThrough, Transform);

PassThrough.prototype._transform = passThroughTransform;

// ---------------------------------------------------------------------------
// internal/streams/duplexpair

const kOtherSide = Symbol('kOtherSide');

class DuplexSide extends Duplex {
  constructor(options) {
    super(options);
    this[kCallback] = null;
    this[kOtherSide] = null;
  }

  _read() {
    const callback = this[kCallback];
    if (callback) {
      this[kCallback] = null;
      callback();
    }
  }

  _write(chunk, encoding, callback) {
    if (chunk.length === 0) {
      nextTick(callback);
    } else {
      this[kOtherSide].push(chunk);
      this[kOtherSide][kCallback] = callback;
    }
  }

  _final(callback) {
    this[kOtherSide].on('end', callback);
    this[kOtherSide].push(null);
  }

  _destroy(err, callback) {
    const otherSide = this[kOtherSide];

    if (otherSide !== null && !otherSide.destroyed) {
      nextTick(() => {
        if (otherSide.destroyed) return;
        if (err) {
          // Destroy the other side, without passing the 'error' event.
          otherSide.destroy();
        } else {
          // Signal EOF to the other side.
          otherSide.push(null);
        }
      });
    }

    callback(err);
  }
}

function duplexPair(options) {
  const side0 = new DuplexSide(options);
  const side1 = new DuplexSide(options);
  side0[kOtherSide] = side1;
  side1[kOtherSide] = side0;
  return [side0, side1];
}

// ---------------------------------------------------------------------------
// internal/streams/end-of-stream

// eos() callbacks run in the AsyncLocalStorage frame current when eos() was
// called, like Node's AsyncResource binding. Nothing is wrapped when no frame
// is active.
const frameGet = typeof __es.node_async_frame_get === 'function' ? __es.node_async_frame_get : null;
const frameSet = typeof __es.node_async_frame_set === 'function' ? __es.node_async_frame_set : null;

function bindAsyncFrame(fn) {
  if (frameGet === null) return fn;
  const frame = frameGet();
  if (frame == null) return fn;
  return function (...args) {
    const prev = frameGet();
    frameSet(frame);
    try {
      return Reflect.apply(fn, this, args);
    } finally {
      frameSet(prev);
    }
  };
}

function getEosErrored(stream) {
  const errored = isWritableErrored(stream) || isReadableErrored(stream);
  return (typeof errored !== 'boolean' && errored) || null;
}

function getEosOnCloseError(stream, readable, readableFinished, writable, writableFinished) {
  const errored = getEosErrored(stream);
  if (errored) return errored;
  if (readable && !readableFinished && isReadableNodeStream(stream, true)) {
    if (!isReadableFinished(stream, false)) return ERR_STREAM_PREMATURE_CLOSE();
  }
  if (writable && !writableFinished) {
    if (!isWritableFinished(stream, false)) return ERR_STREAM_PREMATURE_CLOSE();
  }
  return null;
}

const kEosNodeSynchronousCallback = Symbol('kEosNodeSynchronousCallback');

function eos(stream, options, callback) {
  if (arguments.length === 2) {
    callback = options;
    options = kEmptyObject;
  } else if (options == null) {
    options = kEmptyObject;
  } else {
    validateObject(options, 'options');
  }
  validateFunction(callback, 'callback');
  validateAbortSignal(options.signal, 'options.signal');

  if (isReadableStream(stream) || isWritableStream(stream)) {
    return eosWeb(stream, options, callback);
  }

  if (!isNodeStream(stream)) {
    throw ERR_INVALID_ARG_TYPE('stream', ['ReadableStream', 'WritableStream', 'Stream'], stream);
  }

  const readable = options.readable ?? isReadableNodeStream(stream);
  const writable = options.writable ?? isWritableNodeStream(stream);

  let willEmitClose = (
    willEmitCloseOf(stream) &&
    isReadableNodeStream(stream) === readable &&
    isWritableNodeStream(stream) === writable
  );

  let writableFinished = isWritableFinished(stream, false);
  let readableFinished = isReadableFinished(stream, false);

  const wState = stream._writableState;
  const rState = stream._readableState;

  // undefined: to be determined; null: no error; Error: an error occurred.
  let immediateResult;

  if (isClosed(stream)) {
    immediateResult = getEosOnCloseError(stream, readable, readableFinished, writable, writableFinished);
  } else if ((wState && wState.errorEmitted) || (rState && rState.errorEmitted)) {
    if (!willEmitClose) immediateResult = getEosErrored(stream);
  } else if (
    !readable &&
    (!willEmitClose || isReadable(stream)) &&
    (writableFinished || isWritable(stream) === false) &&
    (wState == null || wState.pendingcb === undefined || wState.pendingcb === 0)
  ) {
    immediateResult = getEosErrored(stream);
  } else if (
    !writable &&
    (!willEmitClose || isWritable(stream)) &&
    (readableFinished || isReadable(stream) === false)
  ) {
    immediateResult = getEosErrored(stream);
  } else if ((rState && stream.req && stream.aborted)) {
    immediateResult = getEosErrored(stream);
  }

  let cleanup = () => {
    callback = nop;
  };

  if (immediateResult !== undefined) {
    if (options.error !== false) {
      stream.on('error', nop);
      cleanup = () => {
        callback = nop;
        stream.removeListener('error', nop);
      };
    }
  } else if (options.signal && options.signal.aborted) {
    immediateResult = abortErrorFromSignal(options.signal);
  }

  if (immediateResult !== undefined && options[kEosNodeSynchronousCallback]) {
    Reflect.apply(callback, stream, immediateResult === null ? [] : [immediateResult]);
    return cleanup;
  }

  callback = bindAsyncFrame(callback);

  if (immediateResult !== undefined) {
    nextTick(() => Reflect.apply(callback, stream, immediateResult === null ? [] : [immediateResult]));
    return cleanup;
  }

  callback = once(callback);

  const onlegacyfinish = () => {
    if (!stream.writable) onfinish();
  };

  const onfinish = () => {
    writableFinished = true;
    // Stream should not be destroyed here. If it is that
    // means that user space is doing something differently and
    // we cannot trust willEmitClose.
    if (stream.destroyed) willEmitClose = false;
    if (willEmitClose && (!stream.readable || readable)) return;
    if (!readable || readableFinished) callback.call(stream);
  };

  const onend = () => {
    readableFinished = true;
    // Stream should not be destroyed here. If it is that
    // means that user space is doing something differently and
    // we cannot trust willEmitClose.
    if (stream.destroyed) willEmitClose = false;
    if (willEmitClose && (!stream.writable || writable)) return;
    if (!writable || writableFinished) callback.call(stream);
  };

  const onerror = (err) => {
    callback.call(stream, err);
  };

  const onclose = () => {
    const error = getEosOnCloseError(stream, readable, readableFinished, writable, writableFinished);
    if (error === null) callback.call(stream);
    else callback.call(stream, error);
  };

  const onrequest = () => {
    stream.req.on('finish', onfinish);
  };

  if (isRequest(stream)) {
    stream.on('complete', onfinish);
    if (!willEmitClose) stream.on('abort', onclose);
    if (stream.req) onrequest();
    else stream.on('request', onrequest);
  } else if (writable && !wState) { // legacy streams
    stream.on('end', onlegacyfinish);
    stream.on('close', onlegacyfinish);
  }

  // Not all streams will emit 'close' after 'aborted'.
  if (!willEmitClose && typeof stream.aborted === 'boolean') stream.on('aborted', onclose);

  stream.on('end', onend);
  stream.on('finish', onfinish);
  if (options.error !== false) stream.on('error', onerror);
  stream.on('close', onclose);

  cleanup = () => {
    callback = nop;
    stream.removeListener('aborted', onclose);
    stream.removeListener('complete', onfinish);
    stream.removeListener('abort', onclose);
    stream.removeListener('request', onrequest);
    if (stream.req) stream.req.removeListener('finish', onfinish);
    stream.removeListener('end', onlegacyfinish);
    stream.removeListener('close', onlegacyfinish);
    stream.removeListener('finish', onfinish);
    stream.removeListener('end', onend);
    stream.removeListener('error', onerror);
    stream.removeListener('close', onclose);
  };

  if (options.signal) {
    const signal = options.signal;
    const abort = () => {
      // Keep it because cleanup removes it.
      const endCallback = callback;
      cleanup();
      endCallback.call(stream, abortErrorFromSignal(signal));
    };
    const disposable = addAbortListener(signal, abort);
    const originalCallback = callback;
    callback = once((...args) => {
      disposable[kDispose]();
      Reflect.apply(originalCallback, stream, args);
    });
  }

  return cleanup;
}

function willEmitCloseOf(stream) {
  return willEmitClose(stream);
}

// Web streams expose no completion signal without locking them. Node's own
// web streams carry a closed promise under kIsClosedPromise; streams whose
// reader or writer this module holds register theirs in webClosed.
const webClosed = new WeakMap();

function trackWebClosed(stream, closedPromise) {
  if (!webClosed.has(stream)) webClosed.set(stream, closedPromise);
}

function eosWeb(stream, options, callback) {
  callback = once(bindAsyncFrame(callback));
  let isAborted = false;
  if (options.signal) {
    const signal = options.signal;
    const abort = () => {
      isAborted = true;
      callback.call(stream, abortErrorFromSignal(signal));
    };
    if (signal.aborted) {
      nextTick(abort);
    } else {
      const disposable = addAbortListener(signal, abort);
      const originalCallback = callback;
      callback = once((...args) => {
        disposable[kDispose]();
        Reflect.apply(originalCallback, stream, args);
      });
    }
  }
  const resolverFn = (...args) => {
    if (!isAborted) nextTick(() => Reflect.apply(callback, stream, args));
  };
  const native = stream[kIsClosedPromise];
  const closed = native != null ? native.promise : webClosed.get(stream);
  if (closed != null) closed.then(() => resolverFn(), resolverFn);
  return nop;
}

function finishedPromise(stream, opts) {
  let autoCleanup = false;
  if (opts === null) opts = kEmptyObject;
  if (opts != null && opts.cleanup) {
    validateBoolean(opts.cleanup, 'cleanup');
    autoCleanup = opts.cleanup;
  }
  return new Promise((resolve, reject) => {
    const cleanup = eos(stream, opts, (err) => {
      if (autoCleanup) cleanup();
      if (err) reject(err);
      else resolve();
    });
  });
}

// ---------------------------------------------------------------------------
// internal/streams/add-abort-signal

function addAbortSignal(signal, stream) {
  if (signal === null || typeof signal !== 'object' || !('aborted' in signal)) {
    throw ERR_INVALID_ARG_TYPE('signal', 'AbortSignal', signal);
  }
  if (!isNodeStream(stream) && !isWebStream(stream)) {
    throw ERR_INVALID_ARG_TYPE('stream', ['ReadableStream', 'WritableStream', 'Stream'], stream);
  }
  return addAbortSignalNoValidate(signal, stream);
}

function addAbortSignalNoValidate(signal, stream) {
  if (typeof signal !== 'object' || !('aborted' in signal)) return stream;
  const onAbort = isNodeStream(stream) ?
    () => {
      stream.destroy(abortErrorFromSignal(signal));
    } :
    () => {
      errorWebStream(stream, abortErrorFromSignal(signal));
    };
  if (signal.aborted) {
    onAbort();
  } else {
    const disposable = addAbortListener(signal, onAbort);
    eos(stream, disposable[kDispose]);
  }
  return stream;
}

// Error a web stream from outside: Node reaches into the controller; without
// that hook, cancel (readable side) or abort (writable side) it.
function errorWebStream(stream, error) {
  const errorFn = stream[kControllerErrorFunction];
  if (typeof errorFn === 'function') {
    errorFn(error);
    return;
  }
  const swallow = () => {};
  if (isTransformStream(stream)) {
    if (!stream.readable.locked) stream.readable.cancel(error).then(swallow, swallow);
    if (!stream.writable.locked) stream.writable.abort(error).then(swallow, swallow);
  } else if (isReadableStream(stream)) {
    if (!stream.locked) stream.cancel(error).then(swallow, swallow);
  } else if (isWritableStream(stream)) {
    if (!stream.locked) stream.abort(error).then(swallow, swallow);
  }
}

// ---------------------------------------------------------------------------
// internal/streams/compose

function composeImpl(...streams) {
  if (streams.length === 0) throw ERR_MISSING_ARGS('streams');

  if (streams.length === 1) return Duplex.from(streams[0]);

  const orgStreams = streams.slice();

  if (typeof streams[0] === 'function') streams[0] = Duplex.from(streams[0]);

  if (typeof streams[streams.length - 1] === 'function') {
    const idx = streams.length - 1;
    streams[idx] = Duplex.from(streams[idx]);
  }

  for (let n = 0; n < streams.length; ++n) {
    if (!isNodeStream(streams[n]) && !isWebStream(streams[n])) {
      // TODO(ronag): Add checks for non streams.
      continue;
    }
    if (
      n < streams.length - 1 &&
      !(isReadable(streams[n]) || isReadableStream(streams[n]) || isTransformStream(streams[n]))
    ) {
      throw ERR_INVALID_ARG_VALUE('streams[' + n + ']', orgStreams[n], 'must be readable');
    }
    if (n > 0 && !(isWritable(streams[n]) || isWritableStream(streams[n]) || isTransformStream(streams[n]))) {
      throw ERR_INVALID_ARG_VALUE('streams[' + n + ']', orgStreams[n], 'must be writable');
    }
  }

  let ondrain;
  let onfinish;
  let onclose;
  let d;

  function onfinished(err) {
    const cb = onclose;
    onclose = null;

    if (cb) cb(err);
    else if (err) d.destroy(err);
    else if (!readable && !writable) d.destroy();
  }

  const head = streams[0];
  const tail = pipeline(streams, onfinished);

  const writable = !!(isWritable(head) || isWritableStream(head) || isTransformStream(head));
  const readable = !!(isReadable(tail) || isReadableStream(tail) || isTransformStream(tail));

  // TODO(ronag): Avoid double buffering.
  // Implement Writable/Readable/Duplex traits.
  // See, https://github.com/nodejs/node/pull/33515.
  d = new Duplex({
    // TODO (ronag): highWaterMark?
    writableObjectMode: !!(head && head.writableObjectMode),
    readableObjectMode: !!(tail && tail.readableObjectMode),
    writable,
    readable,
  });

  // Take the tail's reader first so its completion is observable below.
  let tailReader = null;
  if (readable && !isNodeStream(tail) && isWebStream(tail)) {
    const readableSide = isTransformStream(tail) ? tail.readable : tail;
    tailReader = readableSide.getReader();
    trackWebClosed(readableSide, tailReader.closed);
  }

  if (writable) {
    if (isNodeStream(head)) {
      d._write = function (chunk, encoding, callback) {
        if (head.write(chunk, encoding)) callback();
        else ondrain = callback;
      };

      d._final = function (callback) {
        head.end();
        onfinish = callback;
      };

      head.on('drain', function () {
        if (ondrain) {
          const cb = ondrain;
          ondrain = null;
          cb();
        }
      });
    } else if (isWebStream(head)) {
      const writableSide = isTransformStream(head) ? head.writable : head;
      const writer = writableSide.getWriter();

      d._write = async function (chunk, encoding, callback) {
        try {
          await writer.ready;
          writer.write(chunk).catch(() => {});
          callback();
        } catch (err) {
          callback(err);
        }
      };

      d._final = async function (callback) {
        try {
          await writer.ready;
          writer.close().catch(() => {});
          onfinish = callback;
        } catch (err) {
          callback(err);
        }
      };
    }

    const toRead = isTransformStream(tail) ? tail.readable : tail;

    eos(toRead, () => {
      if (onfinish) {
        const cb = onfinish;
        onfinish = null;
        cb();
      }
    });
  }

  if (readable) {
    if (isNodeStream(tail)) {
      d._read = function () {
        tail.resume();
      };

      tail.on('data', function (chunk) {
        if (!d.push(chunk)) tail.pause();
      });

      tail.on('end', function () {
        d.push(null);
      });
    } else if (tailReader !== null) {
      const reader = tailReader;
      d._read = async function () {
        while (true) {
          try {
            const { value, done } = await reader.read();

            if (done) {
              d.push(null);
              return;
            }

            if (!d.push(value)) return;
          } catch {
            return;
          }
        }
      };
    }
  }

  d._destroy = function (err, callback) {
    if (!err && onclose !== null) err = new AbortError();

    ondrain = null;
    onfinish = null;

    if (isNodeStream(tail)) destroyer(tail, err);

    if (onclose === null) callback(err);
    else onclose = callback;
  };

  return d;
}

// ---------------------------------------------------------------------------
// internal/streams/duplexify

const BlobCtor = typeof Blob === 'function' ? Blob : null;
function isBlob(value) {
  return BlobCtor !== null && value instanceof BlobCtor;
}

class Duplexify extends Duplex {
  constructor(options) {
    super(options);

    // https://github.com/nodejs/node/pull/34385

    if (options && options.readable === false) {
      this._readableState.readable = false;
      this._readableState.ended = true;
      this._readableState.endEmitted = true;
    }

    if (options && options.writable === false) {
      this._writableState.writable = false;
      this._writableState.ending = true;
      this._writableState.ended = true;
      this._writableState.finished = true;
    }
  }
}

function duplexify(body, name) {
  if (isDuplexNodeStream(body)) return body;

  if (isReadableNodeStream(body)) return _duplexify({ __proto__: null, readable: body });

  if (isWritableNodeStream(body)) return _duplexify({ __proto__: null, writable: body });

  if (isNodeStream(body)) return _duplexify({ __proto__: null, writable: false, readable: false });

  if (isReadableStream(body)) return _duplexify({ __proto__: null, readable: Readable.fromWeb(body) });

  if (isWritableStream(body)) return _duplexify({ __proto__: null, writable: Writable.fromWeb(body) });

  if (typeof body === 'function') {
    const { value, write, final, destroy } = fromAsyncGen(body);

    // Body might be a constructor function instead of an async generator function.
    if (isDuplexNodeStream(value)) return value;

    if (isIterable(value)) {
      return from(Duplexify, value, {
        // TODO (ronag): highWaterMark?
        objectMode: true,
        write,
        final,
        destroy,
      });
    }

    const then = value != null ? value.then : undefined;
    if (typeof then === 'function') {
      let d;
      let finalized = false;

      const promise = then.call(
        value,
        (val) => {
          if (val != null) throw ERR_INVALID_RETURN_VALUE('nully', 'body', val);
          if (!finalized) destroyer(d);
        },
        (err) => {
          destroyer(d, err);
        },
      );

      return d = new Duplexify({
        // TODO (ronag): highWaterMark?
        objectMode: true,
        readable: false,
        write,
        final(cb) {
          finalized = true;
          final(async () => {
            try {
              await promise;
              nextTick(cb, null);
            } catch (err) {
              nextTick(cb, err);
            }
          });
        },
        destroy,
      });
    }

    throw ERR_INVALID_RETURN_VALUE('Iterable, AsyncIterable or AsyncFunction', name, value);
  }

  if (isBlob(body)) return duplexify(body.arrayBuffer());

  if (isIterable(body)) {
    return from(Duplexify, body, {
      // TODO (ronag): highWaterMark?
      objectMode: true,
      writable: false,
    });
  }

  if (body != null && isReadableStream(body.readable) && isWritableStream(body.writable)) {
    return Duplexify.fromWeb(body);
  }

  if (body != null && (typeof body.writable === 'object' || typeof body.readable === 'object')) {
    const readable = body.readable ?
      (isReadableNodeStream(body.readable) ? body.readable : duplexify(body.readable)) :
      undefined;

    const writable = body.writable ?
      (isWritableNodeStream(body.writable) ? body.writable : duplexify(body.writable)) :
      undefined;

    return _duplexify({ __proto__: null, readable, writable });
  }

  const then = body != null ? body.then : undefined;
  if (typeof then === 'function') {
    let d;

    then.call(
      body,
      (val) => {
        if (val != null) d.push(val);
        d.push(null);
      },
      (err) => {
        destroyer(d, err);
      },
    );

    return d = new Duplexify({
      objectMode: true,
      writable: false,
      read() {},
    });
  }

  throw ERR_INVALID_ARG_TYPE(
    name,
    ['Blob', 'ReadableStream', 'WritableStream', 'Stream', 'Iterable',
      'AsyncIterable', 'Function', '{ readable, writable } pair', 'Promise'],
    body);
}

function fromAsyncGen(fn) {
  let { promise, resolve } = createDeferredPromise();
  const ac = new AbortController();
  const signal = ac.signal;
  const value = fn(async function* () {
    while (true) {
      const _promise = promise;
      promise = null;
      const { chunk, done, cb } = await _promise;
      nextTick(cb);
      if (done) return;
      if (signal.aborted) throw abortErrorFromSignal(signal);
      ({ promise, resolve } = createDeferredPromise());
      yield chunk;
    }
  }(), { signal });

  return {
    value,
    write(chunk, encoding, cb) {
      const _resolve = resolve;
      resolve = null;
      _resolve({ __proto__: null, chunk, done: false, cb });
    },
    final(cb) {
      const _resolve = resolve;
      resolve = null;
      _resolve({ __proto__: null, done: true, cb });
    },
    destroy(err, cb) {
      ac.abort(err);
      if (resolve !== null) {
        const _resolve = resolve;
        resolve = null;
        _resolve({ __proto__: null, done: true, cb() {} });
      }
      cb(err);
    },
  };
}

function _duplexify(pair) {
  const r = pair.readable && typeof pair.readable.read !== 'function' ?
    Readable.wrap(pair.readable) : pair.readable;
  const w = pair.writable;

  let readable = !!isReadable(r);
  let writable = !!isWritable(w);

  let ondrain;
  let onfinish;
  let onreadable;
  let onclose;
  let d;

  function onfinished(err) {
    const cb = onclose;
    onclose = null;

    if (cb) cb(err);
    else if (err) d.destroy(err);
  }

  // TODO(ronag): Avoid double buffering.
  // Implement Writable/Readable/Duplex traits.
  // See, https://github.com/nodejs/node/pull/33515.
  d = new Duplexify({
    // TODO (ronag): highWaterMark?
    readableObjectMode: !!(r && r.readableObjectMode),
    writableObjectMode: !!(w && w.writableObjectMode),
    readable,
    writable,
  });

  if (writable) {
    eos(w, (err) => {
      writable = false;
      if (err) destroyer(r, err);
      onfinished(err);
    });

    d._write = function (chunk, encoding, callback) {
      if (w.write(chunk, encoding)) callback();
      else ondrain = callback;
    };

    d._final = function (callback) {
      w.end();
      onfinish = callback;
    };

    w.on('drain', function () {
      if (ondrain) {
        const cb = ondrain;
        ondrain = null;
        cb();
      }
    });

    w.on('finish', function () {
      if (onfinish) {
        const cb = onfinish;
        onfinish = null;
        cb();
      }
    });
  }

  if (readable) {
    eos(r, (err) => {
      readable = false;
      if (err) destroyer(w, err);
      onfinished(err);
    });

    r.on('readable', function () {
      if (onreadable) {
        const cb = onreadable;
        onreadable = null;
        cb();
      }
    });

    r.on('end', function () {
      d.push(null);
    });

    d._read = function () {
      while (true) {
        const buf = r.read();

        if (buf === null) {
          onreadable = d._read;
          return;
        }

        if (!d.push(buf)) return;
      }
    };
  }

  d._destroy = function (err, callback) {
    if (!err && onclose !== null) err = new AbortError();

    onreadable = null;
    ondrain = null;
    onfinish = null;

    if (onclose === null) {
      callback(err);
    } else {
      onclose = callback;
      destroyer(w, err);
      destroyer(r, err);
    }
  };

  return d;
}

// ---------------------------------------------------------------------------
// internal/streams/pipeline

const ERR_STREAM_UNABLE_TO_PIPE = () =>
  E_(Error, 'ERR_STREAM_UNABLE_TO_PIPE', 'Cannot pipe to a closed or destroyed stream');

function pipelineDestroyer(stream, reading, writing) {
  let finished = false;
  stream.on('close', () => {
    finished = true;
  });

  const cleanup = eos(stream, { readable: reading, writable: writing }, (err) => {
    finished = !err;
  });

  return {
    destroy: (err) => {
      if (finished) return;
      finished = true;
      destroyer(stream, err || ERR_STREAM_DESTROYED('pipe'));
    },
    cleanup,
  };
}

function popCallback(streams) {
  // Streams should never be an empty array. It should always contain at least
  // a single stream. Therefore optimize for the average case instead of
  // checking for length === 0 as well.
  validateFunction(streams[streams.length - 1], 'streams[stream.length - 1]');
  return streams.pop();
}

function makeAsyncIterable(val) {
  if (isIterable(val)) return val;
  if (isReadableStream(val)) return webReadableToAsyncIterable(val);
  if (isReadableNodeStream(val)) {
    // Legacy streams are not Iterable.
    return fromReadable(val);
  }
  throw ERR_INVALID_ARG_TYPE('val', ['Readable', 'Iterable', 'AsyncIterable'], val);
}

async function* fromReadable(val) {
  yield* Readable.prototype[SymbolAsyncIterator].call(val);
}

// A WHATWG ReadableStream as an async iterable. Uses the stream's own
// async iterator when present, else a reader (released on early exit).
function webReadableToAsyncIterable(stream) {
  if (typeof stream[SymbolAsyncIterator] === 'function') return stream;
  return readerIterable(stream);
}

async function* readerIterable(stream) {
  const reader = stream.getReader();
  trackWebClosed(stream, reader.closed);
  let done = false;
  try {
    while (true) {
      const result = await reader.read();
      if (result.done) {
        done = true;
        return;
      }
      yield result.value;
    }
  } finally {
    if (!done) {
      const swallow = () => {};
      reader.cancel().then(swallow, swallow);
    }
    reader.releaseLock();
  }
}

async function pumpWebToNode(stream, writable, finish, { end }) {
  const ReadableStreamProto = webCtor('ReadableStream').prototype;
  if (stream.getReader !== ReadableStreamProto.getReader ||
      stream[SymbolAsyncIterator] !== ReadableStreamProto[SymbolAsyncIterator]) {
    return pumpToNode(webReadableToAsyncIterable(stream), writable, finish, { end });
  }
  let error;
  let onresolve = null;

  const resume = (err) => {
    if (err) error = err;
    if (onresolve) {
      const callback = onresolve;
      onresolve = null;
      callback();
    }
  };

  const wait = () => new Promise((resolve, reject) => {
    if (error) {
      reject(error);
    } else {
      onresolve = () => {
        if (error) reject(error);
        else resolve();
      };
    }
  });

  writable.on('drain', resume);
  const cleanup = eos(writable, { readable: false }, resume);
  let reader = null;
  let done = false;

  try {
    reader = stream.getReader();
    trackWebClosed(stream, reader.closed);
    if (writable.writableNeedDrain) await wait();

    while (true) {
      const result = await reader.read();
      if (result.done) {
        done = true;
        break;
      }
      if (!writable.write(result.value)) await wait();
    }

    if (end) {
      writable.end();
      await wait();
    }

    finish();
  } catch (err) {
    finish(error !== err ? aggregateTwoErrors(error, err) : err);
  } finally {
    if (reader !== null) {
      if (!done) attachPromiseReactions(reader.cancel(), nop, nop);
      reader.releaseLock();
    }
    cleanup();
    writable.off('drain', resume);
  }
}

async function pumpToNode(iterable, writable, finish, { end }) {
  let error;
  let onresolve = null;

  const resume = (err) => {
    if (err) error = err;

    if (onresolve) {
      const callback = onresolve;
      onresolve = null;
      callback();
    }
  };

  const wait = () => new Promise((resolve, reject) => {
    if (error) {
      reject(error);
    } else {
      onresolve = () => {
        if (error) reject(error);
        else resolve();
      };
    }
  });

  writable.on('drain', resume);
  const cleanup = eos(writable, { readable: false }, resume);

  try {
    if (writable.writableNeedDrain) await wait();

    for await (const chunk of iterable) {
      if (!writable.write(chunk)) await wait();
    }

    if (end) {
      writable.end();
      await wait();
    }

    finish();
  } catch (err) {
    finish(error !== err ? aggregateTwoErrors(error, err) : err);
  } finally {
    cleanup();
    writable.off('drain', resume);
  }
}

async function pumpToWeb(readable, writable, finish, { end }) {
  if (isTransformStream(writable)) writable = writable.writable;
  // https://streams.spec.whatwg.org/#example-manual-write-with-backpressure
  const writer = writable.getWriter();
  trackWebClosed(writable, writer.closed);
  try {
    for await (const chunk of readable) {
      await writer.ready;
      writer.write(chunk).catch(() => {});
    }

    await writer.ready;

    if (end) await writer.close();

    finish();
  } catch (err) {
    try {
      await writer.abort(err);
      finish(err);
    } catch (err) {
      finish(err);
    }
  }
}

function isPipelineOptions(value) {
  return value !== null && typeof value === 'object' && !ArrayIsArray(value) &&
    !isNodeStream(value) && !isIterable(value) && !isWebStream(value) &&
    typeof value.then !== 'function' && ('signal' in value || 'end' in value);
}

function pipeline(...streams) {
  const callback = once(popCallback(streams));
  // Extension: an options object ({ signal, end }) may precede the callback.
  let opts;
  if (streams.length > 0 && isPipelineOptions(streams[streams.length - 1])) opts = streams.pop();
  return pipelineImpl(streams, callback, opts);
}

function pipelineImpl(streams, callback, opts) {
  if (streams.length === 1 && ArrayIsArray(streams[0])) streams = streams[0];

  if (streams.length < 2) throw ERR_MISSING_ARGS('streams');

  const ac = new AbortController();
  const signal = ac.signal;
  const outerSignal = opts != null ? opts.signal : undefined;

  // Need to cleanup event listeners if last stream is readable
  // https://github.com/nodejs/node/issues/35452
  const lastStreamCleanup = [];

  validateAbortSignal(outerSignal, 'options.signal');

  function abort() {
    finishImpl(new AbortError(undefined, { cause: outerSignal != null ? outerSignal.reason : undefined }));
  }

  let disposable;
  if (outerSignal) disposable = addAbortListener(outerSignal, abort);

  let error;
  let value;
  const destroys = [];

  let finishCount = 0;

  function finish(err) {
    finishImpl(err, --finishCount === 0);
  }

  function finishOnlyHandleError(err) {
    finishImpl(err, false);
  }

  function finishImpl(err, final) {
    if (err && (!error || error.code === 'ERR_STREAM_PREMATURE_CLOSE' || error.name === 'AbortError')) {
      error = err;
    }

    if (!error && !final) return;

    while (destroys.length) destroys.shift()(error);

    if (disposable !== undefined) disposable[kDispose]();
    ac.abort();

    if (final) {
      if (!error) lastStreamCleanup.forEach((fn) => fn());
      nextTick(callback, error, value);
    }
  }

  let ret;
  for (let i = 0; i < streams.length; i++) {
    const stream = streams[i];
    const reading = i < streams.length - 1;
    const writing = i > 0;
    const next = i + 1 < streams.length ? streams[i + 1] : null;
    const end = reading || opts == null || opts.end !== false;
    const isLastStream = i === streams.length - 1;

    if (isNodeStream(stream)) {
      if (next != null && (next.closed || next.destroyed)) {
        throw ERR_STREAM_UNABLE_TO_PIPE();
      }

      if (end) {
        const { destroy, cleanup } = pipelineDestroyer(stream, reading, writing);
        destroys.push(destroy);

        if (isReadable(stream) && isLastStream) lastStreamCleanup.push(cleanup);
      }

      // Catch stream errors that occur after pipe/pump has completed.
      function onError(err) {
        if (err && err.name !== 'AbortError' && err.code !== 'ERR_STREAM_PREMATURE_CLOSE') {
          finishOnlyHandleError(err);
        }
      }
      stream.on('error', onError);
      if (isReadable(stream) && isLastStream) {
        lastStreamCleanup.push(() => {
          stream.removeListener('error', onError);
        });
      }
    }

    if (i === 0) {
      if (typeof stream === 'function') {
        ret = stream({ signal });
        if (!isIterable(ret)) {
          throw ERR_INVALID_RETURN_VALUE('Iterable, AsyncIterable or Stream', 'source', ret);
        }
      } else if (isIterable(stream) || isReadableNodeStream(stream) || isTransformStream(stream) ||
                 isReadableStream(stream)) {
        ret = stream;
      } else {
        ret = Duplex.from(stream);
      }
    } else if (typeof stream === 'function') {
      if (isTransformStream(ret)) {
        ret = makeAsyncIterable(ret && ret.readable);
      } else {
        ret = makeAsyncIterable(ret);
      }
      ret = stream(ret, { signal });

      if (reading) {
        if (!isIterable(ret, true)) {
          throw ERR_INVALID_RETURN_VALUE('AsyncIterable', 'transform[' + (i - 1) + ']', ret);
        }
      } else {
        // If the last argument to pipeline is not a stream
        // we must create a proxy stream so that pipeline(...)
        // always returns a stream which can be further
        // composed through `.pipe(stream)`.

        const pt = new PassThrough({ objectMode: true });

        // Handle Promises/A+ spec, `then` could be a getter that throws on
        // second use.
        const then = ret != null ? ret.then : undefined;
        if (typeof then === 'function') {
          finishCount++;
          then.call(ret,
            (val) => {
              value = val;
              if (val != null) pt.write(val);
              if (end) pt.end();
              nextTick(finish);
            }, (err) => {
              pt.destroy(err);
              nextTick(finish, err);
            },
          );
        } else if (isIterable(ret, true)) {
          finishCount++;
          pumpToNode(ret, pt, finish, { end });
        } else if (isReadableStream(ret) || isTransformStream(ret)) {
          const toRead = ret.readable || ret;
          finishCount++;
          pumpWebToNode(toRead, pt, finish, { end });
        } else {
          throw ERR_INVALID_RETURN_VALUE('AsyncIterable or Promise', 'destination', ret);
        }

        ret = pt;

        const { destroy, cleanup } = pipelineDestroyer(ret, false, true);
        destroys.push(destroy);
        if (isLastStream) lastStreamCleanup.push(cleanup);
      }
    } else if (isNodeStream(stream)) {
      if (isReadableNodeStream(ret)) {
        finishCount += 2;
        const cleanup = pipe(ret, stream, finish, finishOnlyHandleError, { end });
        if (isReadable(stream) && isLastStream) lastStreamCleanup.push(cleanup);
      } else if (isTransformStream(ret) || isReadableStream(ret)) {
        const toRead = ret.readable || ret;
        finishCount++;
        pumpWebToNode(toRead, stream, finish, { end });
      } else if (isIterable(ret)) {
        finishCount++;
        pumpToNode(ret, stream, finish, { end });
      } else {
        throw ERR_INVALID_ARG_TYPE(
          'val', ['Readable', 'Iterable', 'AsyncIterable', 'ReadableStream', 'TransformStream'], ret);
      }
      ret = stream;
    } else if (isWebStream(stream)) {
      if (isReadableNodeStream(ret)) {
        finishCount++;
        pumpToWeb(makeAsyncIterable(ret), stream, finish, { end });
      } else if (isReadableStream(ret)) {
        finishCount++;
        pumpToWeb(webReadableToAsyncIterable(ret), stream, finish, { end });
      } else if (isTransformStream(ret)) {
        finishCount++;
        pumpToWeb(webReadableToAsyncIterable(ret.readable), stream, finish, { end });
      } else if (isIterable(ret)) {
        finishCount++;
        pumpToWeb(ret, stream, finish, { end });
      } else {
        throw ERR_INVALID_ARG_TYPE(
          'val', ['Readable', 'Iterable', 'AsyncIterable', 'ReadableStream', 'TransformStream'], ret);
      }
      ret = stream;
    } else {
      ret = Duplex.from(stream);
    }
  }

  if ((signal && signal.aborted) || (outerSignal && outerSignal.aborted)) nextTick(abort);

  return ret;
}

function pipe(src, dst, finish, finishOnlyHandleError, { end }) {
  let ended = false;
  dst.on('close', () => {
    if (!ended) {
      // Finish if the destination closes before the source has completed.
      finishOnlyHandleError(ERR_STREAM_PREMATURE_CLOSE());
    }
  });

  src.pipe(dst, { end: false }); // If end is true we already will have a listener to end dst.

  if (end) {
    // Compat. Before node v10.12.0 stdio used to throw an error so
    // pipe() did/does not end() stdio destinations.
    // Now they allow it but "secretly" don't close the underlying fd.

    function endFn() {
      ended = true;
      dst.end();
    }

    if (isReadableFinished(src)) { // End the destination if the source has already ended.
      nextTick(endFn);
    } else {
      src.once('end', endFn);
    }
  } else {
    finish();
  }

  eos(src, { readable: true, writable: false }, (err) => {
    const rState = src._readableState;
    if (
      err &&
      err.code === 'ERR_STREAM_PREMATURE_CLOSE' &&
      (rState && rState.ended && !rState.errored && !rState.errorEmitted)
    ) {
      // Some readable streams will emit 'close' before 'end'. However, since
      // this is on the readable side 'end' should still be emitted if the
      // stream has been ended and no error emitted. This should be allowed in
      // favor of backwards compatibility. Since the stream is piped to a
      // destination this should not result in any observable difference.
      // We don't need to check if this is a writable premature close since
      // eos will only fail with premature close on the reading side for
      // duplex streams.
      src
        .once('end', finish)
        .once('error', finish);
    } else {
      finish(err);
    }
  });
  return eos(dst, { readable: false, writable: true }, finish);
}

function pipelinePromise(...streams) {
  return new Promise((resolve, reject) => {
    let signal;
    let end;
    const lastArg = streams[streams.length - 1];
    if (lastArg && typeof lastArg === 'object' &&
        !isNodeStream(lastArg) && !isIterable(lastArg) && !isWebStream(lastArg)) {
      const options = streams.pop();
      signal = options.signal;
      end = options.end;
    }

    pipelineImpl(streams, (err, value) => {
      if (err) reject(err);
      else resolve(value);
    }, { signal, end });
  });
}

// ---------------------------------------------------------------------------
// internal/streams/operators

const kEmpty = Symbol('kEmpty');
const kEof = Symbol('kEof');

// AbortSignal.any([signal]) without depending on it: an internal signal that
// follows the caller's.
function followSignal(outer) {
  const ac = new AbortController();
  if (outer == null) return { signal: ac.signal, dispose: nop };
  if (outer.aborted) {
    ac.abort(outer.reason);
    return { signal: ac.signal, dispose: nop };
  }
  const onAbort = () => ac.abort(outer.reason);
  outer.addEventListener('abort', onAbort, { once: true });
  return { signal: ac.signal, dispose: () => outer.removeEventListener('abort', onAbort) };
}

function map(fn, options) {
  validateFunction(fn, 'fn');
  if (options != null) validateObject(options, 'options');
  if (options != null && options.signal != null) validateAbortSignal(options.signal, 'options.signal');

  let concurrency = 1;
  if (options != null && options.concurrency != null) concurrency = MathFloor(options.concurrency);

  let highWaterMark = concurrency - 1;
  if (options != null && options.highWaterMark != null) highWaterMark = MathFloor(options.highWaterMark);

  validateInteger(concurrency, 'options.concurrency', 1);
  validateInteger(highWaterMark, 'options.highWaterMark', 0);

  highWaterMark += concurrency;

  return async function* map() {
    const followed = followSignal(options != null ? options.signal : undefined);
    const signal = followed.signal;
    const stream = this;
    const queue = [];
    const signalOpt = { signal };

    let next;
    let resume;
    let done = false;
    let cnt = 0;

    function onCatch() {
      done = true;
      afterItemProcessed();
    }

    function afterItemProcessed() {
      cnt -= 1;
      maybeResume();
    }

    function maybeResume() {
      if (resume && !done && cnt < concurrency && queue.length < highWaterMark) {
        resume();
        resume = null;
      }
    }

    async function pump() {
      try {
        for await (let val of stream) {
          if (done) return;

          if (signal.aborted) throw new AbortError();

          try {
            val = fn(val, signalOpt);

            if (val === kEmpty) continue;

            val = PromiseResolve(val);
          } catch (err) {
            val = PromiseReject(err);
          }

          cnt += 1;

          val.then(afterItemProcessed, onCatch);

          queue.push(val);
          if (next) {
            next();
            next = null;
          }

          if (!done && (queue.length >= highWaterMark || cnt >= concurrency)) {
            await new Promise((resolve) => {
              resume = resolve;
            });
          }
        }
        queue.push(kEof);
      } catch (err) {
        const val = PromiseReject(err);
        val.then(afterItemProcessed, onCatch);
        queue.push(val);
      } finally {
        done = true;
        if (next) {
          next();
          next = null;
        }
      }
    }

    pump();

    try {
      while (true) {
        while (queue.length > 0) {
          const val = await queue[0];

          if (val === kEof) return;

          if (signal.aborted) throw new AbortError();

          if (val !== kEmpty) yield val;

          queue.shift();
          maybeResume();
        }

        await new Promise((resolve) => {
          next = resolve;
        });
      }
    } finally {
      done = true;
      if (resume) {
        resume();
        resume = null;
      }
      followed.dispose();
    }
  }.call(this);
}

async function some(fn, options = undefined) {
  // eslint-disable-next-line no-unused-vars
  for await (const unused of filter.call(this, fn, options)) {
    return true;
  }
  return false;
}

async function every(fn, options = undefined) {
  validateFunction(fn, 'fn');
  // https://en.wikipedia.org/wiki/De_Morgan%27s_laws
  return !(await some.call(this, async (...args) => {
    return !(await fn(...args));
  }, options));
}

async function find(fn, options) {
  for await (const result of filter.call(this, fn, options)) {
    return result;
  }
  return undefined;
}

async function forEach(fn, options) {
  validateFunction(fn, 'fn');
  async function forEachFn(value, options) {
    await fn(value, options);
    return kEmpty;
  }
  // eslint-disable-next-line no-unused-vars
  for await (const unused of map.call(this, forEachFn, options));
}

function filter(fn, options) {
  validateFunction(fn, 'fn');
  async function filterFn(value, options) {
    if (await fn(value, options)) return value;
    return kEmpty;
  }
  return map.call(this, filterFn, options);
}

function reduceEmptyError() {
  const err = ERR_MISSING_ARGS('reduce');
  err.message = 'Reduce of an empty stream requires an initial value';
  return err;
}

async function reduce(reducer, initialValue, options) {
  validateFunction(reducer, 'reducer');
  if (options != null) validateObject(options, 'options');
  if (options != null && options.signal != null) validateAbortSignal(options.signal, 'options.signal');

  let hasInitialValue = arguments.length > 1;
  if (options != null && options.signal && options.signal.aborted) {
    const err = abortErrorFromSignal(options.signal);
    this.once('error', () => {}); // The error is already propagated
    await finishedPromise(this.destroy(err));
    throw err;
  }
  const ac = new AbortController();
  const signal = ac.signal;
  let removeOuter = nop;
  if (options != null && options.signal) {
    const outer = options.signal;
    const onAbort = () => ac.abort();
    outer.addEventListener('abort', onAbort, { once: true });
    removeOuter = () => outer.removeEventListener('abort', onAbort);
  }
  let gotAnyItemFromStream = false;
  try {
    for await (const value of this) {
      gotAnyItemFromStream = true;
      if (options != null && options.signal && options.signal.aborted) throw new AbortError();
      if (!hasInitialValue) {
        initialValue = value;
        hasInitialValue = true;
      } else {
        initialValue = await reducer(initialValue, value, { signal });
      }
    }
    if (!gotAnyItemFromStream && !hasInitialValue) throw reduceEmptyError();
  } finally {
    ac.abort();
    removeOuter();
  }
  return initialValue;
}

async function toArray(options) {
  if (options != null) validateObject(options, 'options');
  if (options != null && options.signal != null) validateAbortSignal(options.signal, 'options.signal');

  const result = [];
  for await (const val of this) {
    if (options != null && options.signal && options.signal.aborted) {
      throw abortErrorFromSignal(options.signal);
    }
    result.push(val);
  }
  return result;
}

function flatMap(fn, options) {
  const values = map.call(this, fn, options);
  return async function* flatMap() {
    for await (const val of values) {
      yield* val;
    }
  }.call(this);
}

function toIntegerOrInfinity(number) {
  // We coerce here to align with the spec
  // https://github.com/tc39/proposal-iterator-helpers/issues/169
  number = Number(number);
  if (NumberIsNaN(number)) return 0;
  if (number < 0) throw ERR_OUT_OF_RANGE('number', '>= 0', number);
  return number;
}

function drop(number, options = undefined) {
  if (options != null) validateObject(options, 'options');
  if (options != null && options.signal != null) validateAbortSignal(options.signal, 'options.signal');

  number = toIntegerOrInfinity(number);
  return async function* drop() {
    if (options != null && options.signal && options.signal.aborted) throw new AbortError();
    for await (const val of this) {
      if (options != null && options.signal && options.signal.aborted) throw new AbortError();
      if (number-- <= 0) yield val;
    }
  }.call(this);
}

function take(number, options = undefined) {
  if (options != null) validateObject(options, 'options');
  if (options != null && options.signal != null) validateAbortSignal(options.signal, 'options.signal');

  number = toIntegerOrInfinity(number);
  return async function* take() {
    if (options != null && options.signal && options.signal.aborted) throw new AbortError();
    for await (const val of this) {
      if (options != null && options.signal && options.signal.aborted) throw new AbortError();
      if (number-- > 0) yield val;

      // Don't get another item from iterator in case we reached the end
      if (number <= 0) return;
    }
  }.call(this);
}

const streamReturningOperators = { drop, filter, flatMap, map, take };
const promiseReturningOperators = { every, forEach, reduce, toArray, some, find };

function installOperator(key, op, wrapStream) {
  const fn = wrapStream ?
    function (...args) {
      if (new.target) throw ERR_ILLEGAL_CONSTRUCTOR();
      return Readable.from(Reflect.apply(op, this, args));
    } :
    function (...args) {
      if (new.target) throw ERR_ILLEGAL_CONSTRUCTOR();
      return Reflect.apply(op, this, args);
    };
  ObjectDefineProperty(fn, 'name', { __proto__: null, value: op.name, configurable: true });
  ObjectDefineProperty(fn, 'length', { __proto__: null, value: op.length, configurable: true });
  ObjectDefineProperty(Readable.prototype, key, {
    __proto__: null,
    value: fn,
    enumerable: false,
    configurable: true,
    writable: true,
  });
}

for (const key of ObjectKeys(streamReturningOperators)) {
  installOperator(key, streamReturningOperators[key], true);
}
for (const key of ObjectKeys(promiseReturningOperators)) {
  installOperator(key, promiseReturningOperators[key], false);
}

// ---------------------------------------------------------------------------
// internal/webstreams/adapters

function webCtor(name) {
  const ctor = globalThis[name];
  if (typeof ctor !== 'function') {
    throw makeNodeError(Error, 'ERR_METHOD_NOT_IMPLEMENTED', 'The ' + name + ' method is not implemented');
  }
  return ctor;
}

const ZLIB_FAILURES = new Set([
  'Z_NEED_DICT', 'Z_ERRNO', 'Z_STREAM_ERROR', 'Z_DATA_ERROR', 'Z_MEM_ERROR', 'Z_BUF_ERROR',
  'Z_VERSION_ERROR',
]);

function handleKnownInternalErrors(cause) {
  const causeCode = cause == null ? undefined : cause.code;
  if (causeCode === 'ERR_STREAM_PREMATURE_CLOSE') return new AbortError(undefined, { cause });
  if (ZLIB_FAILURES.has(causeCode) ||
      (typeof causeCode === 'string' &&
       (causeCode.startsWith('ERR__ERROR_') || causeCode.startsWith('BROTLI_DECODER_ERROR_')))) {
    const error = new TypeError(undefined, { cause });
    ObjectDefineProperty(error, 'code', { __proto__: null, value: causeCode, writable: true, enumerable: true, configurable: true });
    return error;
  }
  return cause;
}

const kErrorSentinelAttached = Symbol('kErrorSentinelAttached');

function newReadableStreamFromStreamReadable(streamReadable, options = kEmptyObject) {
  // Not using the internal/streams/utils isReadableNodeStream utility
  // here because it will return false if streamReadable is a Duplex
  // whose readable option is false. For a Duplex that is not readable,
  // we want it to pass this check but return a closed ReadableStream.
  if (streamReadable == null || typeof streamReadable._readableState !== 'object') {
    throw ERR_INVALID_ARG_TYPE('streamReadable', 'stream.Readable', streamReadable);
  }
  validateObject(options, 'options');
  if (options.type !== undefined && options.type !== 'bytes') {
    throw ERR_INVALID_ARG_VALUE('options.type', options.type, "must be one of: 'bytes', undefined");
  }

  const ReadableStreamCtor = webCtor('ReadableStream');
  const isBYOB = options.type === 'bytes';
  let controller;
  let wasCanceled = false;
  let strategy;

  const underlyingSource = {
    __proto__: null,
    type: isBYOB ? 'bytes' : undefined,
    start(c) { controller = c; },
    cancel(reason) {
      wasCanceled = true;
      destroyer(streamReadable, reason);
    },
  };

  const readable = isReadable(streamReadable);
  const objectMode = streamReadable.readableObjectMode;
  if (readable) {
    underlyingSource.pull = function pull() {
      streamReadable.resume();
    };

    const highWaterMark = streamReadable.readableHighWaterMark;
    if (isBYOB) {
      strategy = { highWaterMark };
    } else if (options.strategy != null) {
      strategy = options.strategy;
    } else {
      const Strategy = webCtor(objectMode ? 'CountQueuingStrategy' : 'ByteLengthQueuingStrategy');
      strategy = new Strategy({ highWaterMark });
    }
  }
  const readableStream = new ReadableStreamCtor(underlyingSource, strategy);

  // When adapting a Duplex as a ReadableStream, readable completion should not
  // wait for a half-open writable side to finish as well.
  let cleanup = nop;
  cleanup = eos(streamReadable, {
    __proto__: null,
    writable: false,
    [kEosNodeSynchronousCallback]: true,
  }, (error) => {
    error = handleKnownInternalErrors(error);

    // If eos calls the callback synchronously, cleanup is still a no-op here.
    cleanup();

    if (!(kErrorSentinelAttached in streamReadable)) {
      // This is a protection against non-standard, legacy streams
      // that happen to emit an error event again after finished is called.
      streamReadable.on('error', nop);
      streamReadable[kErrorSentinelAttached] = true;
    }
    if (wasCanceled) return;
    wasCanceled = true;
    if (error) return controller.error(error);
    controller.close();
    if (isBYOB && controller.byobRequest) controller.byobRequest.respond(0);
  });

  if (wasCanceled) {
    // `eos` called the callback synchronously
    cleanup();
  } else if (readable) {
    streamReadable.pause();

    streamReadable.on('data', function onData(chunk) {
      if (wasCanceled) return;
      if (Buffer.isBuffer(chunk) && !objectMode) chunk = detachedBytes(chunk);
      controller.enqueue(chunk);
      if (controller.desiredSize <= 0) streamReadable.pause();
    });
  }

  return readableStream;
}

// A plain Uint8Array for a Buffer chunk. A view over the whole backing store
// is shared; a slice of a larger (pooled) store is copied so that a consumer
// transferring the ArrayBuffer cannot detach unrelated bytes.
function detachedBytes(chunk) {
  const buffer = chunk.buffer;
  if (chunk.byteOffset === 0 && chunk.byteLength === buffer.byteLength &&
      !(typeof SharedArrayBuffer === 'function' && buffer instanceof SharedArrayBuffer)) {
    return new Uint8Array(buffer, 0, chunk.byteLength);
  }
  return new Uint8Array(chunk);
}

function newWritableStreamFromStreamWritable(streamWritable) {
  // Only validate that it looks like a writable (Writable or OutgoingMessage).
  if (!(streamWritable && typeof streamWritable.write === 'function' && typeof streamWritable.on === 'function')) {
    throw ERR_INVALID_ARG_TYPE('streamWritable', 'stream.Writable', streamWritable);
  }

  const WritableStreamCtor = webCtor('WritableStream');

  if (isDestroyed(streamWritable) || !isWritable(streamWritable)) {
    const writable = new WritableStreamCtor();
    writable.close();
    return writable;
  }

  const highWaterMark = streamWritable.writableHighWaterMark;
  const strategy = streamWritable.writableObjectMode ?
    new (webCtor('CountQueuingStrategy'))({ highWaterMark }) :
    {
      highWaterMark,
      size(chunk) {
        if (chunk == null) return 1;
        return chunk.byteLength ?? chunk.length ?? 1;
      },
    };

  let controller;
  let backpressurePromise;
  let closed;

  function onDrain() {
    if (backpressurePromise !== undefined) {
      const deferred = backpressurePromise;
      backpressurePromise = undefined;
      deferred.resolve();
    }
  }

  const cleanup = eos(streamWritable, (error) => {
    error = handleKnownInternalErrors(error);

    cleanup();
    // This is a protection against non-standard, legacy streams
    // that happen to emit an error event again after finished is called.
    streamWritable.on('error', () => {});
    if (error != null) {
      if (backpressurePromise !== undefined) {
        const deferred = backpressurePromise;
        backpressurePromise = undefined;
        deferred.reject(error);
      }
      // If closed is not undefined, the error is happening
      // after the WritableStream close has already started.
      // We need to reject it here.
      if (closed !== undefined) {
        closed.reject(error);
        closed = undefined;
      }
      if (controller !== undefined) controller.error(error);
      controller = undefined;
      return;
    }

    if (closed !== undefined) {
      closed.resolve();
      closed = undefined;
      return;
    }
    if (controller !== undefined) controller.error(new AbortError());
    controller = undefined;
  });

  streamWritable.on('drain', onDrain);

  return new WritableStreamCtor({
    start(c) { controller = c; },

    write(chunk) {
      if (!streamWritable.writableObjectMode && chunk instanceof ArrayBuffer) {
        chunk = new Uint8Array(chunk);
      }
      if (streamWritable.writableNeedDrain || !streamWritable.write(chunk)) {
        if (!streamWritable.writableNeedDrain) return PromiseResolve();
        const deferred = createDeferredPromise();
        backpressurePromise = deferred;
        return deferred.promise;
      }
    },

    abort(reason) {
      destroyer(streamWritable, reason);
    },

    close() {
      if (closed === undefined && !isWritableEnded(streamWritable)) {
        closed = createDeferredPromise();
        streamWritable.end();
        return closed.promise;
      }

      controller = undefined;
      return PromiseResolve();
    },
  }, strategy);
}

// Writes on a WritableStreamDefaultWriter for one Node write/writev callback.
function createWriteTracker(getDestination) {
  const tracker = {
    pending: 0,
    callback: undefined,
    error: undefined,
    hasError: false,
    dispatching: false,
    onResolve: null,
    onReject: null,
    resolve() {
      this.pending--;
      if (!this.dispatching && this.pending === 0 && this.callback !== undefined) this.settle();
    },
    reject(error) {
      this.pending--;
      if (!this.hasError) {
        this.hasError = true;
        this.error = error;
      }
      if (!this.dispatching && this.pending === 0 && this.callback !== undefined) this.settle();
    },
    settle() {
      const callback = this.callback;
      this.callback = undefined;
      let error;
      if (this.hasError) {
        error = this.error;
        this.hasError = false;
        this.error = undefined;
      }
      if (error !== undefined) {
        PromiseResolve().then(() => {
          try {
            callback(error);
          } catch (err) {
            nextTick(() => destroyer(getDestination(), err));
          }
        });
        return;
      }
      try {
        callback(error);
      } catch (err) {
        nextTick(() => destroyer(getDestination(), err));
      }
    },
  };
  tracker.onResolve = () => tracker.resolve();
  tracker.onReject = (error) => tracker.reject(error);
  return tracker;
}

function writeWithTracker(writer, chunk, tracker) {
  tracker.pending++;
  attachPromiseReactions(writer.write(chunk), tracker.onResolve, tracker.onReject);
}

function dispatchWritev(writer, chunks, tracker) {
  tracker.dispatching = true;
  for (let i = 0; i < chunks.length; i++) writeWithTracker(writer, chunks[i].chunk, tracker);
  tracker.dispatching = false;
  if (tracker.pending === 0) tracker.settle();
}

function dispatchWrite(writer, chunk, tracker) {
  tracker.dispatching = true;
  writeWithTracker(writer, chunk, tracker);
  tracker.dispatching = false;
  if (tracker.pending === 0) tracker.settle();
}

let textEncoder = null;
function encodeStringChunk(chunk, encoding) {
  const enc = encoding == null || encoding === '' ? 'utf8' : String(encoding).toLowerCase();
  if (enc === 'utf8' || enc === 'utf-8') {
    if (textEncoder === null) textEncoder = new TextEncoder();
    return textEncoder.encode(chunk);
  }
  const buf = Buffer.from(chunk, encoding);
  return new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
}

function newStreamWritableFromWritableStream(writableStream, options = kEmptyObject) {
  if (!isWritableStream(writableStream)) {
    throw ERR_INVALID_ARG_TYPE('writableStream', 'WritableStream', writableStream);
  }

  validateObject(options, 'options');
  const {
    highWaterMark,
    decodeStrings = true,
    objectMode = false,
    signal,
  } = options;

  validateBoolean(objectMode, 'options.objectMode');
  validateBoolean(decodeStrings, 'options.decodeStrings');

  const writer = writableStream.getWriter();
  trackWebClosed(writableStream, writer.closed);
  let closed = false;
  const writeTracker = createWriteTracker(() => writable);

  const writable = new Writable({
    highWaterMark,
    objectMode,
    decodeStrings,
    signal,

    writev(chunks, callback) {
      writeTracker.callback = callback;
      dispatchWritev(writer, chunks, writeTracker);
    },

    write(chunk, encoding, callback) {
      if (typeof chunk === 'string' && decodeStrings && !objectMode) chunk = encodeStringChunk(chunk, encoding);
      writeTracker.callback = callback;
      dispatchWrite(writer, chunk, writeTracker);
    },

    destroy(error, callback) {
      function done() {
        try {
          callback(error);
        } catch (error) {
          // In a next tick because this is happening within
          // a promise context, and if there are any errors
          // thrown we don't want those to cause an unhandled
          // rejection. Let's just escape the promise and
          // handle it separately.
          nextTick(() => { throw error; });
        }
      }

      if (!closed) {
        if (error != null) writer.abort(error).then(done, done);
        else writer.close().then(done, done);
        return;
      }

      done();
    },

    final(callback) {
      function done(error) {
        try {
          callback(error);
        } catch (error) {
          // In a next tick because this is happening within
          // a promise context, and if there are any errors
          // thrown we don't want those to cause an unhandled
          // rejection. Let's just escape the promise and
          // handle it separately.
          nextTick(() => destroyer(writable, error));
        }
      }

      if (!closed) writer.close().then(done, done);
    },
  });

  writer.closed.then(
    () => {
      // If the WritableStream closes before the stream.Writable has been
      // ended, we signal an error on the stream.Writable.
      closed = true;
      if (!isWritableEnded(writable)) destroyer(writable, ERR_STREAM_PREMATURE_CLOSE());
    },
    (error) => {
      // If the WritableStream errors before the stream.Writable has been
      // destroyed, signal an error on the stream.Writable.
      closed = true;
      destroyer(writable, error);
    });

  return writable;
}

let activeFromWebCount = 0;

function newStreamReadableFromReadableStream(readableStream, options = kEmptyObject) {
  if (!isReadableStream(readableStream)) {
    throw ERR_INVALID_ARG_TYPE('readableStream', 'ReadableStream', readableStream);
  }

  validateObject(options, 'options');
  const {
    highWaterMark,
    encoding,
    objectMode = false,
    signal,
  } = options;

  if (encoding !== undefined && !Buffer.isEncoding(encoding)) {
    throw ERR_INVALID_ARG_VALUE('options.encoding', encoding);
  }
  validateBoolean(objectMode, 'options.objectMode');

  const reader = readableStream.getReader();
  trackWebClosed(readableStream, reader.closed);
  let closed = false;
  let pending = false;
  let counted = false;

  function setFromWebActive(active) {
    if (active) {
      if (!counted) {
        counted = true;
        activeFromWebCount++;
      }
    } else if (counted) {
      counted = false;
      activeFromWebCount--;
    }
  }

  const onError = (error) => {
    pending = false;
    setFromWebActive(false);
    destroyer(readable, error);
  };
  const onChunk = (firstResult) => {
    pending = false;
    const rState = readable._readableState;
    const suppressReadMore = rState.highWaterMark > 0;
    if (suppressReadMore) readable[kFromWebPumping] = true;
    try {
      let result = firstResult;
      let budget = activeFromWebCount > 1 ? 8 : 32;
      for (;;) {
        if (result.done) {
          if (suppressReadMore) readable[kFromWebPumping] = false;
          setFromWebActive(false);
          readable.push(null);
          return;
        }
        if (!readable.push(result.value)) {
          if (suppressReadMore) readable[kFromWebPumping] = false;
          setFromWebActive(false);
          return;
        }
        if (pending || (rState[kState] & (S_DESTROYED_OR_ERRORED | kEnded)) !== 0) {
          if (suppressReadMore) readable[kFromWebPumping] = false;
          if (!pending) setFromWebActive(false);
          return;
        }
        if (--budget <= 0 || nativePromiseState === null || nativePromiseResult === null || nativeIsPromise === null) {
          if (suppressReadMore) readable[kFromWebPumping] = false;
          pump();
          return;
        }
        setFromWebActive(true);
        pending = true;
        rState[kState] |= kReading;
        let p;
        try {
          p = reader.read();
        } catch (error) {
          pending = false;
          if (suppressReadMore) readable[kFromWebPumping] = false;
          setFromWebActive(false);
          destroyer(readable, error);
          return;
        }
        if (nativeIsPromise(p) && nativePromiseState(p) === 1) {
          pending = false;
          result = nativePromiseResult(p);
          continue;
        }
        if (suppressReadMore) readable[kFromWebPumping] = false;
        attachPromiseReactions(p, onChunk, onError);
        return;
      }
    } catch (error) {
      pending = false;
      if (suppressReadMore) readable[kFromWebPumping] = false;
      setFromWebActive(false);
      destroyer(readable, error);
    }
  };

  function pump() {
    if (pending) return;
    const rState = readable._readableState;
    if ((rState[kState] & (S_DESTROYED_OR_ERRORED | kEnded)) !== 0) {
      setFromWebActive(false);
      return;
    }
    setFromWebActive(true);
    pending = true;
    rState[kState] |= kReading;
    let p;
    try {
      p = reader.read();
    } catch (error) {
      pending = false;
      setFromWebActive(false);
      destroyer(readable, error);
      return;
    }
    attachPromiseReactions(p, onChunk, onError);
  }

  const readable = new Readable({
    objectMode,
    highWaterMark,
    encoding,
    signal,

    read() {
      pump();
    },

    destroy(error, callback) {
      setFromWebActive(false);
      function done() {
        try {
          callback(error);
        } catch (error) {
          // In a next tick because this is happening within
          // a promise context, and if there are any errors
          // thrown we don't want those to cause an unhandled
          // rejection. Let's just escape the promise and
          // handle it separately.
          nextTick(() => { throw error; });
        }
      }

      if (!closed) {
        reader.cancel(error).then(done, done);
        return;
      }
      done();
    },
  });

  reader.closed.then(
    () => {
      closed = true;
      setFromWebActive(false);
    },
    (error) => {
      closed = true;
      setFromWebActive(false);
      destroyer(readable, error);
    });

  return readable;
}

function newReadableWritablePairFromDuplex(duplex, options = kEmptyObject) {
  // Not using the internal/streams/utils isWritableNodeStream and
  // isReadableNodeStream utilities here because they will return false
  // if the duplex was created with writable or readable options set to
  // false. Instead, we'll check the readable and writable state after
  // and return closed WritableStream or closed ReadableStream as
  // necessary.
  if (duplex == null || typeof duplex._writableState !== 'object' || typeof duplex._readableState !== 'object') {
    throw ERR_INVALID_ARG_TYPE('duplex', 'stream.Duplex', duplex);
  }

  validateObject(options, 'options');
  const ReadableStreamCtor = webCtor('ReadableStream');
  const WritableStreamCtor = webCtor('WritableStream');
  const type = options.readableType ?? options.type;
  const readableOptions = { __proto__: null, type };

  if (isDestroyed(duplex)) {
    const writable = new WritableStreamCtor();
    const readable = new ReadableStreamCtor(type === undefined ? undefined : { type });
    writable.close();
    readable.cancel();
    return { readable, writable };
  }

  const writable = isWritable(duplex) ?
    newWritableStreamFromStreamWritable(duplex) :
    new WritableStreamCtor();

  if (!isWritable(duplex)) writable.close();

  const readable = isReadable(duplex) ?
    newReadableStreamFromStreamReadable(duplex, readableOptions) :
    new ReadableStreamCtor(type === undefined ? undefined : { type });

  if (!isReadable(duplex)) readable.cancel();

  return { writable, readable };
}

function newStreamDuplexFromReadableWritablePair(pair = kEmptyObject, options = kEmptyObject) {
  validateObject(pair, 'pair');
  const {
    readable: readableStream,
    writable: writableStream,
  } = pair;

  if (!isReadableStream(readableStream)) {
    throw ERR_INVALID_ARG_TYPE('pair.readable', 'ReadableStream', readableStream);
  }
  if (!isWritableStream(writableStream)) {
    throw ERR_INVALID_ARG_TYPE('pair.writable', 'WritableStream', writableStream);
  }

  validateObject(options, 'options');
  const {
    allowHalfOpen = false,
    objectMode = false,
    encoding,
    decodeStrings = true,
    highWaterMark,
    signal,
  } = options;

  validateBoolean(objectMode, 'options.objectMode');
  if (encoding !== undefined && !Buffer.isEncoding(encoding)) {
    throw ERR_INVALID_ARG_VALUE('options.encoding', encoding);
  }

  const writer = writableStream.getWriter();
  const reader = readableStream.getReader();
  trackWebClosed(writableStream, writer.closed);
  trackWebClosed(readableStream, reader.closed);
  let writableClosed = false;
  let readableClosed = false;
  let pendingRead = false;
  const writeTracker = createWriteTracker(() => duplex);

  const onError = (error) => {
    pendingRead = false;
    destroyer(duplex, error);
  };
  const onChunk = (result) => {
    pendingRead = false;
    try {
      if (result.done) {
        duplex.push(null);
        return;
      }
      if (duplex.push(result.value)) {
        pumpDuplex();
      }
    } catch (error) {
      destroyer(duplex, error);
    }
  };

  function pumpDuplex() {
    if (pendingRead) return;
    const rState = duplex._readableState;
    if ((rState[kState] & (S_DESTROYED_OR_ERRORED | kEnded)) !== 0) return;
    pendingRead = true;
    rState[kState] |= kReading;
    let p;
    try {
      p = reader.read();
    } catch (error) {
      pendingRead = false;
      destroyer(duplex, error);
      return;
    }
    attachPromiseReactions(p, onChunk, onError);
  }

  const duplex = new Duplex({
    allowHalfOpen,
    highWaterMark,
    objectMode,
    encoding,
    decodeStrings,
    signal,

    writev(chunks, callback) {
      writeTracker.callback = callback;
      dispatchWritev(writer, chunks, writeTracker);
    },

    write(chunk, encoding, callback) {
      if (typeof chunk === 'string' && decodeStrings && !objectMode) chunk = encodeStringChunk(chunk, encoding);
      writeTracker.callback = callback;
      dispatchWrite(writer, chunk, writeTracker);
    },

    final(callback) {
      function done(error) {
        try {
          callback(error);
        } catch (error) {
          // In a next tick because this is happening within
          // a promise context, and if there are any errors
          // thrown we don't want those to cause an unhandled
          // rejection. Let's just escape the promise and
          // handle it separately.
          nextTick(() => destroyer(duplex, error));
        }
      }

      if (!writableClosed) writer.close().then(done, done);
    },

    read() {
      pumpDuplex();
    },

    destroy(error, callback) {
      function done() {
        try {
          callback(error);
        } catch (error) {
          // In a next tick because this is happening within
          // a promise context, and if there are any errors
          // thrown we don't want those to cause an unhandled
          // rejection. Let's just escape the promise and
          // handle it separately.
          nextTick(() => { throw error; });
        }
      }

      async function closeWriter() {
        if (!writableClosed) await writer.abort(error);
      }

      async function closeReader() {
        if (!readableClosed) await reader.cancel(error);
      }

      if (!writableClosed || !readableClosed) {
        Promise.all([closeWriter(), closeReader()]).then(() => done(), done);
        return;
      }

      done();
    },
  });

  writer.closed.then(
    () => {
      writableClosed = true;
      if (!isWritableEnded(duplex)) destroyer(duplex, ERR_STREAM_PREMATURE_CLOSE());
    },
    (error) => {
      writableClosed = true;
      readableClosed = true;
      destroyer(duplex, error);
    });

  reader.closed.then(
    () => {
      readableClosed = true;
    },
    (error) => {
      writableClosed = true;
      readableClosed = true;
      destroyer(duplex, error);
    });

  return duplex;
}

// ---------------------------------------------------------------------------
// lib/stream

function uint8ArrayToBuffer(chunk) {
  if (nativeBufSubarray !== null) {
    const fast = nativeBufSubarray(chunk, undefined, undefined, FastBufferProto);
    if (fast !== undefined) return fast;
  }
  return new FastBuffer(chunk.buffer, chunk.byteOffset, chunk.byteLength);
}

const _uint8ArrayToBuffer = uint8ArrayToBuffer;

// The node:stream/promises module object.
const promisesObject = { pipeline: pipelinePromise, finished: finishedPromise };

Stream.isDestroyed = isDestroyed;
Stream.isDisturbed = isDisturbed;
Stream.isErrored = isErrored;
Stream.isReadable = isReadable;
Stream.isWritable = isWritable;
Stream.Readable = Readable;
Stream.Writable = Writable;
Stream.Duplex = Duplex;
Stream.Transform = Transform;
Stream.PassThrough = PassThrough;
Stream.duplexPair = duplexPair;
Stream.pipeline = pipeline;
Stream.addAbortSignal = addAbortSignal;
Stream.finished = eos;
Stream.destroy = destroyer;
Stream.compose = composeImpl;
Stream.setDefaultHighWaterMark = setDefaultHighWaterMark;
Stream.getDefaultHighWaterMark = getDefaultHighWaterMark;

ObjectDefineProperty(Stream, 'promises', {
  __proto__: null,
  configurable: true,
  enumerable: true,
  get() { return promisesObject; },
});

ObjectDefineProperty(pipeline, kCustomPromisify, {
  __proto__: null,
  enumerable: true,
  get() { return promisesObject.pipeline; },
});

ObjectDefineProperty(eos, kCustomPromisify, {
  __proto__: null,
  enumerable: true,
  get() { return promisesObject.finished; },
});

Stream.Stream = Stream;
Stream._isArrayBufferView = isArrayBufferView;
Stream._isUint8Array = isUint8Array;
Stream._uint8ArrayToBuffer = _uint8ArrayToBuffer;

// Not part of Node's `stream` export, but handy and requested by callers.
ObjectDefineProperty(Stream, 'consumers', {
  __proto__: null,
  configurable: true,
  enumerable: false,
  get() { return consumersModule.default; },
});

// Internals for other node_compat modules (http, net, fs streams).
core.streams = {
  httpHooks: core.eventsInternals.hookGuard([Stream.prototype, Readable.prototype, Writable.prototype,
    ReadableState.prototype, WritableState.prototype, Buffer.prototype, Uint8Array.prototype, TypedArrayProto]),
  httpInitHooks: core.eventsInternals.hookGuard([Stream, Readable, Writable, ReadableState, WritableState]),
  ReadableState, connectHttpWritable, initHttpReadable, initHttpWritable, initHttpSocket: initHttpEvents, setPrototypeOf, registerHttpFinal,
  httpIncoming, httpOutgoing, kFastByteWrite,
  Stream, Readable, Writable, Duplex, Transform, PassThrough,
  writableEnd: Writable.prototype.end, canEndInOnePacket, canFastHttpWrite,
  writableDestroy: Writable.prototype.destroy, readableDestroy: Readable.prototype.destroy,
  destroyHttpWritable, destroyHttpReadable, destroyHttpPair, emitHttpPairCloseNT,
  WritableState, finishHttpPacket, finishHttpGeneral: finish, kWritableState: kState,
  W_HTTP_INITIAL, W_HTTP_SENT, W_HTTP_FINISHED: W_FINISHED, W_ON_FINISHED, W_DEFAULT_UTF8_ENCODING,
  W_HTTP_FAST_MASK, W_HTTP_DESTROY_MASK, kHttpConstructed: kConstructed, W_HTTP_SYNC: W_SYNC,
  S_DESTROYED_CONSTRUCTED, S_DESTROYED_CLOSED,
  eos, destroyer, errorOrDestroy, addAbortSignal, pipelineImpl,
  isReadable, isWritable, isDestroyed, isNodeStream, isReadableNodeStream, isWritableNodeStream,
  isReadableEnded, isWritableEnded, isReadableFinished, isWritableFinished, isDisturbed, isErrored,
  kIsDestroyed, kIsErrored, kIsReadable, kIsWritable, kIsDisturbed,
};

export default Stream;
const consumers = consumersModule.default;
export {
  Stream,
  Readable,
  Writable,
  Duplex,
  Transform,
  PassThrough,
  duplexPair,
  pipeline,
  eos as finished,
  addAbortSignal,
  composeImpl as compose,
  destroyer as destroy,
  isDestroyed,
  isDisturbed,
  isErrored,
  isReadable,
  isWritable,
  getDefaultHighWaterMark,
  setDefaultHighWaterMark,
  promisesObject as promises,
  consumers,
  isArrayBufferView as _isArrayBufferView,
  isUint8Array as _isUint8Array,
  _uint8ArrayToBuffer,
};
