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
        "for (using x of []) {}",
    ] {
        assert!(compile_javascript(source).is_err(), "accepted unsupported source: {source}");
    }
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
