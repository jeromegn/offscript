use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn using_disposes_script_and_block_resources_in_lifo_order_with_captured_methods() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], reads = 0;
      var resource = {
        id: 'captured',
        get [Symbol.dispose]() {
          reads++;
          return function () { trace.push(this.id); };
        }
      };
      {
        using first = resource;
        resource[Symbol.dispose] = function () { trace.push('replacement'); };
        using nullResource = null;
        using undefinedResource = undefined;
        using second = { id: 'second', [Symbol.dispose]: function () { trace.push(this.id); } };
        check(first === resource && nullResource === null && undefinedResource === undefined,
          'bindings initialize to original values');
        check(reads === 1, 'dispose getter captured exactly once');
      }
      check(trace.join(',') === 'second,captured', 'block disposal is LIFO and calls captured method');
      {
        using scopeResource = { [Symbol.dispose]: function () { trace.push('scope'); print(trace.join(',')); } };
        check(trace.join(',') === 'second,captured', 'resource remains live to block exit');
        print(trace.join(','));
        scopeResource[Symbol.dispose] = function () { trace.push('replacement'); };
      }
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "second,captured\nsecond,captured,scope\n"
    );
}

#[test]
fn using_disposal_preserves_return_break_continue_and_suppresses_body_errors() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [];
      function returning() {
        using resource = { [Symbol.dispose]: function () { trace.push('return-dispose'); } };
        return 17;
      }
      check(returning() === 17, 'return value survives normal disposal');
      for (var i = 0; i < 4; i++) {
        {
          using resource = { [Symbol.dispose]: function () { trace.push('loop-' + i); } };
          if (i === 1) continue;
          if (i === 2) break;
          trace.push('body-' + i);
        }
      }
      check(trace.join(',') === 'return-dispose,body-0,loop-0,loop-1,loop-2',
        'actual trace=' + trace.join(','));

      var original = new Error('body'), firstCleanup = new Error('first cleanup');
      var secondCleanup = new Error('second cleanup'), thrown;
      try {
        {
          using first = { [Symbol.dispose]: function () { throw firstCleanup; } };
          using second = { [Symbol.dispose]: function () { throw secondCleanup; } };
          throw original;
        }
      } catch (error) { thrown = error; }
      check(thrown instanceof SuppressedError && thrown.error === firstCleanup &&
        thrown.suppressed instanceof SuppressedError &&
        thrown.suppressed.error === secondCleanup &&
        thrown.suppressed.suppressed === original,
        'disposer errors suppress earlier disposal and body throws in order');
      print('using runtime ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "using runtime ok\n"
    );
}

#[test]
fn using_contexts_validate_unsupported_syntax_and_compile_supported_loops() {
    for source in [
        "using x = null;",
        "function f(){ await using x = null; }",
        "switch (0) { case 0: using x = null; }",
        "function f(){ for (await using x of []) {} }",
    ] {
        assert!(
            compile_javascript(source).is_err(),
            "accepted unsupported source: {source}"
        );
    }
    for source in [
        "for (using x = null; false;) {}",
        "async function f(){ for await (await using x of []) {} }",
        "async function f(){ for await (using x of []) {} }",
    ] {
        compile_javascript(source).expect("resource-management loops are supported");
    }
}

#[test]
fn await_using_awaits_lifo_disposal_and_preserves_return_and_throw_completions() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], asyncReads = 0;
      async function returned() {
        await using first = { get [Symbol.asyncDispose]() {
          asyncReads++;
          return function () {
            trace.push('async-start');
            return Promise.resolve().then(function () { trace.push('async-end'); });
          };
        }};
        using second = { [Symbol.dispose]: function () {
          trace.push('sync');
          return { get then() { throw new Error('sync disposer result was observed'); } };
        }};
        for (var i = 0; i < 3; i++) {
          {
            await using iteration = { [Symbol.asyncDispose]: function () {
              trace.push('loop' + i); return Promise.resolve();
            }};
            if (i === 0) continue;
            if (i === 1) break;
            trace.push('unreachable');
          }
        }
        {
          await using nested = { [Symbol.asyncDispose]: async function () {
            await Promise.resolve(); trace.push('nested');
          }};
          trace.push('body');
        }
        check(trace.join(',') === 'loop0,loop1,body,nested',
          'break, continue and block disposal complete at scope exit: ' + trace.join(','));
        return 17;
      }
      var bodyError = {}, firstError = {}, secondError = {};
      async function throwing() {
        await using first = { [Symbol.asyncDispose]: function () { return Promise.reject(firstError); } };
        await using empty = undefined;
        using second = { [Symbol.dispose]: function () { throw secondError; } };
        throw bodyError;
      }
      async function nullish() {
        await using resource = undefined;
        nullishTrace.push('body');
      }
      async function invalidResource() { await using resource = 42; }
      var getterError = {};
      async function getterFailure() {
        await using resource = { get [Symbol.asyncDispose]() { throw getterError; } };
      }
      var registrationTrace = [];
      async function registrationFailure() {
        await using first = { [Symbol.asyncDispose]: function () {
          registrationTrace.push('first-disposed');
        }};
        await using second = { get [Symbol.asyncDispose]() { throw getterError; } };
      }
      var syncOnlyTrace = [], syncOnlyError = {};
      async function syncOnlyScope() {
        outer: {
          using resource = { [Symbol.dispose]: function () { syncOnlyTrace.push('disposed'); } };
          break outer;
          await using skipped = undefined;
        }
        syncOnlyTrace.push('after-block');
      }
      async function syncOnlyThrowingScope() {
        try {
          outer: {
            using resource = { [Symbol.dispose]: function () {
              syncOnlyTrace.push('throw-disposed'); throw syncOnlyError;
            }};
            break outer;
            await using skipped = undefined;
          }
        } catch (error) {
          check(error === syncOnlyError, 'sync-only disposal error is preserved');
          syncOnlyTrace.push('caught');
        }
        syncOnlyTrace.push('after-catch');
      }
      var syncOnlyPromise = syncOnlyScope();
      syncOnlyTrace.push('after-call');
      check(syncOnlyTrace.join(',') === 'disposed,after-block,after-call',
        'unreached await using does not suspend ordinary using cleanup: ' + syncOnlyTrace.join(','));
      syncOnlyPromise.then(function () { syncOnlyTrace.push('done'); });
      var syncOnlyThrowPromise = syncOnlyThrowingScope();
      syncOnlyTrace.push('after-throw-call');
      check(syncOnlyTrace.join(',') === 'disposed,after-block,after-call,throw-disposed,caught,after-catch,after-throw-call',
        'sync disposal errors propagate before the async function returns: ' + syncOnlyTrace.join(','));
      syncOnlyThrowPromise.then(function () { syncOnlyTrace.push('throw-done'); });
      var syncRegistrationTrace = [];
      async function syncRegistrationFailure() {
        using prior = { [Symbol.dispose]: function () { syncRegistrationTrace.push('disposed'); } };
        await using failing = { get [Symbol.asyncDispose]() { throw getterError; } };
      }
      var syncRegistrationPromise = syncRegistrationFailure();
      syncRegistrationTrace.push('after-call');
      check(syncRegistrationTrace.join(',') === 'disposed,after-call',
        'registration failure synchronously disposes prior sync resources');
      syncRegistrationPromise.then(function () { throw new Error('expected sync registration failure'); }, function (error) {
        check(error === getterError, 'sync registration failure remains the rejection reason');
      });
      var nullishOrderTrace = [];
      async function syncBeforeNullishAwait() {
        using sync = { [Symbol.dispose]: function () { nullishOrderTrace.push('sync-after-await'); } };
        await using empty = undefined;
        nullishOrderTrace.push('body-a');
      }
      async function nullishBeforeSync() {
        await using empty = undefined;
        using sync = { [Symbol.dispose]: function () { nullishOrderTrace.push('sync-before-await'); } };
        nullishOrderTrace.push('body-b');
      }
      var orderA = syncBeforeNullishAwait();
      nullishOrderTrace.push('call-a');
      check(nullishOrderTrace.join(',') === 'body-a,call-a',
        'nullish resource awaits before an earlier sync resource: ' + nullishOrderTrace.join(','));
      orderA.then(function () { nullishOrderTrace.push('done-a'); });
      var orderB = nullishBeforeSync();
      nullishOrderTrace.push('call-b');
      check(nullishOrderTrace.join(',') === 'body-a,call-a,body-b,sync-before-await,call-b',
        'sync resource remains before a later nullish await: ' + nullishOrderTrace.join(','));
      orderB.then(function () { nullishOrderTrace.push('done-b'); });
      var asyncAfterNullishTrace = [];
      async function asyncAfterNullish() {
        await using asyncResource = { [Symbol.asyncDispose]: function () {
          asyncAfterNullishTrace.push('dispose-start');
          return Promise.resolve().then(function () { asyncAfterNullishTrace.push('dispose-end'); });
        }};
        await using empty = undefined;
        asyncAfterNullishTrace.push('body');
      }
      var asyncAfterNullishPromise = asyncAfterNullish();
      asyncAfterNullishTrace.push('call');
      check(asyncAfterNullishTrace.join(',') === 'body,dispose-start,call',
        'nullish marker above an async resource does not delay its invocation: ' + asyncAfterNullishTrace.join(','));
      asyncAfterNullishPromise.then(function () { asyncAfterNullishTrace.push('done'); });
      async function multipleNullishAndSync() {
        await using firstEmpty = undefined;
        using sync = { [Symbol.dispose]: function () {
          nullishOrderTrace.push('middle-sync');
          Promise.resolve().then(function () {
            Promise.resolve().then(function () { nullishOrderTrace.push('sync-deep-job'); });
          });
        }};
        await using secondEmpty = undefined;
        nullishOrderTrace.push('body-c');
      }
      var multipleEmpty = multipleNullishAndSync();
      nullishOrderTrace.push('call-c');
      check(nullishOrderTrace.slice(-2).join(',') === 'body-c,call-c',
        'multiple nullish resources defer scope completion');
      multipleEmpty.then(function () { nullishOrderTrace.push('done-c'); });
      var interleavedTrace = [];
      async function interleavedResources() {
        using firstSync = { [Symbol.dispose]: function () { interleavedTrace.push('first-sync'); } };
        await using firstEmpty = undefined;
        using secondSync = { [Symbol.dispose]: function () {
          interleavedTrace.push('second-sync');
          Promise.resolve().then(function () {
            Promise.resolve().then(function () { interleavedTrace.push('between-syncs'); });
          });
        }};
        await using secondEmpty = undefined;
        interleavedTrace.push('body');
      }
      var interleavedPromise = interleavedResources();
      interleavedTrace.push('call');
      check(interleavedTrace.join(',') === 'body,call',
        'interleaved nullish resources suspend only at sync boundaries');
      interleavedPromise.then(function () { interleavedTrace.push('done'); });
      var nullishTrace = [];
      var nullishPromise = nullish();
      nullishTrace.push('after');
      check(nullishTrace.join(',') === 'body,after',
        'nullish await using defers completion: ' + nullishTrace.join(','));
      nullishPromise.then(function () { nullishTrace.push('done'); });
      returned().then(function (value) {
        check(value === 17, 'return survives awaited cleanup');
        check(asyncReads === 1, 'async disposal getter captured once');
        check(nullishTrace.join(',') === 'body,after,done', 'nullish resource awaits undefined');
        check(trace.join(',') === 'loop0,loop1,body,nested,sync,async-start,async-end',
          'mixed resources dispose in reverse order and await each: ' + trace.join(','));
        check(syncOnlyTrace.join(',') === 'disposed,after-block,after-call,throw-disposed,caught,after-catch,after-throw-call,done,throw-done',
          'ordinary using scopes finish before later promise jobs: ' + syncOnlyTrace.join(','));
        check(nullishOrderTrace.slice(0, 5).join(',') ===
          'body-a,call-a,body-b,sync-before-await,call-b',
          'nullish and sync resource order remains observable');
        check(nullishOrderTrace.indexOf('sync-deep-job') < nullishOrderTrace.indexOf('done-c'),
          'nullish resources separated by a sync resource await at its boundaries');
        check(interleavedTrace.join(',') ===
          'body,call,second-sync,first-sync,between-syncs,done',
          'interleaved nullish resources await separately before sync disposers: ' + interleavedTrace.join(','));
        check(asyncAfterNullishTrace.join(',') === 'body,dispose-start,call,dispose-end,done',
          'async disposal follows nullish and completes before function resolution: ' + asyncAfterNullishTrace.join(','));
        return throwing().then(function () { throw new Error('expected body rejection'); }, function (error) {
          check(error instanceof SuppressedError && error.error === firstError &&
            error.suppressed instanceof SuppressedError &&
            error.suppressed.error === secondError && error.suppressed.suppressed === bodyError,
            'cleanup rejections suppress prior cleanup and body throw');
          return invalidResource().then(function () { throw new Error('expected invalid resource rejection'); }, function (error) {
            check(error instanceof TypeError, 'invalid resource method rejects async function');
            return getterFailure().then(function () { throw new Error('expected method getter rejection'); }, function (error) {
              check(error === getterError, 'method getter failure propagates from registration');
              return registrationFailure().then(function () { throw new Error('expected registration failure'); }, function (error) {
                check(error === getterError && registrationTrace.join(',') === 'first-disposed',
                  'prior resources dispose after later registration failure');
                print('await using runtime ok');
              });
            });
          });
        });
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "await using runtime ok\n"
    );
}

#[test]
fn consecutive_nullish_await_using_defers_once_at_scope_exit() {
    let source = r#"
      var trace = [];
      Promise.resolve().then(function () {
        trace.push('job1');
        Promise.resolve().then(function () { trace.push('job2'); });
      });
      async function run() {
        {
          await using first = undefined;
          await using second = undefined;
        }
        trace.push('after-block');
      }
      var promise = run();
      trace.push('call');
      promise.then(function () {
        trace.push('done');
        check(trace.indexOf('after-block') < trace.indexOf('job2'),
          'consecutive nullish resources coalesce the deferred await: ' + trace.join(','));
        print(trace.join(','));
      });
      function check(value, message) { if (!value) throw new Error(message); }
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "call,job1,after-block,job2,done\n"
    );
}

#[test]
fn ordinary_and_using_await_job_order_diagnostic() {
    let source = r#"
      var ordinary = [], usingTrace = [];
      Promise.resolve().then(function () {
        ordinary.push('job1');
        Promise.resolve().then(function () { ordinary.push('job2'); });
      });
      async function ordinaryAwait() {
        { await undefined; }
        ordinary.push('after-block');
      }
      var ordinaryPromise = ordinaryAwait();
      ordinary.push('call');
      ordinaryPromise.then(function () {
        ordinary.push('done');
        print('ordinary=' + ordinary.join(','));
      });

      Promise.resolve().then(function () {
        usingTrace.push('job1');
        Promise.resolve().then(function () { usingTrace.push('job2'); });
      });
      async function nullishAwaitUsing() {
        {
          await using first = undefined;
          await using second = undefined;
        }
        usingTrace.push('after-block');
      }
      var usingPromise = nullishAwaitUsing();
      usingTrace.push('call');
      usingPromise.then(function () {
        usingTrace.push('done');
        print('using=' + usingTrace.join(','));
      });
    "#;
    let output = execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap();
    println!("{output}");
    assert!(output.contains("ordinary="));
    assert!(output.contains("using="));
}

#[test]
fn using_for_of_disposes_each_iteration_before_next_and_captures_fresh_bindings() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], closures = [];
      var iterable = [0, 1, 2].map(function (id) {
        return { id: id, [Symbol.dispose]: function () { trace.push('dispose' + this.id); } };
      });
      var index = 0;
      var iterableWithTrace = {
        [Symbol.iterator]: function () {
          return {
            next: function () {
              trace.push('next' + index);
              return index < iterable.length
                ? { value: iterable[index++], done: false }
                : { value: undefined, done: true };
            }
          };
        }
      };
      for (using resource of iterableWithTrace) {
        closures.push(function () { return resource.id; });
        trace.push('body' + resource.id);
      }
      check(trace.join(',') === 'next0,body0,dispose0,next1,body1,dispose1,next2,body2,dispose2,next3',
        'each resource is disposed at its iteration boundary: ' + trace.join(','));
      check(closures.map(function (get) { return get(); }).join(',') === '0,1,2',
        'each closure captures its own iteration binding');
      print('using for-of iteration scopes ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "using for-of iteration scopes ok\n"
    );
}

#[test]
fn await_using_for_of_awaits_each_iteration_and_captures_fresh_bindings() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], closures = [], index = 0;
      var iterable = {
        [Symbol.iterator]: function () {
          return { next: function () {
            trace.push('next' + index);
            return index < 3
              ? { value: { id: index++, [Symbol.asyncDispose]: function () {
                  var id = this.id;
                  trace.push('start' + id);
                  return Promise.resolve().then(function () { trace.push('end' + id); });
                } }, done: false }
              : { value: undefined, done: true };
          } };
        }
      };
      async function run() {
        for (await using resource of iterable) {
          using syncResource = { [Symbol.dispose]: function () { trace.push('sync' + resource.id); } };
          closures.push(function () { return resource.id; });
          trace.push('body' + resource.id);
        }
        check(closures.map(function (get) { return get(); }).join(',') === '0,1,2',
          'each iteration captures its own binding');
        check(trace.join(',') === 'next0,body0,sync0,start0,end0,next1,body1,sync1,start1,end1,next2,body2,sync2,start2,end2,next3',
          'awaited disposal completes before requesting the next value: ' + trace.join(','));
        print('await using for-of iteration scopes ok');
      }
      run();
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "await using for-of iteration scopes ok\n"
    );
}

#[test]
fn await_using_for_of_disposes_before_continue_break_return_and_iterator_close() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], index = 0;
      function iterable() {
        index = 0;
        return { [Symbol.iterator]: function () { return {
          next: function () {
            trace.push('next' + index);
            return index < 3
              ? { value: { id: index++, [Symbol.asyncDispose]: function () {
                  var id = this.id;
                  trace.push('dispose' + id);
                  return Promise.resolve();
                } }, done: false }
              : { value: undefined, done: true };
          },
          return: function () { trace.push('return'); return {}; }
        }; } };
      }
      async function run() {
        for (await using resource of iterable()) {
          if (resource.id === 0) continue;
          break;
        }
        check(trace.join(',') === 'next0,dispose0,next1,dispose1,return',
          'continue/break dispose before next/close: ' + trace.join(','));
        trace.length = 0;
        async function returnFromLoop() {
          for (await using resource of iterable()) return 42;
        }
        check(await returnFromLoop() === 42, 'return value survives awaited disposal');
        check(trace.join(',') === 'next0,dispose0,return',
          'return disposes before IteratorClose: ' + trace.join(','));
        print('await using for-of abrupt completions ok');
      }
      run();
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "await using for-of abrupt completions ok\n"
    );
}

#[test]
fn await_using_for_of_suppresses_body_errors_before_iterator_close() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], bodyError = new Error('body'), disposeError = new Error('dispose');
      var closeError = new Error('close');
      var iterable = { [Symbol.iterator]: function () { return {
        next: function () { trace.push('next'); return { value: {
          [Symbol.asyncDispose]: function () {
            trace.push('dispose');
            return Promise.reject(disposeError);
          }
        }, done: false }; },
        return: function () { trace.push('return'); throw closeError; }
      }; } };
      async function run() {
        var caught;
        try {
          for (await using resource of iterable) {
            trace.push('body');
            throw bodyError;
          }
        } catch (error) { caught = error; }
        check(trace.join(',') === 'next,body,dispose,return',
          'awaited disposal precedes IteratorClose: ' + trace.join(','));
        check(caught instanceof SuppressedError && caught.error === disposeError &&
          caught.suppressed === bodyError,
          'disposal rejection suppresses the body throw and wins over IteratorClose error');
        print('await using for-of suppression ok');
      }
      run();
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "await using for-of suppression ok\n"
    );
}

#[test]
fn using_for_of_disposes_on_continue_break_and_return() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [];
      function makeIterable() {
        var index = 0;
        return {
          [Symbol.iterator]: function () {
            return {
              next: function () {
                trace.push('next' + index);
                return index < 3
                  ? { value: { id: index++, [Symbol.dispose]: function () { trace.push('dispose' + this.id); } }, done: false }
                  : { value: undefined, done: true };
              },
              return: function () { trace.push('return'); return {}; }
            };
          }
        };
      }
      for (using resource of makeIterable()) {
        trace.push('body' + resource.id);
        if (resource.id === 0) continue;
        break;
      }
      check(trace.join(',') === 'next0,body0,dispose0,next1,body1,dispose1,return',
        'continue and break dispose before advancing/closing: ' + trace.join(','));
      trace.length = 0;
      function returnFromLoop() {
        for (using resource of makeIterable()) {
          trace.push('body' + resource.id);
          return 42;
        }
      }
      check(returnFromLoop() === 42, 'return value survives loop disposal');
      check(trace.join(',') === 'next0,body0,dispose0,return',
        'return disposes before IteratorClose: ' + trace.join(','));
      print('using for-of abrupt completions ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "using for-of abrupt completions ok\n"
    );
}

#[test]
fn using_for_of_disposes_before_iterator_close_and_suppresses_abrupt_completion() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], bodyError = new Error('body'), disposeError = new Error('dispose');
      var closeError = new Error('close');
      var iterable = {
        [Symbol.iterator]: function () {
          return {
            next: function () {
              trace.push('next');
              return { value: { [Symbol.dispose]: function () { trace.push('dispose'); throw disposeError; } }, done: false };
            },
            return: function () { trace.push('return'); throw closeError; }
          };
        }
      };
      var caught;
      try {
        for (using resource of iterable) {
          trace.push('body');
          throw bodyError;
        }
      } catch (error) { caught = error; }
      check(trace.join(',') === 'next,body,dispose,return',
        'dispose precedes IteratorClose: ' + trace.join(','));
      check(caught instanceof SuppressedError && caught.error === disposeError &&
        caught.suppressed === bodyError,
        'disposer error suppresses body throw and wins over iterator return error');
      print('using for-of abrupt ordering ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "using for-of abrupt ordering ok\n"
    );
}

#[test]
fn using_for_of_labeled_exits_dispose_nested_scopes_inside_out() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [];
      var index = 0;
      var iterable = {
        [Symbol.iterator]: function () {
          return {
            next: function () {
              trace.push('next' + index);
              return index < 2
                ? { value: { id: index++, [Symbol.dispose]: function () { trace.push('outer' + this.id); } }, done: false }
                : { value: undefined, done: true };
            },
            return: function () { trace.push('return'); return {}; }
          };
        }
      };
      outerLoop: for (using outer of iterable) {
        {
          using inner = { id: outer.id, [Symbol.dispose]: function () { trace.push('inner' + this.id); } };
          trace.push('body' + outer.id);
          if (outer.id === 0) continue outerLoop;
          break outerLoop;
        }
      }
      check(trace.join(',') === 'next0,body0,inner0,outer0,next1,body1,inner1,outer1,return',
        'nested scopes dispose inside out before labeled control flow: ' + trace.join(','));
      print('using for-of labeled exits ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "using for-of labeled exits ok\n"
    );
}

#[test]
fn using_for_of_registration_failure_disposes_prior_items_before_iterator_close() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var trace = [], index = 0;
      var iterable = {
        [Symbol.iterator]: function () {
          return {
            next: function () {
              trace.push('next' + index);
              if (index++ === 0) {
                return { value: { [Symbol.dispose]: function () { trace.push('dispose0'); } }, done: false };
              }
              return { value: 1, done: false };
            },
            return: function () { trace.push('return'); return {}; }
          };
        }
      };
      var caught;
      try {
        for (using resource of iterable) trace.push('body');
      } catch (error) { caught = error; }
      check(caught instanceof TypeError, 'non-object iteration value is rejected');
      check(trace.join(',') === 'next0,body,dispose0,next1,return',
        'registered items dispose before closing after registration failure: ' + trace.join(','));
      print('using for-of registration failure ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "using for-of registration failure ok\n"
    );
}

#[test]
fn using_rejects_primitive_resources_before_dispose_method_lookup() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      var getterReads = 0, cleanupCalls = 0;
      Object.defineProperty(Number.prototype, Symbol.dispose, {
        configurable: true,
        get: function () { getterReads++; return function () {}; }
      });
      try {
        {
          using earlier = { [Symbol.dispose]: function () { cleanupCalls++; } };
          using primitive = 1;
        }
        throw new Error('primitive resource was accepted');
      } catch (error) {
        check(error instanceof TypeError, 'primitive resource throws TypeError');
      }
      check(getterReads === 0, 'primitive rejected before reading inherited dispose getter');
      check(cleanupCalls === 1, 'prior registered resources dispose on initializer failure');
      print('using primitive rejection ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "using primitive rejection ok\n"
    );
}

#[test]
fn using_identifier_followed_by_newline_is_not_a_using_declaration() {
    let source = r#"
      var using, let;
      {
        using
        let = "irrelevant initializer";
        if (typeof let !== "string") throw new Error('let assignment failed');
      }
      print('using newline disambiguation ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "using newline disambiguation ok\n"
    );
}

#[test]
fn using_of_of_for_head_is_an_identifier_and_iterable_expression() {
    let source = r#"
      var using, of = [[9], [8], [7]], result = [];
      for (using of of [0, 1, 2]) result.push(using);
      if (result.length !== 1 || result[0] !== 7) {
        throw new Error('using/of disambiguation failed: ' + result.join(','));
      }
      print('using of of disambiguation ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "using of of disambiguation ok\n"
    );
}
