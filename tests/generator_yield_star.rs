use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn generator_yield_star_accepts_in_operator_in_assignment_expression_target() {
    let source = r#"
      var obj = Object.create({ hit: true });
      var value;
      Boolean.prototype[Symbol.iterator] = function* () { yield this.valueOf(); };
      function* g() {
        value = yield * 'hit' in obj;
        value = yield * 'miss' in obj;
      }
      var iter = g();
      var first = iter.next('first');
      if (first.done || first.value !== true || value !== undefined) throw new Error('first relational target');
      var second = iter.next('second');
      if (second.done || second.value !== false || value !== undefined) throw new Error('second relational target');
      var final = iter.next('third');
      if (!final.done || final.value !== undefined || value !== undefined) throw new Error('yield star completion');
      console.log('yield star relational target ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star relational target ok\n"
    );
}

#[test]
fn generator_yield_star_can_resume_a_second_delegate_in_the_same_function() {
    let source = r#"
      function* g() {
        yield* [1];
        yield* [2];
      }
      var iter = g();
      var first = iter.next();
      var second = iter.next();
      var third = iter.next();
      if (first.done || first.value !== 1) throw new Error('first delegated yield');
      if (second.done || second.value !== 2) throw new Error('second delegated yield');
      if (!third.done || third.value !== undefined) throw new Error('delegated completion');
      console.log('sequential yield star ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "sequential yield star ok\n"
    );
}

#[test]
fn generator_yield_star_forwards_throw_and_closes_missing_throw_method() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var throwCount = 0;
      var returnCount = 0;
      var caught;
      var spyResult = {
        next: function() { return { done: false }; }
      };
      Object.defineProperty(spyResult, 'throw', {
        get: function() { throwCount++; }
      });
      Object.defineProperty(spyResult, 'return', {
        get: function() { returnCount++; }
      });
      var badIter = { [Symbol.iterator]: function() { return spyResult; } };
      function* g() {
        try { yield* badIter; }
        catch (error) { caught = error; }
      }
      var iter = g();
      var first = iter.next();
      check(first.value === undefined && first.done === false, 'delegate value is yielded');
      iter.throw();
      check(throwCount === 1, 'throw method is read once');
      check(returnCount === 1, 'return method is read once after missing throw');
      check(caught && caught.constructor === TypeError, 'missing throw method produces TypeError');
      console.log('yield star missing throw cleanup ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star missing throw cleanup ok\n"
    );
}

#[test]
fn generator_yield_star_forwards_next_and_returns_delegate_completion_value() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      var received;
      var firstStep;
      var iterator = {
        next: function(value) {
          received = value;
          return received === undefined
            ? (firstStep = { done: false, value: 'pause' })
            : { done: true, value: 'complete:' + received };
        }
      };
      var iterable = { [Symbol.iterator]: function() { return iterator; } };
      function* g() { return yield* iterable; }
      var outer = g();
      var first = outer.next();
      check(first === firstStep && first.value === 'pause', 'delegate result object is yielded intact');
      var result = outer.next('resume');
      check(received === 'resume', 'resume value is forwarded to delegate next');
      check(result.done && result.value === 'complete:resume', 'delegate completion value is returned');
      console.log('yield star next forwarding ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star next forwarding ok\n"
    );
}

#[test]
fn generator_yield_star_forwards_throw_to_delegate_with_receiver() {
    let source = r#"
      var receiver;
      var thrown;
      var iterator = {
        next: function() { return { done: false, value: 'pause' }; },
        throw: function(error) {
          receiver = this;
          thrown = error;
          return { done: true, value: 'handled' };
        }
      };
      var iterable = { [Symbol.iterator]: function() { return iterator; } };
      function* g() { return yield* iterable; }
      var outer = g();
      outer.next();
      var injected = {};
      var result = outer.throw(injected);
      if (receiver !== iterator || thrown !== injected || !result.done || result.value !== 'handled') {
        throw new Error('delegate throw forwarding or receiver');
      }
      console.log('yield star throw forwarding ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star throw forwarding ok\n"
    );
}

#[test]
fn generator_yield_star_returns_exact_throw_result_without_reading_value() {
    let source = r#"
      var valueReads = 0;
      var nextCalls = 0;
      var throwResult;
      var iterator = {
        next: function() {
          nextCalls++;
          return nextCalls === 1
            ? { done: false, value: 'pause' }
            : { done: false, value: 'from next' };
        },
        throw: function() {
          throwResult = { done: false, get value() { valueReads++; throw new Error('must not read'); } };
          return throwResult;
        }
      };
      var iterable = { [Symbol.iterator]: function() { return iterator; } };
      function* g() { yield* iterable; }
      var outer = g();
      outer.next();
      var result = outer.throw('injected');
      if (result !== throwResult || valueReads !== 0 || nextCalls !== 1) {
        throw new Error('non-done throw result must be returned exactly');
      }
      console.log('yield star throw result identity ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star throw result identity ok\n"
    );
}

#[test]
fn nested_generator_yield_star_preserves_delegate_results_and_completion() {
    let source = r#"
      var firstResult;
      var calls = 0;
      var iterator = {
        next: function() {
          calls++;
          return calls === 1
            ? (firstResult = { done: false, value: 'nested pause' })
            : { done: true, value: 'nested completion' };
        }
      };
      var iterable = { [Symbol.iterator]: function() { return iterator; } };
      function* inner() { return yield* iterable; }
      function* outer() { return yield* inner(); }
      var delegated = outer();
      var result = delegated.next();
      if (result !== firstResult) throw new Error('nested delegation must preserve result identity');
      var final = delegated.next();
      if (!final.done || final.value !== 'nested completion') throw new Error('nested completion value');
      console.log('nested yield star ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "nested yield star ok\n"
    );
}

#[test]
fn generator_yield_star_propagates_done_getter_errors() {
    let source = r#"
      var doneError = {};
      var caught;
      var iterator = {
        next: function() {
          return { get done() { throw doneError; } };
        }
      };
      var iterable = { [Symbol.iterator]: function() { return iterator; } };
      function* g() {
        try { yield* iterable; }
        catch (error) { caught = error; }
      }
      var outer = g();
      var result = outer.next();
      if (!result.done || caught !== doneError) throw new Error('done getter error must propagate');
      console.log('yield star done getter error ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star done getter error ok\n"
    );
}

#[test]
fn generator_yield_star_uses_inherited_methods_and_rejects_noncallable_throw() {
    let source = r#"
      var receiver;
      var firstResult = { done: false, value: 'pause' };
      var inheritedReturnResult = { done: false, value: 'cleanup' };
      var iteratorPrototype = {
        next: function() { return firstResult; },
        throw: function(value) {
          receiver = this;
          return { done: true, value: value };
        },
        return: function() {
          receiver = this;
          return inheritedReturnResult;
        }
      };
      var iterator = Object.create(iteratorPrototype);
      var iterable = { [Symbol.iterator]: function() { return iterator; } };
      function* inherited() { return yield* iterable; }
      var outer = inherited();
      if (outer.next() !== firstResult) throw new Error('inherited next result identity');
      var injected = {};
      var handled = outer.throw(injected);
      if (receiver !== iterator || !handled.done || handled.value !== injected) {
        throw new Error('inherited throw method receiver and completion');
      }
      var returnOuter = inherited();
      returnOuter.next();
      if (returnOuter.return('stop') !== inheritedReturnResult || receiver !== iterator) {
        throw new Error('inherited return method receiver and result identity');
      }

      var returnCalls = 0;
      var invalidIterator = {
        next: function() { return { done: false }; },
        throw: 1,
        return: function() { returnCalls++; return {}; }
      };
      var invalidIterable = { [Symbol.iterator]: function() { return invalidIterator; } };
      var caught;
      function* invalid() {
        try { yield* invalidIterable; }
        catch (error) { caught = error; }
      }
      var invalidOuter = invalid();
      invalidOuter.next();
      var finished = invalidOuter.throw('injected');
      if (!finished.done || !caught || caught.constructor !== TypeError || returnCalls !== 0) {
        throw new Error('noncallable inherited throw must fail before close');
      }
      console.log('yield star inherited and callable checks ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star inherited and callable checks ok\n"
    );
}

#[test]
fn generator_yield_star_propagates_throw_call_errors_and_validates_results() {
    let source = r#"
      function run(throwMethod) {
        var iterator = {
          next: function() { return { done: false }; },
          throw: throwMethod
        };
        var iterable = { [Symbol.iterator]: function() { return iterator; } };
        var caught;
        function* g() {
          try { yield* iterable; }
          catch (error) { caught = error; }
        }
        var outer = g();
        outer.next();
        outer.throw('injected');
        return caught;
      }
      var callError = {};
      if (run(function() { throw callError; }) !== callError) {
        throw new Error('delegate throw invocation error must propagate');
      }
      var nonObject = run(function() { return 1; });
      if (!nonObject || nonObject.constructor !== TypeError) {
        throw new Error('delegate throw result must be an object');
      }
      console.log('yield star throw call validation ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star throw call validation ok\n"
    );
}

#[test]
fn generator_yield_star_forwards_return_and_preserves_outer_return_value() {
    let source = r#"
      var receiver;
      var returned;
      var nextCalls = 0;
      var cleanupResult;
      var iterator = {
        next: function() {
          nextCalls++;
          return nextCalls === 1
            ? { done: false, value: 'pause' }
            : { done: true, value: 'delegate return' };
        },
        return: function(value) {
          receiver = this;
          returned = value;
          return nextCalls === 1
            ? (cleanupResult = { done: false, value: 'cleanup pause' })
            : { done: true, value: 'delegate return' };
        }
      };
      var iterable = { [Symbol.iterator]: function() { return iterator; } };
      function* g() { return yield* iterable; }
      var outer = g();
      outer.next();
      var injected = {};
      var cleanup = outer.return(injected);
      if (receiver !== iterator || returned !== injected || cleanup !== cleanupResult || cleanup.value !== 'cleanup pause' || cleanup.done) {
        throw new Error('delegate return forwarding or receiver');
      }
      var completed = outer.next();
      if (!completed.done || completed.value !== 'delegate return') {
        throw new Error('delegate return completion value');
      }
      console.log('yield star return forwarding ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star return forwarding ok\n"
    );
}

#[test]
fn generator_yield_star_missing_return_propagates_original_return() {
    let source = r#"
      var nextCalls = 0;
      var iterator = {
        next: function() { nextCalls++; return { done: false, value: 'pause' }; }
      };
      var iterable = { [Symbol.iterator]: function() { return iterator; } };
      function* g() { yield* iterable; }
      var outer = g();
      outer.next();
      var injected = {};
      var result = outer.return(injected);
      if (!result.done || result.value !== injected || nextCalls !== 1) {
        throw new Error('missing delegate return propagates without another next');
      }
      console.log('yield star missing return ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star missing return ok\n"
    );
}

#[test]
fn generator_yield_star_close_error_replaces_missing_throw_type_error() {
    let source = r#"
      var closeError = {};
      var caught;
      var iterator = { next: function() { return { done: false }; } };
      Object.defineProperty(iterator, 'return', {
        get: function() { throw closeError; }
      });
      var iterable = { [Symbol.iterator]: function() { return iterator; } };
      function* g() {
        try { yield* iterable; }
        catch (error) { caught = error; }
      }
      var outer = g();
      outer.next();
      outer.throw('injected');
      if (caught !== closeError) throw new Error('IteratorClose getter error must win');
      console.log('yield star close error precedence ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star close error precedence ok\n"
    );
}

#[test]
fn generator_yield_star_throw_lookup_error_does_not_close_delegate() {
    let source = r#"
      var throwError = {};
      var returnCalls = 0;
      var iterator = { next: function() { return { done: false }; } };
      Object.defineProperty(iterator, 'throw', {
        get: function() { throw throwError; }
      });
      iterator.return = function() { returnCalls++; return {}; };
      var iterable = { [Symbol.iterator]: function() { return iterator; } };
      var caught;
      function* g() {
        try { yield* iterable; }
        catch (error) { caught = error; }
      }
      var outer = g();
      outer.next();
      outer.throw('injected');
      if (caught !== throwError || returnCalls !== 0) {
        throw new Error('throw getter abrupt completion must bypass IteratorClose');
      }
      console.log('yield star throw lookup error ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star throw lookup error ok\n"
    );
}

#[test]
fn generator_yield_star_missing_throw_validates_iterator_close_results() {
    let source = r#"
      function run(iterator) {
        var iterable = { [Symbol.iterator]: function() { return iterator; } };
        var caught;
        function* g() {
          try { yield* iterable; }
          catch (error) { caught = error; }
        }
        var outer = g();
        outer.next();
        outer.throw('injected');
        return caught;
      }

      var invocationError = {};
      var thrownReturn = { next: function() { return { done: false }; }, return: function() { throw invocationError; } };
      if (run(thrownReturn) !== invocationError) throw new Error('return invocation error precedence');

      var calls = 0;
      var receiver;
      var argumentCount;
      var primitiveReturn = {
        next: function() { return { done: false }; },
        return: function() { calls++; receiver = this; argumentCount = arguments.length; return 1; }
      };
      var caught = run(primitiveReturn);
      if (!caught || caught.constructor !== TypeError || calls !== 1 || receiver !== primitiveReturn || argumentCount !== 0) {
        throw new Error('IteratorClose must validate result and call with no arguments');
      }
      console.log('yield star IteratorClose validation ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "yield star IteratorClose validation ok\n"
    );
}
