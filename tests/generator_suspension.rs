use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn generator_can_throw_after_resuming_from_yield() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }
      function* values() {
        yield 1;
        throw new Error('after resume');
      }

      var iterator = values();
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

      console.log('generator suspension and completion ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "generator suspension and completion ok\n"
    );
}
