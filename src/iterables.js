// Shared iterator consumption. Abrupt callbacks close the source iterator.
function __fsObject(value) { return value !== null && (typeof value === 'object' || typeof value === 'function'); }
var __fsIteratorPrototype;
function __fsEach(iterable, callback, method) {
  if (iterable === null || iterable === undefined) throw new TypeError('Expected an iterable');
  if (arguments.length < 3) method = iterable[Symbol.iterator];
  if (typeof method !== 'function') throw new TypeError('Expected an iterable');
  var iterator = __es.call0(method, iterable);
  if (!__fsObject(iterator)) throw new TypeError('Invalid iterator');
  var next = iterator.next;
  if (typeof next !== 'function') throw new TypeError('Invalid iterator next');
  while (true) {
    var step = __es.call0(next, iterator);
    if (!__fsObject(step)) throw new TypeError('Invalid iterator result');
    if (step.done) return;
    // Abrupt IteratorStepValue marks the record done; only failures in the
    // consumer callback require IteratorClose.
    var value = step.value;
    try { callback(value); }
    catch (error) {
      try { var close = iterator.return; if (close !== undefined && close !== null) __es.call0(close, iterator); } catch (ignored) {}
      throw error;
    }
  }
}
function __fsIterator(next) {
  var iterator = { next: next };
  iterator[Symbol.iterator] = function () { return this; };
  return iterator;
}

// Iterator.prototype is shared with the engine's Array, String, typed-array,
// collection, and generator iterators. Add methods to that existing intrinsic
// so built-in iterators retain their standard prototype identity.
(function () {
  var objectGetPrototypeOf = Object.getPrototypeOf;
  var objectGetOwnPropertyDescriptor = Object.getOwnPropertyDescriptor;
  var defineProperty = Object.defineProperty;
  var call0 = __es.call0;
  var TypeErrorConstructor = TypeError;
  var iteratorPrototype = objectGetPrototypeOf(
    objectGetPrototypeOf([][Symbol.iterator]())
  );
  __fsIteratorPrototype = iteratorPrototype;

  function close(iterator, throwing) {
    if (throwing) {
      try { close(iterator, false); } catch (ignored) {}
      return;
    }
    var method = iterator.return;
    if (method === undefined || method === null) return;
    if (typeof method !== 'function') throw new TypeErrorConstructor('Iterator return is not callable');
    var result = call0(method, iterator);
    if (result === null || (typeof result !== 'object' && typeof result !== 'function')) {
      throw new TypeErrorConstructor('Iterator return result is not an object');
    }
  }

  var every = ({ every(predicate) {
    'use strict';
    var iterator = this;
    if (iterator === null || (typeof iterator !== 'object' && typeof iterator !== 'function')) {
      throw new TypeErrorConstructor('Iterator.prototype.every called on a non-object');
    }

    if (typeof predicate !== 'function') {
      try { throw new TypeErrorConstructor('Iterator predicate is not callable'); }
      catch (error) { close(iterator, true); throw error; }
    }

    // GetIteratorDirect reads next once, after validating the predicate.
    // Errors from this getter or from IteratorStepValue propagate without
    // closing the iterator.
    var next = iterator.next;

    var index = 0;
    while (true) {
      var step = call0(next, iterator);
      if (step === null || (typeof step !== 'object' && typeof step !== 'function')) {
        throw new TypeErrorConstructor('Iterator result is not an object');
      }
      if (step.done) return true;
      var value = step.value;
      var selected;
      // This strict method's bare call supplies undefined as this, while the
      // normal call lowering keeps the two arguments in scalar Wasm locals.
      try { selected = predicate(value, index); }
      catch (error) { close(iterator, true); throw error; }
      index++;
      if (!selected) { close(iterator, false); return false; }
    }
  }}).every;

  defineProperty(iteratorPrototype, 'every', {
    value: every, writable: true, enumerable: false, configurable: true
  });

  // Consuming methods share one protocol: IteratorStepValue errors propagate
  // without closing, while errors from the callback close the iterator. The
  // callback check runs before `next` is read, so an invalid callback only
  // closes the receiver. `calling` marks the callback window in the loop.
  var consumerDone = {};
  function consumerRequireObject(receiver) {
    if (receiver === null || (typeof receiver !== 'object' && typeof receiver !== 'function')) {
      throw new TypeErrorConstructor('Iterator.prototype method called on a non-object');
    }
  }
  function consumerCallbackError(iterator) {
    close(iterator, true);
    return new TypeErrorConstructor('Iterator callback is not callable');
  }
  function consumerStep(iterator, next) {
    var step = call0(next, iterator);
    if (step === null || (typeof step !== 'object' && typeof step !== 'function')) {
      throw new TypeErrorConstructor('Iterator result is not an object');
    }
    return step.done ? consumerDone : step.value;
  }

  var consumers = {
    reduce(reducer) {
      'use strict';
      var iterator = this;
      consumerRequireObject(iterator);
      if (typeof reducer !== 'function') throw consumerCallbackError(iterator);
      var next = iterator.next;
      var accumulator;
      var counter = 0;
      if (arguments.length < 2) {
        accumulator = consumerStep(iterator, next);
        if (accumulator === consumerDone) {
          throw new TypeErrorConstructor('Reduce of an empty iterator needs an initial value');
        }
        counter = 1;
      } else {
        accumulator = arguments[1];
      }
      var calling = false;
      try {
        while (true) {
          var value = consumerStep(iterator, next);
          if (value === consumerDone) return accumulator;
          calling = true;
          accumulator = reducer(accumulator, value, counter);
          calling = false;
          counter++;
        }
      } catch (error) {
        if (calling) close(iterator, true);
        throw error;
      }
    },
    forEach(callback) {
      'use strict';
      var iterator = this;
      consumerRequireObject(iterator);
      if (typeof callback !== 'function') throw consumerCallbackError(iterator);
      var next = iterator.next;
      var index = 0;
      var calling = false;
      try {
        while (true) {
          var value = consumerStep(iterator, next);
          if (value === consumerDone) return undefined;
          calling = true;
          callback(value, index);
          calling = false;
          index++;
        }
      } catch (error) {
        if (calling) close(iterator, true);
        throw error;
      }
    },
    some(predicate) {
      'use strict';
      var iterator = this;
      consumerRequireObject(iterator);
      if (typeof predicate !== 'function') throw consumerCallbackError(iterator);
      var next = iterator.next;
      var index = 0;
      var calling = false;
      try {
        while (true) {
          var value = consumerStep(iterator, next);
          if (value === consumerDone) return false;
          calling = true;
          var selected = predicate(value, index);
          calling = false;
          if (selected) {
            close(iterator, false);
            return true;
          }
          index++;
        }
      } catch (error) {
        if (calling) close(iterator, true);
        throw error;
      }
    },
    find(predicate) {
      'use strict';
      var iterator = this;
      consumerRequireObject(iterator);
      if (typeof predicate !== 'function') throw consumerCallbackError(iterator);
      var next = iterator.next;
      var index = 0;
      var calling = false;
      try {
        while (true) {
          var value = consumerStep(iterator, next);
          if (value === consumerDone) return undefined;
          calling = true;
          var selected = predicate(value, index);
          calling = false;
          if (selected) {
            close(iterator, false);
            return value;
          }
          index++;
        }
      } catch (error) {
        if (calling) close(iterator, true);
        throw error;
      }
    }
  };
  for (var consumerName of ['reduce', 'forEach', 'some', 'find']) {
    defineProperty(iteratorPrototype, consumerName, {
      value: consumers[consumerName], writable: true, enumerable: false, configurable: true
    });
  }

  // %IteratorPrototype%[@@dispose]: GetMethod(return) and call it. Unlike
  // IteratorClose, the return result is not checked.
  var dispose = ({ [Symbol.dispose]() {
    'use strict';
    var method = this.return;
    if (method === undefined || method === null) return undefined;
    if (typeof method !== 'function') throw new TypeErrorConstructor('Iterator return is not callable');
    call0(method, this);
    return undefined;
  }})[Symbol.dispose];
  defineProperty(iteratorPrototype, Symbol.dispose, {
    value: dispose, writable: true, enumerable: false, configurable: true
  });

  // Iterator.prototype.includes(searchElement [, skippedElements]). The skip
  // count is validated without coercion (undefined means 0). Failures close
  // the receiver before `next` is read; skipped values are not compared.
  var RangeErrorConstructor = RangeError;
  function consumerSkipped(iterator, value) {
    var error;
    if (typeof value !== 'number' || value !== value ||
        (value !== Infinity && value !== -Infinity && value % 1 !== 0)) {
      error = new TypeErrorConstructor('Iterator skippedElements must be an integer');
    } else if (value < 0 || (value > 9007199254740991 && value !== Infinity)) {
      error = new RangeErrorConstructor('Iterator skippedElements is out of range');
    }
    if (error !== undefined) {
      close(iterator, true);
      throw error;
    }
    return value;
  }
  var includes = ({ includes(searchElement) {
    'use strict';
    var iterator = this;
    consumerRequireObject(iterator);
    var skip = arguments[1] === undefined ? 0 : consumerSkipped(iterator, arguments[1]);
    var next = iterator.next;
    while (true) {
      var value = consumerStep(iterator, next);
      if (value === consumerDone) return false;
      if (skip > 0) {
        skip--;
        continue;
      }
      if (value === searchElement || (value !== value && searchElement !== searchElement)) {
        close(iterator, false);
        return true;
      }
    }
  }}).includes;
  defineProperty(iteratorPrototype, 'includes', {
    value: includes, writable: true, enumerable: false, configurable: true
  });

  // The engine installs the Iterator intrinsic before this runtime script.
  // Keep the fallback for embedders which load this file without that setup,
  // but never replace the host constructor (which owns Iterator.from and the
  // intrinsic constructor semantics).
  var IteratorConstructor = globalThis.Iterator;
  if (typeof IteratorConstructor !== 'function') {
    // `super()` succeeds for derived classes; direct calls and construction
    // still throw for the abstract base.
    IteratorConstructor = function Iterator() {
      if (new.target !== undefined && new.target !== IteratorConstructor) return;
      throw new TypeErrorConstructor('Iterator is an abstract class');
    };
    defineProperty(IteratorConstructor, 'prototype', {
      value: iteratorPrototype, writable: false, enumerable: false, configurable: false
    });
    var constructorAccessors = {
      get constructor() { return IteratorConstructor; },
      set constructor(value) {
        'use strict';
        var receiver = this;
        if (receiver === null || (typeof receiver !== 'object' && typeof receiver !== 'function')) {
          throw new TypeErrorConstructor('Iterator.prototype.constructor setter called on a non-object');
        }
        if (receiver === iteratorPrototype) throw new TypeErrorConstructor('Cannot assign to Iterator.prototype.constructor');
        var own = objectGetOwnPropertyDescriptor(receiver, 'constructor');
        if (own === undefined) {
          defineProperty(receiver, 'constructor', {value:value, writable:true, enumerable:true, configurable:true});
        } else {
          receiver.constructor = value;
        }
      }
    };
    var constructorDescriptor = objectGetOwnPropertyDescriptor(constructorAccessors, 'constructor');
    constructorDescriptor.enumerable = false;
    constructorDescriptor.configurable = true;
    defineProperty(iteratorPrototype, 'constructor', constructorDescriptor);
    var tagAccessors = {
      get [Symbol.toStringTag]() { return 'Iterator'; },
      set [Symbol.toStringTag](value) {
        'use strict';
        var receiver = this;
        if (receiver === null || (typeof receiver !== 'object' && typeof receiver !== 'function')) {
          throw new TypeErrorConstructor('Iterator.prototype tag setter called on a non-object');
        }
        if (receiver === iteratorPrototype) throw new TypeErrorConstructor('Cannot assign to Iterator.prototype[Symbol.toStringTag]');
        var own = objectGetOwnPropertyDescriptor(receiver, Symbol.toStringTag);
        if (own === undefined) {
          defineProperty(receiver, Symbol.toStringTag, {value:value, writable:true, enumerable:true, configurable:true});
        } else {
          receiver[Symbol.toStringTag] = value;
        }
      }
    };
    var tagDescriptor = objectGetOwnPropertyDescriptor(tagAccessors, Symbol.toStringTag);
    tagDescriptor.enumerable = false;
    tagDescriptor.configurable = true;
    defineProperty(iteratorPrototype, Symbol.toStringTag, tagDescriptor);
    defineProperty(globalThis, 'Iterator', {
      value: IteratorConstructor, writable: true, enumerable: false, configurable: true
    });
  }
})();

// Array.prototype.flat. Keep the recursive walk in the guest runtime so each
// indexed HasProperty/Get and each possible species result retains normal JS
// semantics. The destination writes use CreateDataProperty to bypass inherited
// setters, as required by FlattenIntoArray.
(function () {
var __fsFlatObject = Object;
var __fsFlatTypeError = TypeError;
var __fsFlatFloor = Math.floor;
var __fsFlatCeil = Math.ceil;
var __fsFlatArrayIsArray = Array.isArray;
var __fsFlatArrayConstructor = Array;
var __fsFlatArrayPrototype = Array.prototype;
var __fsFlatSpeciesSymbol = Symbol.species;
var __fsFlatDefineProperty = Object.defineProperty;
var __fsFlatDefineArrayDataProperty = __es.define_array_data_property;
var __fsFlatCall3 = __es.call3;
function __fsFlatIsObject(value) { return value !== null && (typeof value === 'object' || typeof value === 'function'); }
var __fsFlatDataDescriptor = { value: undefined, writable: true, enumerable: true, configurable: true };

function __fsFlatIntegerOrInfinity(value) {
  var number = +value;
  if (number !== number || number === 0) return 0;
  if (number === 1 / 0 || number === -1 / 0) return number;
  return number < 0 ? __fsFlatCeil(number) : __fsFlatFloor(number);
}
function __fsFlatLength(value) {
  var number = +value;
  if (number !== number || number <= 0) return 0;
  if (number === 1 / 0) return 9007199254740991;
  number = __fsFlatFloor(number);
  return number > 9007199254740991 ? 9007199254740991 : number;
}
function __fsFlatSpeciesCreate(source, fastInfo) {
  if (!__fsFlatArrayIsArray(source)) {
    if (fastInfo !== undefined) fastInfo.fast = true;
    return [];
  }
  var constructor = source.constructor;
  if (__fsFlatIsObject(constructor)) {
    constructor = constructor[__fsFlatSpeciesSymbol];
    if (constructor === null) constructor = undefined;
  }
  if (constructor === undefined) {
    if (fastInfo !== undefined) fastInfo.fast = true;
    return [];
  }
  if (typeof constructor !== 'function') throw new __fsFlatTypeError('Array species must be a constructor');
  if (fastInfo !== undefined) fastInfo.fast = constructor === __fsFlatArrayConstructor;
  return new constructor(0);
}
function __fsFlattenIntoArray(target, source, sourceLength, targetIndex, depth, mapper, thisArg, original, fastTarget) {
  for (var sourceIndex = 0; sourceIndex < sourceLength; sourceIndex++) {
    if (!(sourceIndex in source)) continue;
    var element = source[sourceIndex];
    if (mapper !== undefined) element = __fsFlatCall3(mapper, thisArg, element, sourceIndex, original);
    if (depth > 0 && __fsFlatArrayIsArray(element)) {
      var elementLength = __fsFlatLength(element.length);
      targetIndex = __fsFlattenIntoArray(target, element, elementLength, targetIndex, depth === 1 / 0 ? 1 / 0 : depth - 1, undefined, undefined, original, fastTarget);
    } else {
      if (targetIndex >= 9007199254740991) throw new __fsFlatTypeError('Flattened array is too large');
      // A null species/default species creates a fresh intrinsic Array that
      // callbacks cannot reach. Its data slots can be written directly without
      // allocating/converting a descriptor on every flattened value.
      if (fastTarget && targetIndex < 2147483647) {
        __fsFlatDefineArrayDataProperty(target, targetIndex, element);
      } else {
        __fsFlatDataDescriptor.value = element;
        __fsFlatDefineProperty(target, targetIndex, __fsFlatDataDescriptor);
      }
      targetIndex++;
    }
  }
  return targetIndex;
}
var __fsArrayFlat = ({ flat(depth) {
  'use strict';
  if (this === null || this === undefined) throw new __fsFlatTypeError('Array.prototype.flat called on null or undefined');
  var source = __fsFlatObject(this);
  var sourceLength = __fsFlatLength(source.length);
  var depthNum = arguments.length === 0 || depth === undefined ? 1 : __fsFlatIntegerOrInfinity(depth);
  var target = __fsFlatSpeciesCreate(source);
  __fsFlattenIntoArray(target, source, sourceLength, 0, depthNum);
  return target;
}}).flat;
__fsFlatDefineProperty(__fsArrayFlat, 'name', { value: 'flat', configurable: true });
__fsFlatDefineProperty(__fsArrayFlat, 'length', { value: 0, configurable: true });
__fsFlatDefineProperty(__fsFlatArrayPrototype, 'flat', { value: __fsArrayFlat, writable: true, enumerable: false, configurable: true });

// Use a private source-level method name to avoid colliding with the older
// flatMap function in the prepended compatibility shim. The observable name
// below is still the required builtin name.
var __fsArrayFlatMap = ({ __fsFlatMapMethod(callbackfn) {
  'use strict';
  if (this === null || this === undefined) throw new __fsFlatTypeError('Array.prototype.flatMap called on null or undefined');
  var source = __fsFlatObject(this);
  var sourceLength = __fsFlatLength(source.length);
  if (typeof callbackfn !== 'function') throw new __fsFlatTypeError('Array.prototype.flatMap callback must be callable');
  var fastInfo = { fast: false };
  var target = __fsFlatSpeciesCreate(source, fastInfo);
  var thisArg = arguments.length > 1 ? arguments[1] : undefined;
  __fsFlattenIntoArray(target, source, sourceLength, 0, 1, callbackfn, thisArg, source, fastInfo.fast);
  return target;
}}).__fsFlatMapMethod;
__fsFlatDefineProperty(__fsArrayFlatMap, 'name', { value: 'flatMap', configurable: true });
__fsFlatDefineProperty(__fsFlatArrayPrototype, 'flatMap', { value: __fsArrayFlatMap, writable: true, enumerable: false, configurable: true });
})();
