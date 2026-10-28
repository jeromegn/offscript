// The Wasm helpers own the internal resource chain. Promise resolution and
// await continuations stay in the shared Promise runtime so disposal observes
// its intrinsic resolution procedure and FIFO job queue.
(function (
  es, asyncAwait, IntrinsicPromise, IntrinsicSuppressedError,
  asyncDisposeSymbol, disposeSymbol, toStringTagSymbol
) {
  function AsyncDisposableStack() {
    'use strict';
    if (!new.target) throw new TypeError('AsyncDisposableStack requires new');
    es.async_stack_init(this);
  }

  var prototype = AsyncDisposableStack.prototype;
  Object.defineProperty(AsyncDisposableStack, 'prototype', {writable: false});

  function use(value) {
    'use strict';
    es.async_stack_validate_active(this);
    if (value === null || value === undefined) {
      // Async DisposeResources performs one Await for nullish async resources
      // only when no earlier resource has already been awaited.
      es.async_stack_push(this, undefined, undefined, 4);
      return value;
    }
    if ((typeof value !== 'object' && typeof value !== 'function'))
      throw new TypeError('AsyncDisposableStack.use requires an object');
    var method = value[asyncDisposeSymbol];
    var kind = 0;
    if (method === null || method === undefined) {
      method = value[disposeSymbol];
      if (method === null || method === undefined)
        throw new TypeError('Object is not disposable');
      kind = 3; // Sync fallback invokes the method but ignores its return value.
    }
    if (typeof method !== 'function') throw new TypeError('Dispose method must be callable');
    es.async_stack_push(this, method, value, kind);
    return value;
  }

  function adopt(value, onDispose) {
    'use strict';
    es.async_stack_validate_active(this);
    if (typeof onDispose !== 'function') throw new TypeError('onDispose must be callable');
    es.async_stack_push(this, onDispose, value, 1);
    return value;
  }

  function defer(onDispose) {
    'use strict';
    es.async_stack_validate_active(this);
    if (typeof onDispose !== 'function') throw new TypeError('onDispose must be callable');
    es.async_stack_push(this, onDispose, null, 2);
    return undefined;
  }

  function disposedGetter() {
    'use strict';
    return es.async_stack_disposed(this);
  }

  function disposeAsync() {
    'use strict';
    var resolve, reject;
    var promise = new IntrinsicPromise(function (accept, fail) {
      resolve = accept;
      reject = fail;
    });
    var resource;
    try { resource = es.async_stack_begin(this); }
    catch (brandError) { reject(brandError); return promise; }
    var hasError = false;
    var error;
    var hasAwaited = false;
    var needsAwait = false;

    function recordError(nextError) {
      if (hasError) error = new IntrinsicSuppressedError(nextError, error);
      else { error = nextError; hasError = true; }
    }

    function finish() {
      if (needsAwait && !hasAwaited) {
        hasAwaited = true;
        try {
          asyncAwait(undefined,
            function () { settle(); },
            function (reason) { reject(reason); });
        } catch (awaitError) { reject(awaitError); }
        return;
      }
      settle();
    }

    function settle() {
      if (hasError) reject(error);
      else resolve(undefined);
    }

    function continueWith(next) {
      try { disposeNext(next); }
      catch (unexpected) { reject(unexpected); }
    }

    function rejectAndContinue(next, reason) {
      try {
        recordError(reason);
        disposeNext(next);
      } catch (unexpected) { reject(unexpected); }
    }

    function disposeNext(current) {
      while (current !== null && current !== undefined) {
        var next = es.async_resource_next(current);
        if (es.async_resource_is_marker(current)) {
          needsAwait = true;
          current = next;
          continue;
        }
        var syncFallback = es.async_resource_is_sync(current);
        var result;
        try {
          result = es.async_resource_call(current);
        } catch (disposeError) {
          if (syncFallback) {
            // Async-from-sync disposal converts a synchronous throw into a
            // rejected promise, which is awaited before the next resource.
            result = new IntrinsicPromise(function (_, fail) { fail(disposeError); });
          } else {
            recordError(disposeError);
            current = next;
            continue;
          }
        }

        // Await each result, including the undefined result of a sync
        // fallback. The fallback wrapper itself discards the sync method's
        // return value, as required by GetDisposeMethod's async fallback.
        try {
          hasAwaited = true;
          asyncAwait(result,
            function () { continueWith(next); },
            function (reason) { rejectAndContinue(next, reason); });
        } catch (awaitError) {
          recordError(awaitError);
          current = next;
          continue;
        }
        return;
      }
      finish();
    }

    try { disposeNext(resource); }
    catch (unexpected) { reject(unexpected); }
    return promise;
  }

  function move() {
    'use strict';
    es.async_stack_validate_active(this);
    var moved = new AsyncDisposableStack();
    es.async_stack_move(this, moved);
    return moved;
  }

  Object.defineProperty(AsyncDisposableStack, 'name', {
    value: 'AsyncDisposableStack', configurable: true
  });
  var methods = [
    [use, 'use'], [adopt, 'adopt'], [defer, 'defer'],
    [disposeAsync, 'disposeAsync'], [move, 'move']
  ];
  for (var pair of methods) {
    var method = pair[0];
    es.promise_static_builtin(method);
    Object.defineProperty(method, 'name', {value: pair[1], configurable: true});
  }
  Object.defineProperty(disposedGetter, 'name', {value: 'get disposed', configurable: true});
  es.promise_static_builtin(disposedGetter);

  Object.defineProperties(prototype, {
    use: {value: use, writable: true, configurable: true},
    adopt: {value: adopt, writable: true, configurable: true},
    defer: {value: defer, writable: true, configurable: true},
    disposeAsync: {value: disposeAsync, writable: true, configurable: true},
    move: {value: move, writable: true, configurable: true},
    disposed: {get: disposedGetter, configurable: true}
  });
  Object.defineProperty(prototype, asyncDisposeSymbol, {
    value: disposeAsync, writable: true, configurable: true
  });
  Object.defineProperty(prototype, toStringTagSymbol, {
    value: 'AsyncDisposableStack', configurable: true
  });

  es.async_stack_setup(AsyncDisposableStack);
  return AsyncDisposableStack;
})(__es, __fsAsyncAwait, __fsIntrinsicPromise, SuppressedError,
  Symbol.asyncDispose, Symbol.dispose, Symbol.toStringTag);
