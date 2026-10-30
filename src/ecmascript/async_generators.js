// Lowered only into scripts which use async iteration, immediately after
// prepend.js. The AsyncGenerator driver and %AsyncFromSyncIteratorPrototype%
// are native (fs_ag_* and fs_afs_* in vendor/jawsm/src/wasm.rs) and keep
// their state in internal slots; this file installs their methods and
// %AsyncIteratorPrototype%[@@asyncDispose]. Everything is local to this
// closure, so no helper is a global binding or a property of globalThis, and
// load-time code reads only intrinsics no script can have replaced yet.
(function (__es) {
  var defineProperty = Object.defineProperty;

  // %AsyncIteratorPrototype% [ @@asyncDispose ] ( )
  var asyncDispose = function () {
    var promise = __es.promise_new(), wrapper;
    try {
      var method = this.return;
      if (method === undefined || method === null) {
        __es.promise_fulfill(promise, undefined);
        return promise;
      }
      wrapper = __es.promise_resolve_intrinsic(__es.call0(method, this));
    } catch (error) { __es.promise_reject(promise, error); return promise; }
    __es.promise_perform_then(wrapper, function () {}, undefined, promise, undefined, undefined);
    return promise;
  };

  function method(target, name, fn, key, length) {
    __es.promise_static_builtin(fn);
    defineProperty(fn, 'length', {value: length === undefined ? 1 : length, configurable: true});
    defineProperty(fn, 'name', {value: name, configurable: true});
    defineProperty(target, key === undefined ? name : key, {value: fn, writable: true, configurable: true});
  }
  var prototype = Object.getPrototypeOf(async function* () {}).prototype;
  method(prototype, 'next', __es.async_generator_next);
  method(prototype, 'return', __es.async_generator_return);
  method(prototype, 'throw', __es.async_generator_throw);
  var iteratorPrototype = Object.getPrototypeOf(prototype);
  method(iteratorPrototype, '[Symbol.asyncDispose]', asyncDispose, Symbol.asyncDispose, 0);
  var asyncFromSyncPrototype = Object.create(iteratorPrototype);
  method(asyncFromSyncPrototype, 'next', __es.async_from_sync_next);
  method(asyncFromSyncPrototype, 'return', __es.async_from_sync_return);
  method(asyncFromSyncPrototype, 'throw', __es.async_from_sync_throw);
  __es.async_from_sync_prototype(asyncFromSyncPrototype);
})(__es);
