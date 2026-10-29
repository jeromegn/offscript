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
fn unsupported_using_contexts_fail_compilation() {
    for source in [
        "using x = null;",
        "async function f(){ await using x = null; }",
        "switch (0) { case 0: using x = null; }",
        "for (using x = null; false;) {}",
        "async function f(){ for await (using x of []) {} }",
    ] {
        assert!(compile_javascript(source).is_err(), "accepted unsupported source: {source}");
    }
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
