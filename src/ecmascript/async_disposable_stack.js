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
  var invoke = Function.prototype.call.bind(Function.prototype.call);

  var prototype = AsyncDisposableStack.prototype;
  Object.defineProperty(AsyncDisposableStack, 'prototype', {writable: false});

  function use(value) {
    'use strict';
    es.async_stack_validate_active(this);
    if (value === null || value === undefined) {
      // Nullish async resources need only one deferred-await bit per stack.
      // DisposeAsync consumes it and awaits undefined at the end if needed.
      es.async_stack_mark_needs_await(this);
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

  function disposeAsyncWithCompletion(stack, completionKind, completionValue) {
    var resolve, reject;
    var promise = new IntrinsicPromise(function (accept, fail) {
      resolve = accept;
      reject = fail;
    });
    var resource;
    try {
      resource = es.async_stack_begin(stack);
      es.async_stack_take_needs_await(stack);
    }
    catch (brandError) { reject(brandError); return promise; }
    // A body throw seeds the completion chain. Each disposer failure then
    // becomes the outer error in execution order, matching DisposeResources.
    var hasError = completionKind === 2;
    var hasDisposalError = false;
    var error = completionValue;
    var hasAwaited = false;
    var needsAwait = false;

    function recordError(nextError) {
      if (hasError) error = new IntrinsicSuppressedError(nextError, error);
      else { error = nextError; hasError = true; }
      hasDisposalError = true;
    }

    function finish() {
      // Nullish async resources defer their await until the stack ends unless
      // a later async disposer already supplied one.
      if (needsAwait && !hasAwaited) {
        try {
          asyncAwait(undefined, settle, function (reason) { reject(reason); });
        } catch (awaitError) { reject(awaitError); }
        return;
      }
      settle();
    }

    function settle() {
      if (hasDisposalError) reject(error);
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

    function disposePlainSync(current, next) {
      try { es.async_resource_call(current); }
      catch (disposeError) { recordError(disposeError); }
      continueWith(next);
    }

    function disposeNext(current) {
      while (current !== null && current !== undefined) {
        var next = es.async_resource_next(current);
        var nullishAwait = es.async_resource_is_nullish(current);
        var syncFallback = es.async_resource_is_sync(current);
        var plainSync = es.async_resource_is_plain_sync(current);
        if (nullishAwait) {
          // Keep the await at this stack position: a following async disposer
          // must be invoked before the first suspension.
          needsAwait = true;
          current = next;
          continue;
        }
        if (plainSync) {
          if (needsAwait && !hasAwaited) {
            // Async DisposeResources awaits before a sync disposer when a
            // prior nullish async entry deferred an await. This does not count
            // as an awaited async disposer, so a later marker may defer again.
            needsAwait = false;
            try {
              asyncAwait(undefined,
                function () { disposePlainSync(current, next); },
                function (reason) {
                  recordError(reason);
                  disposePlainSync(current, next);
                });
            } catch (awaitError) {
              recordError(awaitError);
              disposePlainSync(current, next);
            }
            return;
          }
          try { es.async_resource_call(current); }
          catch (disposeError) { recordError(disposeError); }
          current = next;
          continue;
        }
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

  function disposeSyncWithCompletion(stack, completionKind, completionValue) {
    var current = es.async_stack_begin(stack);
    es.async_stack_take_needs_await(stack);
    var hasError = completionKind === 2;
    var hasDisposalError = false;
    var error = completionValue;
    while (current !== null && current !== undefined) {
      var next = es.async_resource_next(current);
      try { es.async_resource_call(current); }
      catch (disposeError) {
        if (hasError) error = new IntrinsicSuppressedError(disposeError, error);
        else { error = disposeError; hasError = true; }
        hasDisposalError = true;
      }
      current = next;
    }
    if (hasDisposalError) throw error;
    return undefined;
  }

  function disposeAsync() {
    'use strict';
    return disposeAsyncWithCompletion(this, 0, undefined);
  }

  // Compiler-only operations for await-using scopes. They deliberately use
  // the captured intrinsic constructor and methods, so later mutation of the
  // public constructor/prototype cannot change compiler-generated cleanup.
  es.async_resource_scope_create = function () { return new AsyncDisposableStack(); };
  es.async_resource_scope_add_await = function (stack, value) {
    invoke(use, stack, value);
    return value;
  };
  es.async_resource_scope_add_sync = function (stack, value) {
    es.async_stack_validate_active(stack);
    if (value === null || value === undefined) return value;
    if ((typeof value !== 'object' && typeof value !== 'function'))
      throw new TypeError('Disposable resources must be objects');
    var method = value[disposeSymbol];
    if (method === null || method === undefined) throw new TypeError('Resource is not disposable');
    if (typeof method !== 'function') throw new TypeError('Symbol.dispose is not callable');
    // Kind 4 is an ordinary synchronous `using` entry in an async scope. It
    // runs synchronously and does not introduce an implicit await.
    es.async_stack_push(stack, method, value, 4);
    return value;
  };
  es.async_resource_scope_dispose = function (stack, completionKind, completionValue) {
    return disposeAsyncWithCompletion(stack, completionKind, completionValue);
  };
  es.async_resource_scope_dispose_sync = function (stack, completionKind, completionValue) {
    return disposeSyncWithCompletion(stack, completionKind, completionValue);
  };
  es.async_resource_scope_suppressed_error = function (error, suppressed) {
    return new IntrinsicSuppressedError(error, suppressed);
  };
  es.async_resource_scope_rejected = function (error) {
    return new IntrinsicPromise(function (_, reject) { reject(error); });
  };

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
})(__es, __es.promise_await_callbacks, Promise, SuppressedError,
  Symbol.asyncDispose, Symbol.dispose, Symbol.toStringTag);
