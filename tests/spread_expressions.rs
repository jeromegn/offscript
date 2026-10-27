use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_call_and_construct_spread_preserve_iteration_and_evaluation_order() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('spread: ' + message); }
      check(hoistedSpread === undefined, 'spread-initialized var is hoisted before evaluation');
      var hoistedSpread = [...[20, 21]];
      check(hoistedSpread.length === 2 && hoistedSpread[1] === 21, 'spread-initialized var assignment runs');
      function nestedVarHoist() {
        if (true) {
          check(nestedSpread === undefined, 'nested var is visible before spread initialization');
          var nestedSpread = [...[22, 23]];
        }
        return nestedSpread;
      }
      check(nestedVarHoist()[1] === 23, 'spread initializer assigns nested var after evaluation');

      var lexicalSpreadTdz = false;
      try { let tdzSpread = [...tdzSpread]; }
      catch (error) { lexicalSpreadTdz = error instanceof ReferenceError; }
      check(lexicalSpreadTdz, 'let spread initializer observes its temporal dead zone');
      var constSpreadTdz = false;
      try { const tdzConstSpread = [...tdzConstSpread]; }
      catch (error) { constSpreadTdz = error instanceof ReferenceError; }
      check(constSpreadTdz, 'const spread initializer observes its temporal dead zone');

      var changingValues = [1, 2], changingIndex = 0;
      var changingIterable = { [Symbol.iterator]: function () { return { next: function () {
        if (changingIndex === 0) {
          changingIndex++;
          changingValues[1] = 8;
          changingValues.push(3);
          return { value: 1, done: false };
        }
        if (changingIndex < changingValues.length) return { value: changingValues[changingIndex++], done: false };
        return { value: undefined, done: true };
      } }; } };
      var changedDuringSpread = [...changingIterable];
      check(changedDuringSpread.length === 3 && changedDuringSpread[1] === 8 && changedDuringSpread[2] === 3,
        'spread observes mutations performed by its iterator');
      var log = '';
      function iterable(label, values) {
        return {
          get [Symbol.iterator]() {
            log += label + 'i';
            return function () {
              var index = 0;
              return { next: function () {
                log += label + 'n';
                return index < values.length
                  ? { value: values[index++], done: false }
                  : { value: undefined, done: true };
              } };
            };
          }
        };
      }

      var sourceArray = [1, , 3];
      var array = [0, ...sourceArray, , ...'💩x', 9];
      check(array.length === 8 && array[0] === 0 && array[1] === 1 &&
        array[2] === undefined && array[3] === 3 && !(4 in array) &&
        array[5] === '💩' && array[6] === 'x' && array[7] === 9,
        'array spread iterates values while elisions remain holes');
      var fromSet = [...new Set([12, 13])];
      check(fromSet.length === 2 && fromSet[0] === 12 && fromSet[1] === 13,
        'array spread consumes Set iteration');

      log = '';
      var receiver = { tag: 'R' };
      receiver.method = function (a, b, c, d) { return this.tag + a + b + c + d; };
      var callResult = receiver.method((log += 'a', 1), ...iterable('s', [2, 3]), (log += 'z', 4));
      check(callResult === 'R1234' && log === 'asisnsnsnz',
        'call spread preserves receiver, argument order, and iterator order');

      var abrupt = {}, iteratorClosed = false;
      var throwingIterable = { [Symbol.iterator]: function () {
        return { next: function () { throw abrupt; }, return: function () { iteratorClosed = true; return {}; } };
      } };
      var abruptPreserved = false;
      try { var failed = [ ...throwingIterable ]; }
      catch (error) { abruptPreserved = error === abrupt; }
      check(abruptPreserved && !iteratorClosed, 'iterator step abrupt completion propagates without close');
      function failedVarInitializer() {
        try { var remainsUndefined = [...throwingIterable]; }
        catch (error) { check(error === abrupt, 'var initializer preserves the iterator throw'); }
        return remainsUndefined;
      }
      check(failedVarInitializer() === undefined,
        'a throwing spread initializer leaves its hoisted var unassigned');

      var iteratorGetterMarker = {};
      var throwingIteratorGetter = {};
      Object.defineProperty(throwingIteratorGetter, Symbol.iterator, {
        get: function () { throw iteratorGetterMarker; }
      });
      var getterThrowPreserved = false;
      try { var getterFailure = [...throwingIteratorGetter]; }
      catch (error) { getterThrowPreserved = error === iteratorGetterMarker; }
      check(getterThrowPreserved, 'iterator getter abrupt completion preserves identity');

      var doneMarker = {}, doneReturnCalled = false;
      var throwingDone = { [Symbol.iterator]: function () {
        return { next: function () {
          var result = {};
          Object.defineProperty(result, 'done', { get: function () { throw doneMarker; } });
          return result;
        }, return: function () { doneReturnCalled = true; return {}; } };
      } };
      var doneThrowPreserved = false;
      try { var doneFailure = [...throwingDone]; }
      catch (error) { doneThrowPreserved = error === doneMarker; }
      check(doneThrowPreserved && !doneReturnCalled,
        'throwing done getter preserves identity without IteratorClose');

      var callMarker = {};
      function throwsAfterSpread() { throw callMarker; }
      var callThrowPreserved = false;
      try { throwsAfterSpread(...[1, 2]); }
      catch (error) { callThrowPreserved = error === callMarker; }
      check(callThrowPreserved, 'callee throw survives spread argument cleanup');

      var calleeGetterMarker = {}, calleeGetterRead = false, spreadArgumentsRead = false;
      var getterCallee = {};
      Object.defineProperty(getterCallee, 'method', { get: function () {
        calleeGetterRead = true;
        throw calleeGetterMarker;
      } });
      var observableIterable = { [Symbol.iterator]: function () {
        spreadArgumentsRead = true;
        return { next: function () { return { done: true }; } };
      } };
      var calleeGetterThrowPreserved = false;
      try { getterCallee.method(...observableIterable); }
      catch (error) { calleeGetterThrowPreserved = error === calleeGetterMarker; }
      check(calleeGetterThrowPreserved && calleeGetterRead && !spreadArgumentsRead,
        'callee getter throws before spread argument evaluation');

      var optionalMarker = {}, optionalThrowPreserved = false;
      var optionalThrower = { method: function () { throw optionalMarker; } };
      try { optionalThrower.method?.(...[1, 2]); }
      catch (error) { optionalThrowPreserved = error === optionalMarker; }
      check(optionalThrowPreserved, 'optional callee throw survives spread cleanup');

      var finallyRan = false;
      function returnFromNestedTry() {
        try { return function (value) { return value + 1; }(...[4]); }
        finally { finallyRan = true; }
      }
      check(returnFromNestedTry() === 5 && finallyRan,
        'spread call result survives nested try return and finally');

      function* generatorSpread() {
        yield function (a, b) { return a + b; }(...[6, 7]);
        return function (a, b) { return a + b; }(...[8, 9]);
      }
      var generator = generatorSpread();
      var generatorYield = generator.next();
      var generatorReturn = generator.next();
      check(!generatorYield.done && generatorYield.value === 13 &&
        generatorReturn.done && generatorReturn.value === 17,
        'spread call works before and after generator suspension');
      function* generatorArrayAfterYield() {
        yield 0;
        return [1, 2];
      }
      var arrayGenerator = generatorArrayAfterYield();
      arrayGenerator.next();
      var arrayGeneratorReturn = arrayGenerator.next();
      check(arrayGeneratorReturn.done && arrayGeneratorReturn.value[0] === 1 &&
        arrayGeneratorReturn.value[1] === 2,
        'ordinary array literal after generator suspension keeps typed temporaries valid');

      async function asyncSpread() {
        return function (a, b) { return a + b; }(...[14, 15]);
      }
      asyncSpread().then(function (value) {
        check(value === 29, 'spread call result survives async function lowering');
        print('async spread ok');
      });

      function Box(a, b, c) { this.value = a + b + c; }
      var box = new Box(...iterable('n', [4, 5]), 6);
      check(box.value === 15 && log.slice(-8) === 'ninnnnnn',
        'constructor arguments accept spread and trailing arguments');

      var optionalReceiver = { value: 7, method: function (a, b) { return this.value + a + b; } };
      check(optionalReceiver.method?.(...[8, 9]) === 24, 'optional call accepts spread arguments');
      var emptyCall = null;
      var beforeShortCircuit = log;
      check(emptyCall?.(...iterable('u', [1])) === undefined && log === beforeShortCircuit,
        'optional short circuit skips spread evaluation');

      var setterCalled = false;
      Object.defineProperty(Array.prototype, '0', { configurable: true, set: function () { setterCalled = true; } });
      var noSetter = [ ...[10, 11] ];
      delete Array.prototype[0];
      check(!setterCalled && noSetter[0] === 10 && noSetter[1] === 11,
        'array spread creates own elements without inherited setters');
      Array.prototype.push = function () { throw new Error('spread used mutable push'); };
      var noPush = [ ...[10, 11] ];
      check(noPush.length === 2 && noPush[0] === 10 && noPush[1] === 11,
        'spread does not call Array.prototype.push');
      console.log(...['spread log ok']);
      print('spread expressions ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "spread log ok\nspread expressions ok\nasync spread ok\n"
    );
}
