// WHATWG Streams. Original implementation of the standard's state machines.
// Compiled with the shared runtime; the closure captures primordials before
// user scripts. Constructors, private state and helper closures are lazy.
(function () {
  'use strict';
  const defineIntrinsic = Object.defineProperty, setPrototype = Object.setPrototypeOf;
  function define(target, key, desc) { setPrototype(desc, null); return defineIntrinsic(target, key, desc); }
  const create = Object.create, getPrototype = Object.getPrototypeOf;
  const call0 = __es.call0, call1 = __es.call1, call2 = __es.call2;
  const newPromise = __es.promise_new, fulfill = __es.promise_fulfill;
  const rejectPromise = __es.promise_reject, resolvePromise = __es.promise_resolve;
  const isPromise = __es.is_promise_object;
  const promiseResolve = __es.promise_resolve_intrinsic, performThen = __es.promise_perform_then;
  const abortOp = __es.streams_abort, promiseState = __es.promise_state;
  const object = __es.is_object, defineIndex = __es.define_array_data_property;
  const TypeErrorCtor = TypeError, RangeErrorCtor = RangeError;
  const floor = Math.floor, min = Math.min;
  const stateOp = __es.streams_state;
  const iteratorSymbol = Symbol.iterator, asyncIteratorSymbol = Symbol.asyncIterator;
  const isView = ArrayBuffer.isView;
  const Uint8 = Uint8Array, DataViewCtor = DataView, typedSet = Uint8Array.prototype.set;
  const bytesOp = __es.streams_bytes;
