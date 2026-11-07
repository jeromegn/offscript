use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn iterator_intrinsic_and_from_wrapper_follow_iterator_protocol() {
    let source = r#"
      function check(value, label) { if (!value) throw new Error(label); }
      function throwsTypeError(callback, label) {
        var threw = false;
        try { callback(); } catch (error) { threw = error instanceof TypeError; }
        check(threw, label);
      }

      var iteratorDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'Iterator');
      check(typeof Iterator === 'function', 'Iterator intrinsic type');
      check(Iterator.name === 'Iterator', 'Iterator intrinsic name');
      check(Iterator.length === 0, 'Iterator intrinsic length');
      check(Object.getOwnPropertyNames(Iterator).slice(0, 3).join(',') === 'length,name,prototype',
        'Iterator function own-key order');
      check(iteratorDescriptor.value === Iterator && iteratorDescriptor.writable &&
        !iteratorDescriptor.enumerable && iteratorDescriptor.configurable,
        'global Iterator descriptor');
      var prototypeDescriptor = Object.getOwnPropertyDescriptor(Iterator, 'prototype');
      check(prototypeDescriptor.value === Iterator.prototype && !prototypeDescriptor.writable &&
        !prototypeDescriptor.enumerable && !prototypeDescriptor.configurable,
        'Iterator.prototype descriptor');
      check(Iterator.prototype.constructor === Iterator &&
        Object.getPrototypeOf(Iterator.prototype) === Object.prototype,
        'Iterator constructor/prototype relationship');
      var constructorDescriptor = Object.getOwnPropertyDescriptor(Iterator.prototype, 'constructor');
      check(typeof constructorDescriptor.get === 'function' &&
        typeof constructorDescriptor.set === 'function' &&
        constructorDescriptor.value === undefined && constructorDescriptor.writable === undefined &&
        !constructorDescriptor.enumerable && constructorDescriptor.configurable,
        'constructor is an accessor');
      var iteratorTag = Object.getOwnPropertyDescriptor(Iterator.prototype, Symbol.toStringTag);
      check(typeof iteratorTag.get === 'function' && typeof iteratorTag.set === 'function' &&
        iteratorTag.value === undefined && iteratorTag.writable === undefined &&
        !iteratorTag.enumerable && iteratorTag.configurable &&
        Iterator.prototype[Symbol.toStringTag] === 'Iterator', 'Iterator.prototype tag accessor');
      var fromDescriptor = Object.getOwnPropertyDescriptor(Iterator, 'from');
      check(fromDescriptor.value === Iterator.from && fromDescriptor.writable &&
        !fromDescriptor.enumerable && fromDescriptor.configurable,
        'Iterator.from descriptor');
      check(Iterator.prototype[Symbol.iterator].call({ marker: 1 }).marker === 1,
        'Iterator.prototype iterator identity');
      check(Iterator.from.name === 'from' && Iterator.from.length === 1,
        'Iterator.from metadata');
      var everySeen = [];
      var everyArrayIterator = [1, 2, 3][Symbol.iterator]();
      check(everyArrayIterator.every(function(value, index) {
        everySeen.push([value, index]);
        return value > 0;
      }) === true && everySeen.length === 3 && everySeen[2][0] === 3 && everySeen[2][1] === 2,
        'runtime Iterator.every remains installed on the intrinsic prototype');
      var everyClosed = 0;
      var shortCircuitIterator = Iterator.from({
        next: function() { return { value: 1, done: false }; },
        return: function() { everyClosed++; return {}; }
      });
      check(shortCircuitIterator.every(function() { return false; }) === false && everyClosed === 1,
        'Iterator.every closes the Iterator.from wrapper on a false predicate');
      throwsTypeError(function() { Iterator(); }, 'calling abstract Iterator throws');
      throwsTypeError(function() { new Iterator(); }, 'constructing abstract Iterator throws');
      throwsTypeError(function() { Iterator.prototype.constructor = function() {}; },
        'assignment directly to Iterator.prototype.constructor throws');
      throwsTypeError(function() { Iterator.prototype[Symbol.toStringTag] = 'changed'; },
        'assignment directly to Iterator.prototype tag throws');
      check(Iterator.prototype[Symbol.toStringTag] === 'Iterator', 'tag getter remains intrinsic');
      throwsTypeError(function() { constructorDescriptor.set.call(undefined, 1); },
        'constructor setter rejects a primitive receiver');
      throwsTypeError(function() { iteratorTag.set.call(null, 'tag'); },
        'tag setter rejects a null receiver');
      Object.freeze(Iterator.prototype);
      var childPrototype = Object.create(Iterator.prototype);
      childPrototype.constructor = 'child';
      childPrototype[Symbol.toStringTag] = 'ChildIterator';
      check(childPrototype.constructor === 'child' &&
        childPrototype[Symbol.toStringTag] === 'ChildIterator' &&
        Object.prototype.hasOwnProperty.call(childPrototype, 'constructor') &&
        Object.prototype.hasOwnProperty.call(childPrototype, Symbol.toStringTag),
        'inherited accessor assignments define own properties');
      var ownReceiver = { constructor: 1 };
      constructorDescriptor.set.call(ownReceiver, 2);
      check(ownReceiver.constructor === 2, 'setter updates an existing writable own property');
      var ownTagReceiver = {};
      iteratorTag.set.call(ownTagReceiver, 'own-tag');
      check(ownTagReceiver[Symbol.toStringTag] === 'own-tag', 'tag setter defines an own property');
      var proxyOperations = [];
      var proxyReceiver = new Proxy({}, {
        getOwnPropertyDescriptor: function(target, key) {
          proxyOperations.push('getOwnPropertyDescriptor');
          return Reflect.getOwnPropertyDescriptor(target, key);
        },
        defineProperty: function(target, key, descriptor) {
          proxyOperations.push('defineProperty');
          return Reflect.defineProperty(target, key, descriptor);
        }
      });
      constructorDescriptor.set.call(proxyReceiver, 3);
      check(proxyOperations.join(',') === 'getOwnPropertyDescriptor,defineProperty' &&
        proxyReceiver.constructor === 3,
        'setter observes proxy GetOwnProperty then CreateDataProperty');
      throwsTypeError(function() { Reflect.construct(Iterator, [], Iterator); },
        'active Iterator newTarget throws');
      throwsTypeError(function() { new Iterator.from({ next: function() {} }); },
        'Iterator.from is not a constructor');

      class SubIterator extends Iterator {}
      var subclass = new SubIterator();
      check(subclass instanceof SubIterator && subclass instanceof Iterator,
        'subclass construction succeeds');
      var alternatePrototype = {};
      function Alternate() {}
      Alternate.prototype = alternatePrototype;
      check(Object.getPrototypeOf(Reflect.construct(Iterator, [], Alternate)) === alternatePrototype,
        'alternate newTarget prototype');
      var prototypeGets = 0;
      var primitivePrototypeNewTarget = new Proxy(function AlternateConstructor() {}, {
        get: function(target, key, receiver) {
          if (key === 'prototype') {
            prototypeGets++;
            return 1;
          }
          return Reflect.get(target, key, receiver);
        }
      });
      var fallbackInstance = Reflect.construct(Iterator, [], primitivePrototypeNewTarget);
      check(prototypeGets === 1 && Object.getPrototypeOf(fallbackInstance) === Iterator.prototype,
        'primitive proxy newTarget prototype falls back to Iterator.prototype after one Get');

      var nativeArrayIterator = [1, 2][Symbol.iterator]();
      check(Iterator.from(nativeArrayIterator) === nativeArrayIterator,
        'existing Iterator prototype descendants preserve identity');

      var calls = [], result = { value: 7, done: false }, nextGets = 0;
      var base = {
        get next() {
          nextGets++;
          return function() {
            calls.push([this === base, arguments.length]);
            return result;
          };
        }
      };
      var wrapped = Iterator.from(base);
      var wrapPrototype = Object.getPrototypeOf(wrapped);
      check(nextGets === 1 && Object.getPrototypeOf(wrapPrototype) === Iterator.prototype,
        'wrap prototype chain and one next lookup');
      check(wrapped.next() === result && calls.length === 1 && calls[0][0] && calls[0][1] === 0,
        'next preserves result and forwards receiver/arity');

      var iteratorFromMethod, iterableIterator = {
        next: function() { iteratorFromMethod = this; return result; }
      };
      var iterableReceiver = {
        [Symbol.iterator]: function() {
          check(this === iterableReceiver, '@@iterator receiver');
          return iterableIterator;
        }
      };
      var iterableWrapper = Iterator.from(iterableReceiver);
      check(iterableWrapper.next() === result && iteratorFromMethod === iterableIterator,
        'iterable result is wrapped and advanced with its own receiver');
      throwsTypeError(function() {
        Iterator.from({ [Symbol.iterator]: function() { return 1; } });
      }, 'primitive iterator result rejected');
      var nullMethodIterator = Iterator.from({
        [Symbol.iterator]: null,
        next: function() { return result; }
      });
      check(nullMethodIterator.next() === result, 'nullish @@iterator falls back to direct iterator');

      var primitiveResult = 17;
      var primitiveWrapper = Iterator.from({ next: function() { return primitiveResult; } });
      check(primitiveWrapper.next() === primitiveResult,
        'next forwards the underlying result without validating it');

      var returnGets = 0, returnReceiver, returnArity = -1;
      var forwarded = { value: 11, done: true };
      var returnBase = { next: function() { return { done: true }; } };
      Object.defineProperty(returnBase, 'return', {
        get: function() {
          returnGets++;
          return function() {
            returnReceiver = this;
            returnArity = arguments.length;
            return forwarded;
          };
        }
      });
      var returnWrapper = Iterator.from(returnBase);
      check(returnGets === 0, 'return lookup is deferred');
      check(returnWrapper.return() === forwarded && returnGets === 1 &&
        returnReceiver === returnBase && returnArity === 0,
        'return forwards exact result with source receiver and no args');
      check(returnWrapper.return() === forwarded && returnGets === 2,
        'return method is looked up again on each call');
      var noReturn = Iterator.from({});
      var closed = noReturn.return();
      check(closed.hasOwnProperty('value') && closed.value === undefined && closed.done === true,
        'missing return creates completed iterator result');

      var receiverProbe = Iterator.from({
        next: function() { return { done: true }; },
        return: function() { return { done: true }; }
      });
      var receiverProbePrototype = Object.getPrototypeOf(receiverProbe);
      var borrowedNext = receiverProbePrototype.next;
      var borrowedReturn = receiverProbePrototype.return;
      function invalidReceiverFunction() {}
      var invalidReceivers = [
        undefined, null, 0, false, 'text', Symbol('receiver'), Object(1), {}, [],
        invalidReceiverFunction, new Proxy({}, {}), new Proxy(receiverProbe, {}),
        Object.create(receiverProbePrototype)
      ];
      for (var invalidReceiverIndex = 0; invalidReceiverIndex < invalidReceivers.length; invalidReceiverIndex++) {
        throwsTypeError(function() { borrowedNext.call(invalidReceivers[invalidReceiverIndex]); },
          'borrowed wrapper next rejects receiver ' + invalidReceiverIndex);
        throwsTypeError(function() { borrowedReturn.call(invalidReceivers[invalidReceiverIndex]); },
          'borrowed wrapper return rejects receiver ' + invalidReceiverIndex);
      }

      var closeCalls = 0;
      var closeWrapper = Iterator.from({
        next: function() { return { value: 'stop', done: false }; },
        return: function() { closeCalls++; return forwarded; }
      });
      for (var closeValue of closeWrapper) { break; }
      check(closeValue === 'stop' && closeCalls === 1,
        'for-of close reaches the underlying iterator return');

      var nextGetsBad = 0;
      var badNext = Iterator.from({ get next() { nextGetsBad++; return 0; } });
      check(nextGetsBad === 1, 'non-callable next is read once at construction');
      throwsTypeError(function() { badNext.next(); }, 'non-callable next fails when advanced');

      var nextError = new Error('next failure');
      var throwingNext = Iterator.from({ next: function() { throw nextError; } });
      var nextCaught;
      try { throwingNext.next(); } catch (error) { nextCaught = error; }
      check(nextCaught === nextError, 'next error identity is preserved');

      var returnError = new Error('return failure');
      var throwingReturn = Iterator.from({
        next: function() { return { done: true }; },
        return: function() { throw returnError; }
      });
      var returnCaught;
      try { throwingReturn.return(); } catch (error) { returnCaught = error; }
      check(returnCaught === returnError, 'return error identity is preserved');

      throwsTypeError(function() { Iterator.from(5); }, 'non-string primitive rejected');
      Number.prototype[Symbol.iterator] = function() { return [1][Symbol.iterator](); };
      throwsTypeError(function() { Iterator.from(5); }, 'primitive prototype iterator ignored');
      delete Number.prototype[Symbol.iterator];
      var sloppyStringReceiver;
      var stringIterator = String.prototype[Symbol.iterator];
      Object.defineProperty(String.prototype, Symbol.iterator, {
        configurable: true,
        get: function() {
          sloppyStringReceiver = typeof this;
          return stringIterator;
        }
      });
      Iterator.from('x');
      check(sloppyStringReceiver === 'object', 'sloppy string iterator getter boxes its receiver');
      var primitiveStringReceiver;
      Object.defineProperty(String.prototype, Symbol.iterator, {
        configurable: true,
        get: function() {
          'use strict';
          primitiveStringReceiver = typeof this;
          return stringIterator;
        }
      });
      Iterator.from('x');
      Object.defineProperty(String.prototype, Symbol.iterator, {
        value: stringIterator, writable: true, configurable: true
      });
      check(primitiveStringReceiver === 'string', 'string iterator getter receives primitive');

      throwsTypeError(function() {
        Iterator.from({ [Symbol.iterator]: 1, next: function() {} });
      }, 'non-callable iterator method does not fall back');
      print('Iterator.from ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "Iterator.from ok\n");
}
