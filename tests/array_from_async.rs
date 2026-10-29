use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn array_from_async_observes_iterator_order_awaits_and_close() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error('fromAsync: ' + label); }
      var metadata = Object.getOwnPropertyDescriptor(Array, 'fromAsync');
      check(Array.fromAsync.name === 'fromAsync' && Array.fromAsync.length === 1 &&
        metadata.writable && !metadata.enumerable && metadata.configurable, 'builtin metadata');
      var arrayPrototypeDescriptor = Object.getOwnPropertyDescriptor(Array, 'prototype');
      check(arrayPrototypeDescriptor && !arrayPrototypeDescriptor.writable &&
        !arrayPrototypeDescriptor.enumerable && !arrayPrototypeDescriptor.configurable,
        'intrinsic Array prototype property descriptor');
      var constructError = false;
      try { new Array.fromAsync(); } catch (error) { constructError = error instanceof TypeError; }
      check(constructError, 'not constructible');

      var order = [], resultThenCalls = 0;
      var asyncItems = {}, asyncIndex = 0, returnCalls = 0;
      asyncItems[Symbol.asyncIterator] = function () {
        return {
          next: function () {
            order.push('n' + asyncIndex);
            if (asyncIndex === 2) return Promise.resolve({done:true});
            return Promise.resolve({done:false, value:asyncIndex++});
          },
          return: function () { returnCalls++; return Promise.resolve({done:true}); }
        };
      };
      function CustomResult() { this.length = 0; this.marker = true; }
      var mapped = Array.fromAsync.call(CustomResult, asyncItems, function (value, index) {
        order.push('m' + index);
        return Promise.resolve(value + 10);
      });
      mapped.then(function (result) {
        check(result instanceof CustomResult && result.marker && result.length === 2 &&
          result[0] === 10 && result[1] === 11, 'custom constructor and mapping');
        check(order.join(',') === 'n0,m0,n1,m1,n2', 'awaited sequential iteration');
        check(returnCalls === 0, 'no close after normal completion');

        var asyncPromiseValue = Promise.resolve(5), asyncPromiseItems = {};
        asyncPromiseItems[Symbol.asyncIterator] = function () {
          var index = 0;
          return {next:function () {
            if (index++ === 0) return Promise.resolve({done:false, value:asyncPromiseValue});
            return Promise.resolve({done:true});
          }};
        };
        return Array.fromAsync(asyncPromiseItems).then(function (preserved) {
          check(preserved.length === 1 && preserved[0] === asyncPromiseValue,
            'async iterator Promise-valued element is preserved without mapper');
          return Array.fromAsync(asyncPromiseItems, function (value) {
            check(value === asyncPromiseValue,
              'async iterator mapper receives Promise-valued element unawaited');
            return 'mapped';
          });
        }).then(function (mappedAsyncPromise) {
          check(mappedAsyncPromise.length === 1 && mappedAsyncPromise[0] === 'mapped',
            'async iterator mapper result is stored');
        }).then(function () {
          var sync = {}, syncIndex = 0;
          sync[Symbol.iterator] = function () {
            return {next:function () {
              if (syncIndex === 2) return {done:true};
              syncIndex++;
              return {then:function () { resultThenCalls++; throw new Error('result assimilated'); },
                done:false, value:Promise.resolve(syncIndex - 1)};
            }};
          };
          return Array.fromAsync(sync, function (value) { return value + 1; });
        });
      }).then(function (syncResult) {
        check(syncResult.length === 2 && syncResult[0] === 1 && syncResult[1] === 2,
          'sync iterator values are awaited');
        check(resultThenCalls === 0, 'sync iterator result is not assimilated');

        var arrayLike = {length:2, 0:Promise.resolve('a'), 1:'b'};
        var arrayLikeResult = Array.fromAsync(arrayLike, function (value, index) {
          return Promise.resolve(value + index);
        });
        return arrayLikeResult;
      }).then(function (arrayLikeResult) {
        check(arrayLikeResult.join(',') === 'a0,b1', 'array-like values and mapper are awaited');

        var frozenResult = Object.freeze([]);
        function ReturnFrozen() { return frozenResult; }
        var one = {}, oneIndex = 0;
        one[Symbol.iterator] = function () { return {next:function () {
          return oneIndex++ === 0 ? {done:false,value:1} : {done:true};
        }}; };
        return Array.fromAsync.call(ReturnFrozen, one).then(function () {
          throw new Error('expected CreateDataProperty failure');
        }, function (error) {
          check(error instanceof TypeError && frozenResult.length === 0,
            'custom constructor array respects property descriptors');

          var blockedLength = {};
          Object.defineProperty(blockedLength, 'length', {value:0, writable:false});
          function ReturnBlockedLength() { return blockedLength; }
          var empty = {};
          empty[Symbol.iterator] = function () { return {next:function () { return {done:true}; }}; };
          return Array.fromAsync.call(ReturnBlockedLength, empty).then(function () {
            throw new Error('expected final length Set failure');
          }, function (lengthError) {
            check(lengthError instanceof TypeError, 'final length Set failure rejects');
          });
        }).then(function () {
        var failure = {}, closed = 0, failing = {};
        failing[Symbol.asyncIterator] = function () {
          return {next:function () { return Promise.resolve({done:false,value:1}); },
            return:function () { closed++; return Promise.resolve({done:true}); }};
        };
        return Array.fromAsync(failing, function () { return Promise.reject(failure); })
          .then(function () { throw new Error('expected mapper rejection'); }, function (error) {
            check(error === failure && closed === 1, 'mapper rejection closes async iterator');
          }).then(function () {
            var constructorFailure = {}, badPromise = Promise.resolve('ignored');
            Object.defineProperty(badPromise, 'constructor', {get:function () { throw constructorFailure; }});
            var mapperCloseCalls = 0, mapperIndex = 0, mapperItems = {};
            mapperItems[Symbol.asyncIterator] = function () { return {next:function () {
              return Promise.resolve(mapperIndex < 2
                ? {done:false,value:mapperIndex++}
                : {done:true});
            }, return:function () { mapperCloseCalls++; return Promise.resolve({done:true}); }}; };
            return Array.fromAsync(mapperItems, function (value) {
              var current = mapperIndex - 1;
              if (current === 1) return badPromise;
              return value;
            }).then(function () { throw new Error('expected PromiseResolve constructor failure'); }, function (error) {
              check(error === constructorFailure && mapperCloseCalls === 1 && mapperIndex === 2,
                'synchronous PromiseResolve failure rejects and closes after a prior mapper item');
            });
          }).then(function () {
            var rejectionReason = {}, syncOrder = [], syncReturnCalls = 0, rejecting = {};
            rejecting[Symbol.iterator] = function () { return {next:function () {
              return {done:false, value:{then:function (resolve, reject) {
                reject(rejectionReason);
                Promise.resolve().then(function () {
                  syncOrder.push('parent');
                  Promise.resolve().then(function () { syncOrder.push('nested'); });
                });
              }}};
            }, return:function () { syncReturnCalls++; return {done:true}; }}; };
            return Array.fromAsync(rejecting).then(function () {
              throw new Error('expected sync yielded-value rejection');
            }, function (error) {
              check(error === rejectionReason && syncReturnCalls === 1 &&
                syncOrder.join(',') === 'parent,nested',
                'sync yielded rejection closes and awaits wrapper rejection before outer rejection');

              var doneFailure = {}, doneReturnCalls = 0, doneItems = {};
              doneItems[Symbol.iterator] = function () { return {
                next:function () { return {done:true, value:Promise.reject(doneFailure)}; },
                return:function () { doneReturnCalls++; return {done:true}; }
              }; };
              return Array.fromAsync(doneItems).then(function () {
                throw new Error('expected done=true yielded-value rejection');
              }, function (doneError) {
                check(doneError === doneFailure && doneReturnCalls === 0,
                  'done=true sync value rejection does not close the iterator');
              });
            });
          });
        });
      }).then(function () {
        var rejectedAsynchronously = false, invalid;
        try { invalid = Array.fromAsync([], 1); } catch (error) { throw new Error('threw synchronously'); }
        return invalid.then(function () { throw new Error('expected mapper validation rejection'); }, function (error) {
          rejectedAsynchronously = error instanceof TypeError;
          check(rejectedAsynchronously, 'invalid mapper rejects returned promise');
        });
      }).then(function () {
        var turnOrder = [], syncValue = {};
        syncValue[Symbol.iterator] = function () { return {next:function () {
          if (turnOrder.length > 0) return {done:true};
          return {done:false, value:{then:function (resolve) {
            resolve(1);
            Promise.resolve().then(function () { turnOrder.push('between'); });
          }}};
        }}; };
        return Array.fromAsync(syncValue, function (value) {
          turnOrder.push('mapper');
          return value;
        }).then(function () {
          check(turnOrder.join(',') === 'between,mapper',
            'sync iterator wrapper result receives a second await checkpoint');

          var closeOrder = [], closeFailure = {}, closeItems = {}, closeIndex = 0;
          closeItems[Symbol.iterator] = function () { return {next:function () {
            return closeIndex++ === 0 ? {done:false,value:1} : {done:true};
          }, return:function (value) {
            check(value === undefined, 'sync iterator return argument');
            return {done:true, value:{then:function (resolve) {
              resolve(undefined);
              Promise.resolve().then(function () { closeOrder.push('closeBetween'); });
            }}};
          }}; };
          return Array.fromAsync(closeItems, function () { return Promise.reject(closeFailure); })
            .then(function () { throw new Error('expected sync mapper rejection'); }, function (error) {
              check(error === closeFailure && closeOrder.join(',') === 'closeBetween',
                'sync iterator close awaits the return value before preserving mapper rejection');
            });
        });
      }).then(function () {
        var originalArray = Array, savedFromAsync = Array.fromAsync;
        Array = function () { throw new Error('mutable global Array was used'); };
        return savedFromAsync.call({}, {length:2, 0:'x', 1:'y'}).then(function (result) {
          check(originalArray.isArray(result) && result.join(',') === 'x,y',
            'array-like fallback uses captured intrinsic Array');
          return savedFromAsync.call(originalArray, {length:1, 0:'intrinsic'});
        }).then(function (result) {
          Array = originalArray;
          check(originalArray.isArray(result) && result.constructor === originalArray &&
            result[0] === 'intrinsic', 'captured intrinsic Array constructor uses fresh-array path');
        }, function (error) { Array = originalArray; throw error; });
      }).then(function () {
        var originalObject = Object, savedFromAsync = Array.fromAsync;
        Object = function () { throw new Error('mutable global Object was used'); };
        Number.prototype.length = 1;
        Number.prototype[0] = 'boxed';
        function restore() {
          delete Number.prototype[0];
          delete Number.prototype.length;
          Object = originalObject;
        }
        return savedFromAsync.call({}, {length:1, 0:'object'}).then(function (objectResult) {
          check(objectResult.join(',') === 'object', 'array-like object conversion ignores mutable Object');
          return savedFromAsync.call({}, 7);
        }).then(function (primitiveResult) {
          check(primitiveResult.join(',') === 'boxed', 'array-like fallback ToObjects primitives');
          return savedFromAsync.call({}, null).then(function () {
            throw new Error('expected nullish ToObject rejection');
          }, function (error) {
            check(error instanceof TypeError, 'nullish array-like input rejects with TypeError');
          });
        }).then(function () { restore(); }, function (error) { restore(); throw error; });
      }).then(function () {
        var savedFromAsync = Array.fromAsync;
        var priorZero = Object.getOwnPropertyDescriptor(Array.prototype, '0');
        var setterCalls = 0;
        function restore() {
          if (priorZero) Object.defineProperty(Array.prototype, '0', priorZero);
          else delete Array.prototype[0];
        }
        return savedFromAsync.call(Array, {length:1, 0:'callback'}, function (value) {
          Object.defineProperty(Array.prototype, '0', {set:function () { setterCalls++; }, configurable:true});
          return value;
        }).then(function (result) {
          restore();
          var indexDescriptor = Object.getOwnPropertyDescriptor(result, '0');
          check(setterCalls === 0 && result[0] === 'callback' && indexDescriptor.value === 'callback',
            'intrinsic Array fast path bypasses inherited setters added by mapper');
        }, function (error) { restore(); throw error; });
      }).then(function () { print('Array.fromAsync ok'); }, function (error) {
        print('Array.fromAsync rejected: ' + error);
      });
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Array.fromAsync ok\n"
    );
}

#[test]
fn array_from_async_uses_intrinsic_iterator_symbols() {
    let source = r#"
      var original = Symbol, iterator = Symbol.iterator, asyncIterator = Symbol.asyncIterator;
      var fakeSync = Symbol('fake sync'), fakeAsync = Symbol('fake async');
      var input = {length: 2, 0:'a', 1:'b'};
      input[fakeSync] = function() { throw new Error('fake sync symbol'); };
      input[fakeAsync] = function() { throw new Error('fake async symbol'); };
      Symbol = {iterator:fakeSync, asyncIterator:fakeAsync};
      Array.fromAsync(input).then(function(values) {
        if (values.length !== 2 || values[0] !== 'a' || values[1] !== 'b') throw new Error('array-like fallback');
        var iterable = {}, index = 0;
        iterable[iterator] = function() { return {next:function() { return index++ ? {done:true} : {value:7,done:false}; }}; };
        iterable[fakeSync] = function() { throw new Error('fake sync symbol'); };
        return Array.fromAsync(iterable);
      }).then(function(values) {
        if (values.length !== 1 || values[0] !== 7) throw new Error('intrinsic sync iterator');
        var iterable = {}, index = 0;
        iterable[asyncIterator] = function() { return {next:function() { return Promise.resolve(index++ ? {done:true} : {value:9,done:false}); }}; };
        iterable[fakeAsync] = function() { throw new Error('fake async symbol'); };
        return Array.fromAsync(iterable);
      }).then(function(values) {
        Symbol = original;
        if (values.length !== 1 || values[0] !== 9) throw new Error('intrinsic async iterator');
        print('fromAsync intrinsic symbols ok');
      }, function(error) { Symbol = original; print('fromAsync symbols rejected: ' + error); });
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
               "fromAsync intrinsic symbols ok\n");
}

#[test]
fn array_from_async_throws_with_captured_type_error_intrinsic() {
    let source = r#"
      var intrinsicTypeError = TypeError;
      TypeError = function ReplacedTypeError() {};

      var badMapper = Array.fromAsync([], 1);
      var badIterator = {};
      badIterator[Symbol.iterator] = 1;
      var badIteratorMethod = Array.fromAsync(badIterator);
      TypeError = intrinsicTypeError;

      badMapper.then(function () {
        throw new Error('invalid mapper unexpectedly fulfilled');
      }, function (error) {
        if (!(error instanceof intrinsicTypeError)) {
          throw new Error('invalid mapper used the replaced TypeError global');
        }
      }).then(function () {
        return badIteratorMethod;
      }).then(function () {
        throw new Error('non-callable iterator method unexpectedly fulfilled');
      }, function (error) {
        if (!(error instanceof intrinsicTypeError)) {
          throw new Error('iterator method error used the replaced TypeError global');
        }
        print('Array.fromAsync intrinsic TypeError ok');
      });
    "#;

    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Array.fromAsync intrinsic TypeError ok\n"
    );
}
