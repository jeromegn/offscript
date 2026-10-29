use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn generator_resumes_inside_nested_for_loops_and_runs_finally_once() {
    let source = r#"
      function* values() {
        var finalized = 0;
        try {
          for (var outer = 0; outer < 2; outer++) {
            for (var inner = 0; inner < 3; inner++) {
              if (inner === 1) continue;
              yield outer * 10 + inner;
              if (outer === 1 && inner === 2) break;
            }
          }
        } finally {
          finalized++;
        }
        yield finalized;
      }
      var iterator = values();
      var first = iterator.next();
      var second = iterator.next();
      var third = iterator.next();
      var fourth = iterator.next();
      var fifth = iterator.next();
      var sixth = iterator.next();
      if (first.value !== 0 || second.value !== 2 || third.value !== 10 ||
          fourth.value !== 12 || fifth.value !== 1 || fifth.done ||
          !sixth.done || sixth.value !== undefined) {
        throw new Error('loop continuation sequence');
      }
      console.log('generator loop continuation ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator loop continuation ok\n"
    );
}

#[test]
fn generator_can_throw_after_resuming_from_yield() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      function* values() {
        yield 1;
        throw new Error('after resume');
      }

      var iterator = values();
      var generatorPrototype = Object.getPrototypeOf(iterator);
      while (Object.getOwnPropertyDescriptor(generatorPrototype, 'next') === undefined) {
        generatorPrototype = Object.getPrototypeOf(generatorPrototype);
      }
      var nextMethod = generatorPrototype.next;
      var nextMethodDescriptor = Object.getOwnPropertyDescriptor(generatorPrototype, 'next');
      check(nextMethodDescriptor.writable && !nextMethodDescriptor.enumerable && nextMethodDescriptor.configurable, 'next method descriptor');
      check(nextMethod.name === 'next' && nextMethod.length === 1, 'next function name and length');
      var nameDescriptor = Object.getOwnPropertyDescriptor(nextMethod, 'name');
      var lengthDescriptor = Object.getOwnPropertyDescriptor(nextMethod, 'length');
      check(!nameDescriptor.writable && !nameDescriptor.enumerable && nameDescriptor.configurable, 'next name descriptor');
      check(!lengthDescriptor.writable && !lengthDescriptor.enumerable && lengthDescriptor.configurable, 'next length descriptor');

      var invalidObjectReceiver = false;
      try { nextMethod.call({}); } catch (error) { invalidObjectReceiver = error.name === 'TypeError'; }
      check(invalidObjectReceiver, 'next rejects ordinary object receivers');
      var invalidNullReceiver = false;
      try { nextMethod.call(null); } catch (error) { invalidNullReceiver = error.name === 'TypeError'; }
      check(invalidNullReceiver, 'next rejects null receivers');
      var constructorRejected = false;
      try { new nextMethod(); } catch (error) { constructorRejected = error.name === 'TypeError'; }
      check(constructorRejected, 'next is not constructible');

      var first = iterator.next();
      check(first.value === 1 && first.done === false, 'first next suspends at yield');

      var threw = false;
      try {
        iterator.next();
      } catch (error) {
        threw = error.message === 'after resume';
      }
      check(threw, 'the resumed body throws its original error');

      var completed = iterator.next();
      check(completed.value === undefined && completed.done === true, 'throw completes the generator');
      var stillCompleted = iterator.next();
      check(stillCompleted.value === undefined && stillCompleted.done === true, 'later next calls stay completed');

      var finallyRuns = 0;
      function* valuesWithFinally() {
        try {
          yield 2;
          throw new Error('through finally');
        } finally {
          finallyRuns++;
        }
      }
      var finalizerIterator = valuesWithFinally();
      check(finalizerIterator.next().value === 2, 'finally generator suspends at yield');
      var finalizerThrow = false;
      try {
        finalizerIterator.next();
      } catch (error) {
        finalizerThrow = error.message === 'through finally';
      }
      check(finalizerThrow && finallyRuns === 1, 'resumed throw runs finally once');
      check(finalizerIterator.next().done === true && finallyRuns === 1, 'finally generator stays completed');

      function* finallyOverridesThrow() {
        try {
          yield 3;
          throw new Error('body error');
        } finally {
          return 4;
        }
      }
      var overrideIterator = finallyOverridesThrow();
      check(overrideIterator.next().value === 3, 'override generator suspends');
      var overridden = overrideIterator.next();
      check(overridden.value === 4 && overridden.done === true, 'finally return replaces body throw');
      check(overrideIterator.next().done === true, 'finally return leaves generator completed');

      var reentrantIterator;
      var reentrantCaught = false;
      function* reentrantValues() {
        try {
          reentrantIterator.next();
        } catch (error) {
          reentrantCaught = error.name === 'TypeError';
        }
        yield reentrantCaught;
        throw new Error('after reentrant next');
      }
      reentrantIterator = reentrantValues();
      var afterReentry = reentrantIterator.next();
      check(afterReentry.value === true && afterReentry.done === false, 'reentrant next throws without corrupting the outer resume');
      var reentryThrow = false;
      try {
        reentrantIterator.next();
      } catch (error) {
        reentryThrow = error.message === 'after reentrant next';
      }
      check(reentryThrow, 'generator remains resumable after caught reentrancy');
      check(reentrantIterator.next().done === true, 'later throw completes after reentrancy recovery');

      console.log('generator suspension and completion ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator suspension and completion ok\n"
    );
}
