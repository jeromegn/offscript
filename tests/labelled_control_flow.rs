use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn labelled_break_and_continue_target_the_named_statement() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error(message); }

      var plainBreak = [];
      outer: {
        plainBreak.push('before');
        { break outer; }
        plainBreak.push('after');
      }
      check(plainBreak.join(',') === 'before', 'break exits a labelled block');

      var nestedBreak = [];
      first: second: {
        nestedBreak.push('inside');
        break first;
        nestedBreak.push('unreachable');
      }
      nestedBreak.push('after');
      check(nestedBreak.join(',') === 'inside,after', 'nested labels share the correct enclosing control flow');

      var continued = [];
      outerLoop: for (var i = 0; i < 3; i++) {
        for (var j = 0; j < 3; j++) {
          continued.push('' + i + j);
          if (j === 1) continue outerLoop;
        }
      }
      check(continued.join(',') === '00,01,10,11,20,21', 'labelled continue reaches the named outer loop update');

      var nestedContinued = [];
      outerAgain: for (var a = 0; a < 2; a++) {
        innerAgain: for (var b = 0; b < 2; b++) {
          nestedContinued.push('' + a + b);
          if (b === 0) continue innerAgain;
          if (a === 0) continue outerAgain;
        }
      }
      check(nestedContinued.join(',') === '00,01,10,11', 'nested labelled continues select the nearest matching label');

      var finallyCount = 0;
      var finalizerContinue = [];
      finalizerOuter: for (var c = 0; c < 3; c++) {
        try {
          for (var d = 0; d < 2; d++) {
            finalizerContinue.push('' + c + d);
            continue finalizerOuter;
          }
        } finally {
          finallyCount++;
        }
      }
      check(finalizerContinue.join(',') === '00,10,20' && finallyCount === 3, 'labelled continue runs intervening finally blocks');

      var switchBreak = [];
      switchOuter: {
        switch (1) {
          case 1:
            switchBreak.push('case');
            break switchOuter;
          default:
            switchBreak.push('default');
        }
        switchBreak.push('unreachable');
      }
      check(switchBreak.join(',') === 'case', 'labelled break exits a switch-enclosing statement');

      var values = [];
      keyLoop: for (var key in { a: 1, b: 2 }) {
        values.push(key);
      }
      check(values.join(',') === 'a,b', 'labelled for-in loop reaches its next property');

      var iteratorCloseLog = [];
      function infiniteIterator(onReturn) {
        var iterator = {
          next: function () { return { value: 1, done: false }; },
          return: function () {
            iteratorCloseLog.push('return');
            if (onReturn) onReturn();
            return {};
          }
        };
        iterator[Symbol.iterator] = function () { return iterator; };
        return iterator;
      }

      breakOuter: for (var outerValue of [1]) {
        for (var innerValue of infiniteIterator()) {
          break breakOuter;
        }
      }
      check(iteratorCloseLog.join(',') === 'return', 'labeled break closes the nested iterator');

      iteratorCloseLog = [];
      var continueCloseError = false;
      try {
        continueOuter: for (var outerIndex of [0, 1]) {
          for (var nestedValue of infiniteIterator(function () {
            if (outerIndex === 0) throw new Error('continue close failure');
          })) {
            continue continueOuter;
          }
        }
      } catch (error) {
        continueCloseError = error.message === 'continue close failure';
      }
      check(iteratorCloseLog.join(',') === 'return' && continueCloseError, 'outer continue closes the inner iterator and propagates close errors');

      iteratorCloseLog = [];
      var originalThrowPreserved = false;
      try {
        for (var throwingValue of infiniteIterator(function () {
          throw new Error('close failure');
        })) {
          throw new Error('body failure');
        }
      } catch (error) {
        originalThrowPreserved = error.message === 'body failure';
      }
      check(iteratorCloseLog.join(',') === 'return' && originalThrowPreserved, 'iterator close errors do not replace a body throw');

      console.log('labelled control flow ok');
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "labelled control flow ok\n"
    );
}
