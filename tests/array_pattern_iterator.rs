use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_patterns_use_iterators_and_close_in_order() {
    let source = r#"
      function check(x, message) { if (!x) throw new Error('iterator pattern: ' + message); }
      var trace = '';
      function iterable(values) {
        var i = 0;
        return { [Symbol.iterator]() {
          trace += 'I';
          return {
            get next() { trace += 'N'; return function() {
              trace += 'n';
              if (i >= values.length) return {done: true};
              var current = values[i++];
              return {done: false, get value() { trace += 'v'; return current; }};
            }; },
            return() { trace += 'R'; return {}; }
          };
        }};
      }
      var [first, , third] = iterable([1, 2, 3, 4]);
      check(first === 1 && third === 3, 'selected values');
      check(trace === 'INnvnnvR', 'iterator cached, elision skips value, then closes: ' + trace);

      trace = '';
      var [head, ...tail] = iterable([1, 2, 3]);
      check(head === 1 && tail.length === 2 && tail[0] === 2 && tail[1] === 3, 'rest drains');
      check(trace === 'INnvnvnvn', 'rest reaches done without return: ' + trace);

      trace = '';
      var [] = iterable([1]);
      check(trace === 'INR', 'empty pattern closes without stepping: ' + trace);

      var thrown = {}, closed = 0;
      var abrupt = { [Symbol.iterator]() { return {
        next() { return {value: undefined, done: false}; },
        return() { closed++; throw new Error('close'); }
      }; }};
      try { var [x = (() => { throw thrown; })()] = abrupt; }
      catch (e) { check(e === thrown, 'original throw wins'); }
      check(closed === 1, 'default exception closes');

      closed = 0;
      var stepThrow = { [Symbol.iterator]() { return {
        next() { throw thrown; }, return() { closed++; return {}; }
      }; }};
      try { var [y] = stepThrow; } catch (e) { check(e === thrown, 'step exception'); }
      check(closed === 0, 'failed step marks iterator done');

      var valueThrow = { [Symbol.iterator]() { return {
        next() { return {done: false, get value() { throw thrown; }}; },
        return() { closed++; return {}; }
      }; }};
      try { var [z] = valueThrow; } catch (e) { check(e === thrown, 'value exception'); }
      check(closed === 0, 'failed value access marks iterator done');

      trace = '';
      var destination = {};
      var index = () => { trace += 'K'; return 'item'; };
      [destination[index()]] = iterable([42]);
      check(destination.item === 42 && trace === 'INKnvR', 'target reference precedes step: ' + trace);

      trace = '';
      function target() { trace += 'T'; return destination; }
      [target().item] = iterable([43]);
      check(destination.item === 43 && trace === 'INTnvR', 'constant-key target precedes step: ' + trace);

      trace = '';
      var key = {toString() { trace += 'S'; return 'item'; }};
      [destination[key]] = iterable([44]);
      check(destination.item === 44 && trace === 'INnvSR', 'key coercion follows step: ' + trace);

      trace = '';
      function badTarget() { trace += 'T'; throw thrown; }
      try { [badTarget().item] = iterable([45]); } catch (e) { check(e === thrown, 'target throw'); }
      check(trace === 'INTR', 'throwing target closes without stepping: ' + trace);

      var savedStrict = false;
      var lateGlobal = { [Symbol.iterator]() { return {
        next() { globalThis.__fs_pattern_late_global = 1; return {value: 2, done: false}; },
        return() { return {}; }
      }; }};
      try {
        (function() { 'use strict'; [__fs_pattern_late_global] = lateGlobal; })();
      } catch (e) { savedStrict = e instanceof ReferenceError; }
      check(savedStrict && globalThis.__fs_pattern_late_global === 1, 'identifier reference resolves before next');
      delete globalThis.__fs_pattern_late_global;

      var [letter, ...letters] = 'abc';
      check(letter === 'a' && letters.join('') === 'bc', 'string iteration');
      print('array pattern iterator ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "array pattern iterator ok\n"
    );
}

#[test]
fn array_pattern_iterators_survive_generator_suspension() {
    let source = r#"
      var closed = 0;
      var input = { [Symbol.iterator]() { return {
        next() { return {value: undefined, done: false}; },
        return() { closed++; return {}; }
      }; }};
      function* f() { var [value = yield 'waiting'] = input; return value; }
      var iterator = f();
      if (iterator.next().value !== 'waiting' || closed !== 0) throw new Error('premature close');
      var result = iterator.next(12);
      if (!result.done || result.value !== 12 || closed !== 1) throw new Error('resume or close');
      var target = {};
      var targetReads = 0;
      function getTarget() { targetReads++; return target; }
      function* assignment() { [getTarget().item = yield 'target'] = input; return target.item; }
      var assigned = assignment();
      if (assigned.next().value !== 'target' || targetReads !== 1 || closed !== 1) throw new Error('target order');
      var assignedResult = assigned.next(34);
      if (!assignedResult.done || assignedResult.value !== 34 || targetReads !== 1 || closed !== 2) throw new Error('target resume');
      print('array pattern suspension ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "array pattern suspension ok\n"
    );
}
