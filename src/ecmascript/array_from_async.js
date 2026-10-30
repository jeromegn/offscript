// Sequential Array.fromAsync implementation. Iterator values and mapper
// results are awaited one at a time, so output order and backpressure match
// the spec without buffering pending items.
(function () {
var __fsFromAsyncDefineProperty = Object.defineProperty;
var __fsFromAsyncLengthOfArrayLike = JAWSM.LengthOfArrayLike;
var __fsFromAsyncPromise = Promise;
var __fsFromAsyncIntrinsicArray = Array;
var __fsFromAsyncToObject = JAWSM.ToObject;
var __fsFromAsyncTypeError = TypeError;
// Well-known symbols are intrinsics; later replacement of the global Symbol
// binding must not redirect iterator lookup to user-provided keys.
var __fsFromAsyncIteratorSymbol = Symbol.iterator;
var __fsFromAsyncAsyncIteratorSymbol = Symbol.asyncIterator;

function __fsFromAsyncAwait(value, fulfilled, rejected) {
  try { __es.promise_await_callbacks(value, fulfilled, rejected); }
  catch (error) { rejected(error); }
}

function __fsFromAsyncGetMethod(object, key) {
  var method = object[key];
  if (method === undefined || method === null) return undefined;
  if (typeof method !== 'function') throw new __fsFromAsyncTypeError('Iterator method is not callable');
  return method;
}

function __fsFromAsyncCreateResult(constructor, length, iteratorMode, isConstructor) {
  if (!isConstructor) return iteratorMode ? [] : new __fsFromAsyncIntrinsicArray(length);
  return iteratorMode ? new constructor() : new constructor(length);
}

function __fsFromAsyncDefine(result, index, value, freshIntrinsicArray) {
  if (freshIntrinsicArray) {
    __es.define_array_data_property(result, index, value);
    return;
  }
  // A custom constructor may return an existing, frozen, or otherwise
  // non-extensible Array. Always use CreateDataPropertyOrThrow semantics.
  __fsFromAsyncDefineProperty(result, '' + index, {
    value: value, writable: true, enumerable: true, configurable: true
  });
}

function __fsFromAsyncIterate(iterator, next, asyncIterator, result, freshIntrinsicArray, mapper, thisArg, resolve, reject) {
  'use strict';
  var index = 0;
  function closeAndReject(error) {
    var returnMethod;
    try {
      returnMethod = iterator.return;
      if (!asyncIterator) {
        // IteratorClose operates on the Async-from-Sync wrapper. Its return
        // method awaits the sync result's value, then AsyncIteratorClose
        // awaits the wrapper's result. Preserve the original throw while
        // still performing those observable steps.
        function rejectAfterWrapperAwait() {
          __fsFromAsyncAwait(undefined, function () { reject(error); }, function () { reject(error); });
        }
        if (returnMethod === undefined || returnMethod === null) {
          __fsFromAsyncAwait({value:undefined, done:true}, function () { reject(error); }, function () { reject(error); });
          return;
        }
        if (typeof returnMethod !== 'function') { rejectAfterWrapperAwait(); return; }
        var syncCloseResult;
        try { syncCloseResult = __es.call1(returnMethod, iterator, undefined); }
        catch (ignoredCall) { rejectAfterWrapperAwait(); return; }
        if (syncCloseResult === null || (typeof syncCloseResult !== 'object' && typeof syncCloseResult !== 'function')) {
          rejectAfterWrapperAwait(); return;
        }
        var closeDone, closeValue;
        try { closeDone = !!syncCloseResult.done; closeValue = syncCloseResult.value; }
        catch (ignoredResult) { rejectAfterWrapperAwait(); return; }
        __fsFromAsyncAwait(closeValue, function (resolvedCloseValue) {
          __fsFromAsyncAwait({value:resolvedCloseValue, done:closeDone},
            function () { reject(error); }, function () { reject(error); });
        }, rejectAfterWrapperAwait);
        return;
      }
      if (returnMethod === undefined || returnMethod === null) { reject(error); return; }
      if (typeof returnMethod !== 'function') { reject(error); return; }
      var closeResult = __es.call0(returnMethod, iterator);
      __fsFromAsyncAwait(closeResult, function () { reject(error); }, function () { reject(error); });
    } catch (ignored) {
      if (!asyncIterator) {
        __fsFromAsyncAwait(undefined, function () { reject(error); }, function () { reject(error); });
      } else reject(error);
    }
  }
  function rejectFromSyncNext(error, closeOnRejection) {
    // AsyncFromSyncIteratorContinuation closes only for an abrupt value with
    // done=false, then rejects the wrapper promise. Await of that wrapper by
    // Array.fromAsync adds a separate checkpoint.
    if (closeOnRejection) {
      try {
        var returnMethod = iterator.return;
        if (returnMethod !== undefined && returnMethod !== null && typeof returnMethod === 'function') {
          __es.call0(returnMethod, iterator);
        }
      } catch (ignored) {}
    }
    __fsFromAsyncAwait(undefined, function () { reject(error); }, function () { reject(error); });
  }
  function writeAndContinue(value) {
    try {
      __fsFromAsyncDefine(result, index, value, freshIntrinsicArray);
      index++;
      step();
    } catch (error) { closeAndReject(error); }
  }
  function consume(value, done) {
    if (done) {
      try { result.length = index; resolve(result); }
      catch (error) { reject(error); }
      return;
    }
    if (mapper === undefined) { writeAndContinue(value); return; }
    var mapped;
    try { mapped = __es.call2(mapper, thisArg, value, index); }
    catch (error) { closeAndReject(error); return; }
    __fsFromAsyncAwait(mapped, writeAndContinue, closeAndReject);
  }
  function readResult(stepResult) {
    function rejectRead(error) {
      if (asyncIterator) reject(error);
      else __fsFromAsyncAwait(undefined, function () { reject(error); }, function () { reject(error); });
    }
    if (stepResult === null || (typeof stepResult !== 'object' && typeof stepResult !== 'function')) {
      rejectRead(new __fsFromAsyncTypeError('Iterator result is not an object'));
      return;
    }
    var done, value;
    try {
      done = !!stepResult.done;
      if (!done || !asyncIterator) value = stepResult.value;
    } catch (error) { rejectRead(error); return; }
    if (!asyncIterator) {
      // CreateAsyncFromSyncIterator awaits each yielded value, even when the
      // iterator result is done; a rejected value therefore rejects here.
      __fsFromAsyncAwait(value, function (resolved) {
        // Its wrapper promise fulfills with an IteratorResult. Array.fromAsync
        // then awaits that wrapper promise as a separate async checkpoint.
        __fsFromAsyncAwait({value:resolved, done:done}, function (result) {
          consume(result.value, result.done);
        }, reject);
      }, function (error) { rejectFromSyncNext(error, !done); });
    } else {
      consume(value, done);
    }
  }
  function step() {
    if (index >= 9007199254740991) {
      closeAndReject(new __fsFromAsyncTypeError('Array.fromAsync iterator exceeds safe integer limit'));
      return;
    }
    var stepResult;
    try { stepResult = __es.call0(next, iterator); }
    catch (error) {
      if (asyncIterator) reject(error);
      else __fsFromAsyncAwait(undefined, function () { reject(error); }, function () { reject(error); });
      return;
    }
    // CreateAsyncFromSyncIterator consumes the synchronous result directly;
    // only the yielded value is awaited, not the iterator-result object.
    if (asyncIterator) __fsFromAsyncAwait(stepResult, readResult, reject);
    else readResult(stepResult);
  }
  step();
}

function __fsFromAsyncArrayLike(items, length, result, freshIntrinsicArray, mapper, thisArg, resolve, reject) {
  'use strict';
  var index = 0;
  function step() {
    if (index >= length) {
      try { result.length = length; resolve(result); }
      catch (error) { reject(error); }
      return;
    }
    var value;
    try { value = items[index]; }
    catch (error) { reject(error); return; }
    __fsFromAsyncAwait(value, function (resolved) {
      var mapped = resolved;
      if (mapper !== undefined) {
        try { mapped = __es.call2(mapper, thisArg, resolved, index); }
        catch (error) { reject(error); return; }
        __fsFromAsyncAwait(mapped, function (finalValue) {
          try { __fsFromAsyncDefine(result, index, finalValue, freshIntrinsicArray); index++; step(); }
          catch (error) { reject(error); }
        }, reject);
      } else {
        try { __fsFromAsyncDefine(result, index, mapped, freshIntrinsicArray); index++; step(); }
        catch (error) { reject(error); }
      }
    }, reject);
  }
  step();
}

function __fsArrayFromAsync(items, mapper, thisArg) {
  'use strict';
  var constructor = this;
  return new __fsFromAsyncPromise(function (resolve, reject) {
    try {
      if (mapper !== undefined && typeof mapper !== 'function') throw new __fsFromAsyncTypeError('Mapper is not callable');
      var asyncMethod = __fsFromAsyncGetMethod(items, __fsFromAsyncAsyncIteratorSymbol);
      var method = asyncMethod;
      var asyncIterator = asyncMethod !== undefined;
      if (!asyncIterator) method = __fsFromAsyncGetMethod(items, __fsFromAsyncIteratorSymbol);
      if (method !== undefined) {
        var iterator = __es.call0(method, items);
        if (iterator === null || (typeof iterator !== 'object' && typeof iterator !== 'function')) {
          throw new __fsFromAsyncTypeError('Iterator is not an object');
        }
        var next = iterator.next;
        var isConstructor = __es.is_constructor(constructor);
        var freshIntrinsicArray = !isConstructor || constructor === __fsFromAsyncIntrinsicArray;
        var result = __fsFromAsyncCreateResult(constructor, 0, true, isConstructor);
        __fsFromAsyncIterate(iterator, next, asyncIterator, result, freshIntrinsicArray, mapper, thisArg, resolve, reject);
        return;
      }
      if (items === null || items === undefined) throw new __fsFromAsyncTypeError('Cannot convert nullish value to object');
      var arrayLike = __fsFromAsyncToObject(items);
      var length = +__fsFromAsyncLengthOfArrayLike(arrayLike);
      var isConstructor = __es.is_constructor(constructor);
      var freshIntrinsicArray = !isConstructor || constructor === __fsFromAsyncIntrinsicArray;
      var arrayResult = __fsFromAsyncCreateResult(constructor, length, false, isConstructor);
      __fsFromAsyncArrayLike(arrayLike, length, arrayResult, freshIntrinsicArray, mapper, thisArg, resolve, reject);
    } catch (error) { reject(error); }
  });
}

__es.builtin(__fsArrayFromAsync);
Object.defineProperty(__fsArrayFromAsync, 'length', {value: 1, configurable: true});
Object.defineProperty(__fsArrayFromAsync, 'name', {value: 'fromAsync', configurable: true});
Object.defineProperty(Array, 'fromAsync', {
  value: __fsArrayFromAsync, writable: true, configurable: true
});
}());
