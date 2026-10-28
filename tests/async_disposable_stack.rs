use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn async_disposable_stack_exposes_standard_symbol_and_method_descriptors() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var asyncDisposeDescriptor = Object.getOwnPropertyDescriptor(Symbol, 'asyncDispose');
      check(typeof Symbol.asyncDispose === 'symbol' &&
        asyncDisposeDescriptor.value === Symbol.asyncDispose && !asyncDisposeDescriptor.writable &&
        !asyncDisposeDescriptor.enumerable && !asyncDisposeDescriptor.configurable, 'well-known symbol descriptor');
      check(AsyncDisposableStack.name === 'AsyncDisposableStack', 'constructor name');
      var constructorName = Object.getOwnPropertyDescriptor(AsyncDisposableStack, 'name');
      check(constructorName.value === 'AsyncDisposableStack' && !constructorName.writable &&
        !constructorName.enumerable && constructorName.configurable, 'constructor name descriptor');
      var globalDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'AsyncDisposableStack');
      check(globalDescriptor.value === AsyncDisposableStack && globalDescriptor.writable &&
        !globalDescriptor.enumerable && globalDescriptor.configurable, 'global descriptor');
      var prototype = AsyncDisposableStack.prototype;
      for (var pair of [['use', 1], ['adopt', 2], ['defer', 1], ['disposeAsync', 0], ['move', 0]]) {
        var method = prototype[pair[0]], name = Object.getOwnPropertyDescriptor(method, 'name');
        check(name.value === pair[0] && !name.writable && !name.enumerable && name.configurable,
          pair[0] + ' name descriptor');
        check(method.length === pair[1], pair[0] + ' length');
      }
      check(Object.getPrototypeOf(prototype) === Object.prototype &&
        Object.getOwnPropertyDescriptor(AsyncDisposableStack, 'prototype').writable === false,
        'constructor prototype');
      check(Object.getOwnPropertyDescriptor(prototype, 'constructor').value === AsyncDisposableStack,
        'prototype constructor');
      check(prototype[Symbol.asyncDispose] === prototype.disposeAsync, 'async dispose alias');
      check(Object.getOwnPropertyDescriptor(prototype, 'disposeAsync').value === prototype.disposeAsync &&
        Object.getOwnPropertyDescriptor(prototype, 'disposeAsync').writable &&
        !Object.getOwnPropertyDescriptor(prototype, 'disposeAsync').enumerable &&
        Object.getOwnPropertyDescriptor(prototype, 'disposeAsync').configurable, 'disposeAsync descriptor');
      check(Object.getOwnPropertyDescriptor(prototype, 'disposed').get.name === 'get disposed', 'getter name');
      check(Object.getOwnPropertyDescriptor(prototype, Symbol.toStringTag).value === 'AsyncDisposableStack', 'tag');
      var stack = new AsyncDisposableStack(), ctorError;
      try { AsyncDisposableStack(); } catch (error) { ctorError = error; }
      check(ctorError instanceof TypeError && !stack.disposed &&
        Object.prototype.toString.call(stack) === '[object AsyncDisposableStack]', 'constructor behavior');
      function Alternate() {}
      Alternate.prototype = null;
      var fallback = Reflect.construct(AsyncDisposableStack, [], Alternate);
      check(Object.getPrototypeOf(fallback) === prototype && !fallback.disposed,
        'non-object newTarget prototype uses intrinsic prototype');
      print('async disposable stack descriptors ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "async disposable stack descriptors ok\n"
    );
}

#[test]
fn async_disposal_is_lifo_awaits_each_result_and_ignores_sync_return_values() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], never = Promise.withResolvers().promise;
      var stack = new AsyncDisposableStack();
      stack.use({[Symbol.dispose]: function () { trace.push('sync'); return never; }});
      stack.defer(async function () {
        trace.push('defer-start');
        await Promise.resolve();
        trace.push('defer-end');
      });
      stack.use({[Symbol.asyncDispose]: async function () {
        trace.push('async-start');
        await Promise.resolve();
        trace.push('async-end');
      }});
      var result = stack.disposeAsync();
      check(stack.disposed && result instanceof Promise, 'state set before first await');
      result.then(function (value) {
        check(value === undefined && trace.join(',') === 'async-start,async-end,defer-start,defer-end,sync',
          'sequential LIFO disposal: ' + trace.join(','));
        print('async disposable stack order ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "async disposable stack order ok\n"
    );
}

#[test]
fn async_disposal_suppresses_rejections_and_is_safe_to_reenter() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var stack = new AsyncDisposableStack(), first = {}, second = {}, reentry;
      stack.defer(function () {
        check(stack.disposed, 'disposed before callback');
        reentry = stack.disposeAsync();
        return Promise.reject(first);
      });
      stack.defer(async function () { throw second; });
      stack.disposeAsync().then(function () { throw new Error('expected rejection'); }, function (error) {
        check(error instanceof SuppressedError && error.error === first && error.suppressed === second,
          'suppression order');
        return reentry.then(function (value) {
          check(value === undefined && stack.disposed, 'reentrant dispose resolves without callbacks');
          print('async disposable stack errors ok');
        });
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "async disposable stack errors ok\n"
    );
}

#[test]
fn async_dispose_brand_errors_reject_and_sync_fallback_throws_resume_asynchronously() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], wrongReceiver = AsyncDisposableStack.prototype.disposeAsync.call({});
      var wrongSyncReceiver = AsyncDisposableStack.prototype.disposeAsync.call(new DisposableStack());
      var syncBrandRejected = false;
      var stack = new AsyncDisposableStack();
      stack.defer(function () { trace.push('next'); });
      stack.use({[Symbol.dispose]: function () { trace.push('throw'); throw 'dispose error'; }});
      var result = stack.disposeAsync().then(function () { throw new Error('expected disposal rejection'); },
        function (error) { check(error === 'dispose error', 'sync fallback rejection reason'); trace.push('catch'); });
      trace.push('after');
      wrongReceiver.then(function () { throw new Error('expected brand rejection'); }, function (error) {
        check(error instanceof TypeError, 'brand error rejection');
        trace.push('brand');
      });
      wrongSyncReceiver.then(function () { throw new Error('expected sync-stack brand rejection'); }, function (error) {
        check(error instanceof TypeError, 'sync-stack brand error rejection');
        syncBrandRejected = true;
      });
      result.then(function () {
        check(syncBrandRejected, 'sync-stack brand rejection timing');
        check(trace.join(',') === 'throw,after,next,brand,catch', 'async-from-sync throw order: ' + trace.join(','));
        print('async disposable stack rejection timing ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "async disposable stack rejection timing ok\n"
    );
}

#[test]
fn async_disposable_stack_uses_captured_well_known_symbols() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var originalSymbol = Symbol, originalAsyncDispose = Symbol.asyncDispose, trace = [];
      Object.defineProperty(globalThis, 'Symbol', {
        value: {asyncDispose: Symbol.dispose, dispose: Symbol.dispose, toStringTag: Symbol.toStringTag},
        writable: true, configurable: true
      });
      var stack = new AsyncDisposableStack(), resource = {};
      resource[originalAsyncDispose] = function () { trace.push('captured'); };
      check(stack.use(resource) === resource, 'lookup uses captured asyncDispose symbol');
      Object.defineProperty(globalThis, 'Symbol', {value: originalSymbol, writable: true, configurable: true});
      stack.disposeAsync().then(function () {
        check(trace.join(',') === 'captured', 'captured symbol method called');
        print('async disposable stack symbol capture ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "async disposable stack symbol capture ok\n"
    );
}

#[test]
fn async_disposable_stack_use_adopt_move_and_brand_checks() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var stack = new AsyncDisposableStack(), trace = [], reads = 0;
      var sync = {get [Symbol.dispose]() { reads++; return function () { trace.push(this.tag); }; }, tag:'sync'};
      check(stack.use(null) === null && stack.use(undefined) === undefined, 'nullish use');
      check(stack.use(sync) === sync && reads === 1, 'sync fallback getter read once');
      check(stack.adopt('adopted', function (value) { trace.push(value); }) === 'adopted', 'adopt result');
      check(stack.defer(function () { trace.push('defer'); }) === undefined, 'defer result');
      class Derived extends AsyncDisposableStack {}
      var derived = new Derived();
      derived.defer(function () { trace.push('derived'); });
      var moved = derived.move();
      check(derived.disposed && !moved.disposed && Object.getPrototypeOf(moved) === AsyncDisposableStack.prototype,
        'move transfers to base instance');
      try { derived.defer(function () {}); throw new Error('expected disposed error'); }
      catch (error) { check(error instanceof ReferenceError, 'disposed registration error'); }
      var badUse = false, badDisposed = false, badMove = false;
      try { AsyncDisposableStack.prototype.use.call({ ['[[AsyncDisposableState]]']: {} }, null); } catch (error) { badUse = error instanceof TypeError; }
      try { Object.getOwnPropertyDescriptor(AsyncDisposableStack.prototype, 'disposed').get.call({}); }
      catch (error) { badDisposed = error instanceof TypeError; }
      try { AsyncDisposableStack.prototype.move.call({}); } catch (error) { badMove = error instanceof TypeError; }
      var badUseSync = false, badMoveSync = false;
      try { AsyncDisposableStack.prototype.use.call(new DisposableStack(), null); }
      catch (error) { badUseSync = error instanceof TypeError; }
      try { AsyncDisposableStack.prototype.move.call(new DisposableStack()); }
      catch (error) { badMoveSync = error instanceof TypeError; }
      var crossBrand = new AsyncDisposableStack(), syncUseRejects = false, syncMoveRejects = false;
      var syncDisposeRejects = false, syncDisposedRejects = false;
      try { DisposableStack.prototype.use.call(crossBrand, {}); } catch (error) { syncUseRejects = error instanceof TypeError; }
      try { DisposableStack.prototype.move.call(crossBrand); } catch (error) { syncMoveRejects = error instanceof TypeError; }
      try { DisposableStack.prototype.dispose.call(crossBrand); } catch (error) { syncDisposeRejects = error instanceof TypeError; }
      try { Object.getOwnPropertyDescriptor(DisposableStack.prototype, 'disposed').get.call(crossBrand); }
      catch (error) { syncDisposedRejects = error instanceof TypeError; }
      check(badUse && badDisposed && badMove && badUseSync && badMoveSync && syncUseRejects &&
        syncMoveRejects && syncDisposeRejects && syncDisposedRejects, 'incompatible receivers');
      moved[Symbol.asyncDispose]().then(function () {
        stack.disposeAsync().then(function () {
          check(trace.join(',') === 'derived,defer,adopted,sync', 'moved and original cleanup order');
          print('async disposable stack move ok');
        });
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "async disposable stack move ok\n"
    );
}

#[test]
fn async_disposable_stack_use_getter_can_dispose_reentrantly() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], asyncStack = new AsyncDisposableStack(), syncStack = new AsyncDisposableStack();
      var asyncResource = {}, syncResource = {};
      Object.defineProperty(asyncResource, Symbol.asyncDispose, {get: function () {
        asyncStack.disposeAsync();
        return function () { trace.push('async disposer'); };
      }});
      Object.defineProperty(syncResource, Symbol.dispose, {get: function () {
        syncStack.disposeAsync();
        return function () { trace.push('sync disposer'); };
      }});
      check(asyncStack.use(asyncResource) === asyncResource, 'async getter reentry returns resource');
      check(syncStack.use(syncResource) === syncResource, 'sync fallback getter reentry returns resource');
      check(asyncStack.disposed && syncStack.disposed, 'getters disposed both stacks');
      Promise.all([asyncStack.disposeAsync(), syncStack.disposeAsync()]).then(function () {
        check(trace.length === 0, 'completed stacks do not retain reentrant registrations');
        print('async disposable stack getter reentry ok');
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "async disposable stack getter reentry ok\n"
    );
}

#[test]
fn async_disposable_stack_nullish_resources_await_only_when_needed() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], emptyStack = new AsyncDisposableStack(), nullStack = new AsyncDisposableStack();
      var emptyPromise = emptyStack.disposeAsync().then(function () { trace.push('empty'); });
      nullStack.use(null);
      nullStack.use(undefined);
      nullStack.use(null);
      var nullPromise = nullStack.disposeAsync().then(function () { trace.push('null'); });
      Promise.resolve().then(function () { trace.push('micro'); });
      Promise.all([emptyPromise, nullPromise]).then(function () {
        check(trace.join(',') === 'empty,micro,null', 'nullish resource awaits undefined once');
        var mixedTrace = [], mixed = new AsyncDisposableStack();
        mixed.use(undefined);
        mixed.defer(function () { mixedTrace.push('defer'); });
        var mixedPromise = mixed.disposeAsync().then(function () { mixedTrace.push('done'); });
        Promise.resolve().then(function () { mixedTrace.push('micro'); });
        return mixedPromise.then(function () {
          check(mixedTrace.join(',') === 'defer,micro,done', 'no extra await after another resource');
          var order = [], ordered = new AsyncDisposableStack();
          ordered.defer(function () { order.push('next'); });
          ordered.use(null);
          var orderedPromise = ordered.disposeAsync();
          order.push('after');
          return orderedPromise.then(function () {
            check(order.join(',') === 'next,after', 'null marker defers await until end');
            print('async disposable stack nullish await ok');
          });
        });
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "async disposable stack nullish await ok\n"
    );
}

#[test]
fn async_disposable_stack_nullish_await_state_moves_and_is_consumed_once() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], sourceStack = new AsyncDisposableStack();
      sourceStack.use(null);
      sourceStack.use(undefined);
      var movedStack = sourceStack.move();
      var sourceDone = sourceStack.disposeAsync().then(function () { trace.push('source'); });
      var movedDone = movedStack.disposeAsync().then(function () { trace.push('moved'); });
      Promise.resolve().then(function () { trace.push('micro'); });
      Promise.all([sourceDone, movedDone]).then(function () {
        check(trace.join(',') === 'source,micro,moved', 'move transfers one deferred await bit');

        var repeated = new AsyncDisposableStack(), repeatedTrace = [];
        repeated.use(null);
        repeated.use(undefined);
        var first = repeated.disposeAsync().then(function () { repeatedTrace.push('first'); });
        var second = repeated.disposeAsync().then(function () { repeatedTrace.push('second'); });
        Promise.resolve().then(function () { repeatedTrace.push('micro'); });
        return Promise.all([first, second]).then(function () {
          check(repeatedTrace.join(',') === 'second,micro,first',
            'already-disposed reentry does not reuse consumed await bit');
          var callbackStack = new AsyncDisposableStack(), callbackTrace = [], reentry;
          callbackStack.use(null);
          callbackStack.defer(function () {
            callbackTrace.push('dispose');
            reentry = callbackStack.disposeAsync();
          });
          var callbackDone = callbackStack.disposeAsync().then(function () { callbackTrace.push('first'); });
          callbackTrace.push('after');
          var reentryDone = reentry.then(function () { callbackTrace.push('reentry'); });
          Promise.resolve().then(function () { callbackTrace.push('micro'); });
          return Promise.all([callbackDone, reentryDone]).then(function () {
            check(callbackTrace.join(',') === 'dispose,after,reentry,micro,first',
              'callback reentry observes consumed nullish await bit');
            print('async disposable stack nullish state move and reentry ok');
          });
        });
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "async disposable stack nullish state move and reentry ok\n"
    );
}
