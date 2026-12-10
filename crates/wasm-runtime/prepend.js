(function () {
  // Built-in algorithms receive their this value unchanged: a null or undefined
  // receiver must reach ToObject and throw instead of becoming the global object.
  "use strict";
  const floor = Math.floor;
  const trunc = Math.trunc;
  const $TypeError = TypeError;
  const wrapArray = function(maybeArray) {
    if (Array.isArray(maybeArray)) {
      return maybeArray;
    } else {
      return [maybeArray];
    }
  };

  const toObject = JAWSM.ToObject;
  const objectSetPrototypeOf = Object.setPrototypeOf;
  const $Object = Object;
  const $Array = Array;
  const $defineProperty = Object.defineProperty;
  const $defineArrayDataProperty = typeof __es === 'object'
    ? __es.define_array_data_property
    : undefined;
  // TODO: in core-js they split string, but I'm not sure why would that be needed
  const IndexedObject = function(arg) { return arg; };
  const lengthOfArrayLike = JAWSM.LengthOfArrayLike;
  // Keep this captured helper for other prelude algorithms that use it.
  const bind = Function.prototype.call.bind(Function.prototype.bind);
  // Captures callback and thisArg once, then forwards the ordinary three
  // callback arguments directly from the runtime's existing JSArgs frame.
  const createCall3 = JAWSM.CreateCall3;
  // The installed Array.prototype method for a kind: a native function that works on
  // an Array's dense storage when nothing it skips is observable and otherwise calls
  // the complete algorithm given here (vendor/jawsm/src/wasm.rs, Array_push and kin).
  const nativeArrayMethod = JAWSM.ArrayNativeMethod;
  // TODO: this will differ once we implement more array types
  // ArraySpeciesCreate. Ordinary results (no species constructor) are fresh intrinsic
  // arrays that take the dense write path; species results use CreateDataPropertyOrThrow.
  const $isArray = Array.isArray;
  const reflectSet = Reflect.set;
  // Compiled programs always provide __es; a runtime-only module without it never reaches the
  // species path, so the approximation below is unobservable there.
  const isConstructorValue = typeof __es === 'object'
    ? __es.is_constructor
    : function (value) { return typeof value === 'function'; };
  const arraySpeciesIsDefault = JAWSM.ArraySpeciesIsDefault;
  const arraySpeciesForeignArray = JAWSM.ArraySpeciesForeignArray;
  const arraySpeciesDirect = JAWSM.ArraySpeciesDirect;
  const arraySpeciesDefaultResult = JAWSM.ArraySpeciesDefaultResult;
  const arrayRestoreDefaultPrototype = JAWSM.ArrayRestoreDefaultPrototype;
  const arraySpeciesConstructor = function (originalArray) {
    // The runtime re-reads the intrinsic state with no user code; when it still resolves to
    // the intrinsic Array, the observable lookups below would return the same result.
    if (arraySpeciesIsDefault(originalArray)) return undefined;
    if (!$isArray(originalArray)) return undefined;
    var C = originalArray.constructor;
    // Another realm's %Array% (docs/realms.md) creates an Array of this one.
    if (arraySpeciesForeignArray(C)) C = undefined;
    if (isObject(C)) {
      C = C[$species];
      if (C === null) C = undefined;
    }
    if (C === undefined || C === $Array) return undefined;
    if (!isConstructorValue(C)) throw new $TypeError('Array species is not a constructor');
    return C;
  };
  const arraySpeciesCreate = function (originalArray, length) {
    var C = arraySpeciesConstructor(originalArray);
    return C === undefined ? new $Array(length) : new C(length);
  };
  // CreateDataPropertyOrThrow on an element of a result array. The runtime stores the element
  // directly when that is the whole effect (fs_try_create_array_data_property_any); otherwise the
  // complete define runs. No prototype is consulted on either path.
  const tryDefineArrayData = typeof __es === 'object' ? __es.try_define_array_data_property : undefined;
  // Inlined into the map and filter loops: one native call, and the complete define only on fallback.
  const createResultProperty = function (result, index, value) {
    if (index >= 2147483647 || tryDefineArrayData === undefined || !tryDefineArrayData(result, index, value)) {
      createDataProperty(result, index, value);
    }
  };
  // Set(A, "length", length, true) on a result array created by ArraySpeciesCreate.
  const setResultLength = function (result, length, ordinary) {
    if (ordinary) result.length = length;
    else if (!reflectSet(result, 'length', length)) throw new $TypeError('Cannot assign to read only length');
  };
  const push = function(target, value) {
    target.push(value);
  };
  const doesNotExceedSafeInteger = JAWSM.DoesNotExceedSafeInteger;
  const trySetArrayLength = JAWSM.TrySetArrayLength;
  const setArrayLength = function (O, length) {
    if (trySetArrayLength(O, length)) return length;
    if (Array.isArray(O) && !Object.getOwnPropertyDescriptor(O, 'length').writable) {
      throw new TypeError('Cannot set read only .length');
    }
    O.length = length;
    return length;
  };
  const isConcatSpreadable = function (O) {
    if (!isObject(O)) return false;
    var spreadable = O[Symbol.isConcatSpreadable];
    return spreadable !== undefined ? !!spreadable : Array.isArray(O);
  };
  const isCallable = function(it) {
    return typeof it == 'function';
  };
  const isObject = function(it) {
    return typeof it == 'object' ? it !== null : isCallable(it);
  };
  const createProperty = function(object, key, value) {
    object[key] = value;
  };
  const createDataProperty = function(object, key, value) {
    $defineProperty(object, key, {
      value: value,
      writable: true,
      enumerable: true,
      configurable: true
    });
  };
  const toAbsoluteIndex = JAWSM.ToAbsoluteIndex;
  const deletePropertyOrThrow = function(O, P) {
    if (!delete O[P]) throw new TypeError('Cannot delete property');
  };
  const tryToString = function(argument) {
    try {
      return String(argument);
    } catch (error) {
      return 'Object';
    }
  };
  const min = function(arg1, arg2) { return arg1 <= arg2 ? arg1 : arg2; };
  const max = function(arg1, arg2) { return arg1 >= arg2 ? arg1 : arg2; };
  const aCallable = function (argument) {
    if (isCallable(argument)) return argument;
    // IsCallable does not coerce the rejected value or invoke its conversion hooks.
    throw new $TypeError('Value is not a function');
  };
  const requireObjectCoercible = function(it) {
    if (isNullOrUndefined(it)) throw new $TypeError("Can't call method on " + it);
    return it;
  };
  const isNullOrUndefined = function(it) { return it === null || it === undefined; };
  const toIndexedObject = function(it) { return IndexedObject(requireObjectCoercible(it)); };
  const toString = JAWSM.ToString;
  const createSortedArrayDataProperty = function(array, index, value) {
    if ($defineArrayDataProperty !== undefined && index >= 0 && index < 2147483647) {
      $defineArrayDataProperty(array, index, value);
    } else {
      createDataProperty(array, index, value);
    }
  };
  const arraySlice = function(arr, start, end) {
    var length = (end === undefined ? arr.length : end) - start;
    var result = new $Array(length);
    for (var index = 0; index < length; index++) {
      createSortedArrayDataProperty(result, index, arr[start + index]);
    }
    return result;
  };
  const toIntegerOrInfinity = function (argument) {
    var number = +argument;
    return number !== number || number === 0 ? 0 : trunc(number);
  };
  const arrayFromConstructorAndList = function (Constructor, list, $length) {
    var index = 0;
    var length = arguments.length > 2 ? $length : lengthOfArrayLike(list);
    var result = new Constructor(length);
    while (length > index) createSortedArrayDataProperty(result, index, list[index++]);
    return result;
  };

  // ArrayBuffer.slice needs an unforgeable brand check and bulk byte copies.
  // Capture the intrinsic operations and well-known key before guest code can replace them.
  const $ArrayBuffer = ArrayBuffer;
  const $species = Symbol.species;
  const call = Function.prototype.call;
  // A stable generic call helper avoids reading a guest-overridable .call on
  // each array element when Array.prototype.toLocaleString dispatches.
  const callFunction = bind(call, call);
  const arrayJoin = Array.prototype.join;
  const arrayBufferCopyBytes = JAWSM.ArrayBufferCopyBytes;
  const arrayBufferByteLength = bind(
    call,
    Object.getOwnPropertyDescriptor($ArrayBuffer.prototype, 'byteLength').get
  );
  const arrayBufferDetached = bind(
    call,
    Object.getOwnPropertyDescriptor($ArrayBuffer.prototype, 'detached').get
  );

  // Copyright (c) 2014-2025 Denis Pushkarev
  // MIT license
  // From https://github.com/zloirock/core-js
  var createIterationMethod = function (TYPE) {
    var IS_MAP = TYPE === 1;
    var IS_FILTER = TYPE === 2;
    var IS_SOME = TYPE === 3;
    var IS_EVERY = TYPE === 4;
    var IS_FIND_INDEX = TYPE === 6;
    var NO_HOLES = TYPE === 5 || IS_FIND_INDEX;
    return function ($this, callbackfn, that) {
      var O = toObject($this);
      var self = IndexedObject(O);
      var length = lengthOfArrayLike(self);
      aCallable(callbackfn);
      // Calling a function identifier already supplies undefined as this;
      // binding only matters for a non-undefined thisArg and avoids one
      // wrapper allocation in the common omitted/undefined case.
      var boundFunction = that === undefined ? callbackfn : bind(callbackfn, that);
      var index = 0;
      var target = undefined;
      var toIndex = 0;
      // Arrays with the default species take the native path (Array_map and kin in
      // vendor/jawsm/src/wasm.rs); this is the complete algorithm for everything else.
      if (IS_MAP || IS_FILTER) {
        var targetLength = IS_MAP ? length : 0;
        var C = arraySpeciesConstructor(O);
        target = C === undefined ? new $Array(targetLength) : new C(targetLength);
      }
      var value, result;
      for (;length > index; index++) {
        if (NO_HOLES || index in self) {
          value = self[index];
          result = boundFunction(value, index, O);
          if (TYPE) {
            if (IS_MAP) createDataProperty(target, index, result); // map
            else if (result) switch (TYPE) {
              case 3: return true;              // some
              case 5: return value;             // find
              case 6: return index;             // findIndex
              case 2: createDataProperty(target, toIndex, value); toIndex++; // filter
            } else if (TYPE === 4 && !result) {
              return false;                     // every
            }
          }
        }
      }
      return IS_FIND_INDEX ? -1 : IS_SOME || IS_EVERY ? IS_EVERY : target;
    };
  };

  const createIterationFromLastMethod = function (TYPE) {
    var IS_FIND_LAST_INDEX = TYPE === 1;
    return function ($this, callbackfn, that) {
      var O = toObject($this);
      var self = IndexedObject(O);
      var index = lengthOfArrayLike(self);
      aCallable(callbackfn);
      var invoke = createCall3(callbackfn, that);
      var value, result;
      while (index-- > 0) {
        value = self[index];
        result = invoke(value, index, O);
        if (result) switch (TYPE) {
          case 0: return value; // findLast
          case 1: return index; // findLastIndex
        }
      }
      return IS_FIND_LAST_INDEX ? -1 : undefined;
    };
  };

  var createIncludesMethod = function (IS_INCLUDES) {
    return function ($this, el, fromIndex) {
      var O = toIndexedObject($this);
      var length = lengthOfArrayLike(O);
      if (length === 0) return !IS_INCLUDES && -1;
      var index = toAbsoluteIndex(fromIndex, length);
      var value;
      // Array#includes uses SameValueZero equality algorithm
      // eslint-disable-next-line no-self-compare -- NaN check
      if (IS_INCLUDES && el !== el) while (length > index) {
        value = O[index++];
        // eslint-disable-next-line no-self-compare -- NaN check
        if (value !== value) return true;
      // Array#indexOf ignores holes, Array#includes - not
      } else for (;length > index; index++) {
        if ((IS_INCLUDES || index in O) && O[index] === el) return IS_INCLUDES || index || 0;
      } return !IS_INCLUDES && -1;
    };
  };

  // `Array.prototype.{ reduce, reduceRight }` methods implementation
  const REDUCE_EMPTY = 'Reduce of empty array with no initial value';
  var createReduceMethod = function (IS_RIGHT) {
    return function (that, callbackfn, argumentsLength, memo) {
      var O = toObject(that);
      var self = IndexedObject(O);
      var length = lengthOfArrayLike(O);
      aCallable(callbackfn);
      if (length === 0 && argumentsLength < 2) throw new $TypeError(REDUCE_EMPTY);
      var index = IS_RIGHT ? length - 1 : 0;
      var i = IS_RIGHT ? -1 : 1;
      if (argumentsLength < 2) while (true) {
        if (index in self) {
          memo = self[index];
          index += i;
          break;
        }
        index += i;
        if (IS_RIGHT ? index < 0 : length <= index) {
          throw new $TypeError(REDUCE_EMPTY);
        }
      }
      for (;IS_RIGHT ? index >= 0 : length > index; index += i) if (index in self) {
        memo = callbackfn(memo, self[index], index, O);
      }
      return memo;
    };
  };

  // `FlattenIntoArray` abstract operation. src/iterables.js replaces flat and flatMap
  // with its own complete algorithms; these remain for programs compiled without it
  // (the native TypeScript path).
  // https://tc39.github.io/proposal-flatMap/#sec-FlattenIntoArray
  var flattenIntoArray = function (target, original, source, sourceLen, start, depth, mapper, thisArg) {
    var targetIndex = start;
    var sourceIndex = 0;
    var mapFn = mapper ? bind(mapper, thisArg) : false;
    var element, elementLen;

    while (sourceIndex < sourceLen) {
      if (sourceIndex in source) {
        element = mapFn ? mapFn(source[sourceIndex], sourceIndex, original) : source[sourceIndex];

        if (depth > 0 && $isArray(element)) {
          elementLen = lengthOfArrayLike(element);
          targetIndex = flattenIntoArray(target, original, element, elementLen, targetIndex, depth - 1, undefined, undefined) - 1;
        } else {
          doesNotExceedSafeInteger(targetIndex + 1);
          createResultProperty(target, targetIndex, element);
        }

        targetIndex++;
      }
      sourceIndex++;
    }
    return targetIndex;
  };

  const sort = function (array, comparefn) {
    var length = array.length;

    if (length < 8) {
      // insertion sort
      var i = 1;
      var element, j;

      while (i < length) {
        j = i;
        element = array[i];
        // The working list is internal: its writes are defines, which never reach an inherited setter.
        while (j && comparefn(array[j - 1], element) > 0) {
          createResultProperty(array, j, array[j - 1]);
          j--;
        }
        if (j !== i++) createResultProperty(array, j, element);
      }
    } else {
      // merge sort
      var middle = floor(length / 2);
      var left = sort(arraySlice(array, 0, middle), comparefn);
      var right = sort(arraySlice(array, middle), comparefn);
      var llength = left.length;
      var rlength = right.length;
      var lindex = 0;
      var rindex = 0;

      while (lindex < llength || rindex < rlength) {
        var target = lindex + rindex;
        var merged = (lindex < llength && rindex < rlength)
          ? comparefn(left[lindex], right[rindex]) <= 0 ? left[lindex++] : right[rindex++]
          : lindex < llength ? left[lindex++] : right[rindex++];
        createResultProperty(array, target, merged);
      }
    }

    return array;
  };

  let includes = createIncludesMethod(true);
  if (typeof Array.prototype.includes !== "function") {
    const includesMethod = { includes(el /* , fromIndex = 0 */) {
      "use strict";
      return includes(this, el, arguments.length > 1 ? arguments[1] : undefined);
    }}.includes;
    Object.defineProperty(Array.prototype, "includes", {
      writable: true, configurable: true, value: includesMethod
    });
  }

  // Without ECMA-402, invoke each non-nullish element's toLocaleString with no
  // arguments; this runtime chooses comma as its implementation-defined list separator.
  const arrayToLocaleString = { toLocaleString() {
    "use strict";
    var O = toObject(this);
    var length = lengthOfArrayLike(O);
    if (length === 0) return '';
    var chunks = [];
    objectSetPrototypeOf(chunks, null);
    var chunkCount = 0;
    var chunk = '';
    for (var index = 0; index < length; index++) {
      if (index > 0) chunk += ',';
      var element = O[index];
      if (!isNullOrUndefined(element)) {
        var method = element.toLocaleString;
        aCallable(method);
        chunk += toString(callFunction(method, element));
      }
      // Bound repeated string-copy work while avoiding storage proportional to
      // the input's claimed length. A throwing early getter needs no capacity
      // reservation for the remaining array-like range.
      if ((index & 255) === 255) {
        chunks[chunkCount++] = chunk;
        chunk = '';
      }
    }
    if (chunk !== '') chunks[chunkCount++] = chunk;
    // Every full chunk contains at least 255 separator characters, so the
    // chunk array stays far below its index limit before the output string's
    // own runtime length limit is reached.
    return callFunction(arrayJoin, chunks, '');
  }}.toLocaleString;
  Object.defineProperty(Array.prototype, "toLocaleString", {
    writable: true, configurable: true, value: arrayToLocaleString
  });

  let findLast = createIterationFromLastMethod(0);
  const findLastMethod = {
    findLast(callbackfn) {
      "use strict";
      return findLast(this, callbackfn, arguments.length > 1 ? arguments[1] : undefined);
    }
  }.findLast;
  Object.defineProperty(Array.prototype, "findLast", {
    writable: true, configurable: true,
    value: nativeArrayMethod(13, findLastMethod)
  });

  let findLastIndex = createIterationFromLastMethod(1);
  const findLastIndexMethod = {
    findLastIndex(callbackfn) {
      "use strict";
      return findLastIndex(this, callbackfn, arguments.length > 1 ? arguments[1] : undefined);
    }
  }.findLastIndex;
  Object.defineProperty(Array.prototype, "findLastIndex", {
    writable: true, configurable: true,
    value: nativeArrayMethod(14, findLastIndexMethod)
  });

  let forEach = createIterationMethod(0);
  Object.defineProperty(Array.prototype, "forEach", {
    writable: true, configurable: true,
    value: nativeArrayMethod(6, ({ forEach(callbackFn, thisArg = undefined) {
      return forEach(this, callbackFn, thisArg);
    } }).forEach)
  });

  let map = createIterationMethod(1);
  Object.defineProperty(Array.prototype, "map", {
    writable: true, configurable: true,
    value: nativeArrayMethod(7, ({ map(callbackFn, thisArg = undefined) {
      return map(this, callbackFn, thisArg);
    } }).map)
  });

  let filter = createIterationMethod(2);
  Object.defineProperty(Array.prototype, "filter", {
    writable: true, configurable: true,
    value: nativeArrayMethod(8, ({ filter(callbackFn, thisArg = undefined) {
      return filter(this, callbackFn, thisArg);
    } }).filter)
  });

  let some = createIterationMethod(3);
  Object.defineProperty(Array.prototype, "some", {
    writable: true, configurable: true,
    value: nativeArrayMethod(9, ({ some(callbackFn, thisArg = undefined) {
      return some(this, callbackFn, thisArg);
    } }).some)
  });

  let everyIteration = createIterationMethod(4);
  let everyMethod = { every(callbackFn) {
    "use strict";
    return everyIteration(this, callbackFn, arguments.length > 1 ? arguments[1] : undefined);
  }}.every;
  Object.defineProperty(everyMethod, "name", { value: "every", configurable: true });
  Object.defineProperty(Array.prototype, "every", {
    writable: true, configurable: true,
    value: nativeArrayMethod(10, everyMethod)
  });

  let find = createIterationMethod(5);
  Object.defineProperty(Array.prototype, "find", {
    writable: true, configurable: true,
    value: nativeArrayMethod(11, ({ find(callbackFn, thisArg = undefined) {
      return find(this, callbackFn, thisArg);
    } }).find)
  });

  let findIndex = createIterationMethod(6);
  Object.defineProperty(Array.prototype, "findIndex", {
    writable: true, configurable: true,
    value: nativeArrayMethod(12, ({ findIndex(callbackFn, thisArg = undefined) {
      return findIndex(this, callbackFn, thisArg);
    } }).findIndex)
  });

  Object.defineProperty(Array.prototype, "push", {
    writable: true, configurable: true,
    value: nativeArrayMethod(0, ({ push(item /* , ...items */) {
      "use strict";
      var O = toObject(this);
      var len = lengthOfArrayLike(O);
      var argCount = arguments.length;
      doesNotExceedSafeInteger(len + argCount);
      for (var i = 0; i < argCount; i++) {
        O[len] = arguments[i];
        len++;
      }
      setArrayLength(O, len);
      return len;
    } }).push)
  });

  Object.defineProperty(Array.prototype, "pop", {
    writable: true, configurable: true,
    value: nativeArrayMethod(1, ({ pop() {
      "use strict";
      var O = toObject(this);
      var len = lengthOfArrayLike(O);
      if (len == 0) {
        setArrayLength(O, 0);
        return undefined;
      } else {
        const value = O[len - 1];
        deletePropertyOrThrow(O, len - 1);
        setArrayLength(O, len - 1);
        return value;
      }
    } }).pop)
  });

  Object.defineProperty(Array.prototype, "concat", {
    writable: true, configurable: true,
    value: nativeArrayMethod(19, ({ concat(arg) {
      var O = toObject(this);
      var C = arraySpeciesConstructor(O);
      var ordinary = C === undefined;
      var A = ordinary ? new $Array(0) : new C(0);
      var n = 0;
      var i, k, length, len, E;
      for (i = -1, length = arguments.length; i < length; i++) {
        E = i === -1 ? O : arguments[i];
        if (isConcatSpreadable(E)) {
          len = lengthOfArrayLike(E);
          doesNotExceedSafeInteger(n + len);
          for (k = 0; k < len; k++, n++) if (k in E) createResultProperty(A, n, E[k]);
        } else {
          doesNotExceedSafeInteger(n + 1);
          // TODO: using n++ as an argument results in a WASM error
          createResultProperty(A, n, E);
          n++;
        }
      }
      setResultLength(A, n, ordinary);
      return A;
    } }).concat)
  });

  Object.defineProperty(Array.prototype, "copyWithin", {
    writable: true, configurable: true,
    value: ({ copyWithin(target, start) {
      'use strict';
      var O = toObject(this);
      var len = lengthOfArrayLike(O);
      var to = toAbsoluteIndex(arguments.length > 0 ? target : undefined, len);
      var from = toAbsoluteIndex(arguments.length > 1 ? start : undefined, len);
      var end = arguments.length > 2 ? arguments[2] : undefined;
      var count = min((end === undefined ? len : toAbsoluteIndex(end, len)) - from, len - to);
      var inc = 1;
      if (from < to && to < from + count) {
        inc = -1;
        from += count - 1;
        to += count - 1;
      }
      while (count-- > 0) {
        if (from in O) O[to] = O[from];
        else deletePropertyOrThrow(O, to);
        to += inc;
        from += inc;
      }
      return O;
    } }).copyWithin
  });

  Object.defineProperty(Array.prototype, "fill", {
    writable: true, configurable: true,
    value: nativeArrayMethod(21, ({ fill(value /* , start = 0, end = @length */) {
      "use strict";
      var O = toObject(this);
      var length = lengthOfArrayLike(O);
      var argumentsLength = arguments.length;
      var index = toAbsoluteIndex(argumentsLength > 1 ? arguments[1] : undefined, length);
      var end = argumentsLength > 2 ? arguments[2] : undefined;
      var endPos = end === undefined ? length : toAbsoluteIndex(end, length);
      while (endPos > index) O[index++] = value;
      return O;
    } }).fill)
  });

  // `Array.prototype.flat` method
  // https://tc39.es/ecma262/#sec-array.prototype.flat
  Object.defineProperty(Array.prototype, "flat", {
    writable: true, configurable: true,
    value: ({ flat(/* depthArg = 1 */) {
      var depthArg = arguments.length ? arguments[0] : undefined;
      var O = toObject(this);
      var sourceLen = lengthOfArrayLike(O);
      var C = arraySpeciesConstructor(O);
      var ordinary = C === undefined;
      var A = ordinary ? new $Array(0) : new C(0);
      flattenIntoArray(A, O, O, sourceLen, 0, depthArg === undefined ? 1 : toIntegerOrInfinity(depthArg), undefined, undefined);
      return A;
    } }).flat
  });

  // `Array.prototype.flatMap` method
  // https://tc39.es/ecma262/#sec-array.prototype.flatmap
  Object.defineProperty(Array.prototype, "flatMap", {
    writable: true, configurable: true,
    value: nativeArrayMethod(18, ({ flatMap(callbackfn /* , thisArg */) {
      var O = toObject(this);
      var sourceLen = lengthOfArrayLike(O);
      var A;
      aCallable(callbackfn);
      var C = arraySpeciesConstructor(O);
      var ordinary = C === undefined;
      A = ordinary ? new $Array(0) : new C(0);
      flattenIntoArray(A, O, O, sourceLen, 0, 1, callbackfn, arguments.length > 1 ? arguments[1] : undefined);
      return A;
    } }).flatMap)
  });

  // `Array.prototype.reduce` method
  // https://tc39.es/ecma262/#sec-array.prototype.reduce
  const leftReduce = createReduceMethod(false);
  Object.defineProperty(Array.prototype, "reduce", {
    writable: true, configurable: true,
    value: nativeArrayMethod(15, ({ reduce(callbackfn /* , initialValue */) {
      var length = arguments.length;
      return leftReduce(this, callbackfn, length, length > 1 ? arguments[1] : undefined);
    } }).reduce)
  });

  // `Array.prototype.reduceRight` method
  // https://tc39.es/ecma262/#sec-array.prototype.reduceright
  const rightReduce = createReduceMethod(true);
  Object.defineProperty(Array.prototype, "reduceRight", {
    writable: true, configurable: true,
    value: nativeArrayMethod(16, ({ reduceRight(callbackfn /* , initialValue */) {
      return rightReduce(this, callbackfn, arguments.length, arguments.length > 1 ? arguments[1] : undefined);
    } }).reduceRight)
  });

  // `Array.prototype.reverse` method
  // https://tc39.es/ecma262/#sec-array.prototype.reverse
  Object.defineProperty(Array.prototype, "reverse", {
    writable: true, configurable: true,
    value: nativeArrayMethod(20, ({ reverse() {
      "use strict";
      var O = toObject(this);
      var len = lengthOfArrayLike(O);

      let lower = 0;
      while (lower < len - lower - 1) {
        let upper = len - lower - 1;
        let lowerExists = lower in O;
        let lowerValue = lowerExists ? O[lower] : undefined;
        let upperExists = upper in O;
        let upperValue = upperExists ? O[upper] : undefined;
        if (lowerExists && upperExists) { O[lower] = upperValue; O[upper] = lowerValue; }
        else if (!lowerExists && upperExists) { O[lower] = upperValue; deletePropertyOrThrow(O, upper); }
        else if (lowerExists && !upperExists) { deletePropertyOrThrow(O, lower); O[upper] = lowerValue; }
        lower++;
      }
      return O;
    } }).reverse)
  });

  // `Array.prototype.shift` method
  // https://tc39.es/ecma262/#sec-array.prototype.shift
  Object.defineProperty(Array.prototype, "shift", {
    writable: true, configurable: true,
    value: nativeArrayMethod(2, ({ shift() {
      "use strict";
      var O = toObject(this);
      var len = lengthOfArrayLike(O);

      if (len === 0) { setArrayLength(O, 0); return undefined; }
      const result = O[0];
      let i = 1;
      while (i < len) {
        if (i in O) O[i - 1] = O[i];
        else deletePropertyOrThrow(O, i - 1);
        i++;
      }
      deletePropertyOrThrow(O, len - 1);
      setArrayLength(O, len - 1);
      return result;
    } }).shift)
  });

  // `Array.prototype.unshift` method
  // https://tc39.es/ecma262/#sec-array.prototype.unshift
  Object.defineProperty(Array.prototype, "unshift", {
    writable: true, configurable: true,
    value: nativeArrayMethod(3, ({ unshift(item /* , ...items */) {
      "use strict";
      var O = toObject(this);
      var len = lengthOfArrayLike(O);

      var argCount = arguments.length;
      doesNotExceedSafeInteger(len + argCount);
      // With no items nothing moves; only the length is written (Set(O, "length", len, true)).
      if (argCount > 0) {
        for (var i = len - 1; i >= 0; i--) {
          if (i in O) O[i + argCount] = O[i];
          else deletePropertyOrThrow(O, i + argCount);
        }
        for (var j = 0; j < argCount; j++) {
          O[j] = arguments[j];
        }
      }
      setArrayLength(O, len + argCount);
      return len + argCount;
    } }).unshift)
  });

  // `Array.prototype.slice` method
  // https://tc39.es/ecma262/#sec-array.prototype.slice
  Object.defineProperty(Array.prototype, "slice", {
    writable: true, configurable: true,
    value: nativeArrayMethod(5, ({ slice(start, end) {
      var O = toObject(this);
      var length = lengthOfArrayLike(O);
      var k = toAbsoluteIndex(start, length);
      var fin = toAbsoluteIndex(end === undefined ? length : end, length);
      var count = max(fin - k, 0);
      var result = arraySpeciesDefaultResult(O, count);
      var direct = result !== undefined && result !== null;
      var ordinary = direct;
      if (!direct) {
        var C = arraySpeciesConstructor(O);
        ordinary = C === undefined;
        result = ordinary ? new $Array(count) : new C(count);
      }
      var n = 0;
      if (direct) {
        for (; k < fin; k++, n++) if (k in O) result[n] = O[k];
        arrayRestoreDefaultPrototype(result);
      } else {
        for (; k < fin; k++, n++) if (k in O) createResultProperty(result, n, O[k]);
      }
      setResultLength(result, n, ordinary);
      return result;
    } }).slice)
  });

  var getSortCompare = function (comparefn) {
    return function (x, y) {
      if (x === undefined && y === undefined) return 0;
      if (y === undefined) return -1;
      if (x === undefined) return 1;
      if (comparefn !== undefined) return +comparefn(x, y) || 0;
      var xString = toString(x);
      var yString = toString(y);
      return xString > yString ? 1 : xString < yString ? -1 : 0;
    };
  };

  // `Array.prototype.sort` method
  // https://tc39.es/ecma262/#sec-array.prototype.sort
  Object.defineProperty(Array.prototype, "sort", {
    writable: true, configurable: true,
    value: nativeArrayMethod(17, ({ sort(comparefn) {
      "use strict";
      if (comparefn !== undefined) aCallable(comparefn);

      var array = toObject(this);

      var items = [];
      var arrayLength = lengthOfArrayLike(array);
      var itemsLength, index;
      var itemCount = 0;

      for (index = 0; index < arrayLength; index++) {
        if (index in array) {
          createResultProperty(items, itemCount, array[index]);
          itemCount++;
        }
      }

      sort(items, getSortCompare(comparefn));

      itemsLength = lengthOfArrayLike(items);
      index = 0;

      while (index < itemsLength) array[index] = items[index++];
      while (index < arrayLength) deletePropertyOrThrow(array, index++);

      return array;
    } }).sort)
  });
  // toSorted sorts its fresh copy with the intrinsic sort, captured here
  // before guest code can replace Array.prototype.sort.
  const sortArray = bind(call, Array.prototype.sort);

  // `Array.prototype.splice` method
  // https://tc39.es/ecma262/#sec-array.prototype.splice
  Object.defineProperty(Array.prototype, "splice", {
    writable: true, configurable: true,
    value: nativeArrayMethod(4, ({ splice(start, deleteCount /* , ...items */) {
      "use strict";
      var O = toObject(this);
      var len = lengthOfArrayLike(O);
      var actualStart = toAbsoluteIndex(start, len);
      var argumentsLength = arguments.length;
      var insertCount, actualDeleteCount, A, k, from, to;
      if (argumentsLength === 0) {
        // TODO: the form below failed
        //insertCount = actualDeleteCount = 0;
        insertCount = 0;
        actualDeleteCount = 0;
      } else if (argumentsLength === 1) {
        insertCount = 0;
        actualDeleteCount = len - actualStart;
      } else {
        insertCount = argumentsLength - 2;
        actualDeleteCount = min(max(toIntegerOrInfinity(deleteCount), 0), len - actualStart);
      }
      doesNotExceedSafeInteger(len + insertCount - actualDeleteCount);
      var C = arraySpeciesConstructor(O);
      var ordinary = C === undefined;
      A = ordinary ? new $Array(actualDeleteCount) : new C(actualDeleteCount);
      for (k = 0; k < actualDeleteCount; k++) {
        from = actualStart + k;
        if (from in O) createResultProperty(A, k, O[from]);
      }
      setResultLength(A, actualDeleteCount, ordinary);
      if (insertCount < actualDeleteCount) {
        for (k = actualStart; k < len - actualDeleteCount; k++) {
          from = k + actualDeleteCount;
          to = k + insertCount;
          if (from in O) O[to] = O[from];
          else deletePropertyOrThrow(O, to);
        }
        for (k = len; k > len - actualDeleteCount + insertCount; k--) deletePropertyOrThrow(O, k - 1);
      } else if (insertCount > actualDeleteCount) {
        for (k = len - actualDeleteCount; k > actualStart; k--) {
          from = k + actualDeleteCount - 1;
          to = k + insertCount - 1;
          if (from in O) O[to] = O[from];
          else deletePropertyOrThrow(O, to);
        }
      }
      for (k = 0; k < insertCount; k++) {
        O[k + actualStart] = arguments[k + 2];
      }
      setArrayLength(O, len - actualDeleteCount + insertCount);
      return A;
    } }).splice)
  });

  // `Array.prototype.toSorted` method
  // https://tc39.es/ecma262/#sec-array.prototype.toSorted
  Object.defineProperty(Array.prototype, "toSorted", {
    writable: true, configurable: true,
    value: nativeArrayMethod(25, ({ toSorted(compareFn) {
      if (compareFn !== undefined) aCallable(compareFn);
      var O = toObject(this);
      var length = lengthOfArrayLike(O);
      var A = arrayFromConstructorAndList($Array, O, length);
      return sortArray(A, compareFn);
    } }).toSorted)
  });

  // `Array.prototype.toSpliced` method
  // https://tc39.es/ecma262/#sec-array.prototype.toSpliced
  Object.defineProperty(Array.prototype, "toSpliced", {
    writable: true, configurable: true,
    value: nativeArrayMethod(23, ({ toSpliced(start, deleteCount) {
      'use strict';
      var O = toObject(this);
      var len = lengthOfArrayLike(O);
      var argumentCount = arguments.length;
      var relativeStart = argumentCount > 0 ? toIntegerOrInfinity(start) : 0;
      var actualStart = relativeStart === -Infinity ? 0 :
        relativeStart < 0 ? max(len + relativeStart, 0) : min(relativeStart, len);
      var actualDeleteCount = argumentCount === 0 ? 0 : argumentCount === 1 ?
        len - actualStart : min(max(toIntegerOrInfinity(deleteCount), 0), len - actualStart);
      var insertCount = max(argumentCount - 2, 0);
      var newLen = len + insertCount - actualDeleteCount;
      doesNotExceedSafeInteger(newLen);
      var A = new $Array(newLen);
      var descriptor = {writable: true, enumerable: true, configurable: true, value: undefined};
      var k = 0;
      while (k < actualStart) {
        descriptor.value = O[k];
        callFunction($defineProperty, $Object, A, k, descriptor);
        k++;
      }
      var item = 0;
      while (item < insertCount) {
        descriptor.value = arguments[item + 2];
        callFunction($defineProperty, $Object, A, actualStart + item, descriptor);
        item++;
      }
      k = actualStart + actualDeleteCount;
      while (k < len) {
        descriptor.value = O[k];
        callFunction($defineProperty, $Object, A, k - actualDeleteCount + insertCount, descriptor);
        k++;
      }
      return A;
    } }).toSpliced)
  });


  // Populate the standard Array unscopables list. Preserve the intrinsic
  // object's identity if the host runtime already supplied it.
  var arrayUnscopables = Array.prototype[Symbol.unscopables];
  if (arrayUnscopables === undefined) {
    arrayUnscopables = Object.create(null);
    $defineProperty(Array.prototype, Symbol.unscopables, {
      configurable: true, value: arrayUnscopables
    });
  }
  var arrayUnscopableNames = ["at", "copyWithin", "entries", "fill", "find", "findIndex",
    "findLast", "findLastIndex", "flat", "flatMap", "includes", "keys", "toReversed",
    "toSorted", "toSpliced", "values"];
  for (var unscopableIndex = 0; unscopableIndex < arrayUnscopableNames.length; unscopableIndex++) {
    $defineProperty(arrayUnscopables, arrayUnscopableNames[unscopableIndex], {
      configurable: true, enumerable: true, writable: true, value: true
    });
  }

  // `Array.prototype.with` method
  // https://tc39.es/ecma262/#sec-array.prototype.with
  Object.defineProperty(Array.prototype, "with", {
    writable: true, configurable: true,
    value: function(index, value) {
      var O = toIndexedObject(this);
      var len = lengthOfArrayLike(O);
      var relativeIndex = toIntegerOrInfinity(index);
      var actualIndex = relativeIndex < 0 ? len + relativeIndex : relativeIndex;
      if (actualIndex >= len || actualIndex < 0) throw new $RangeError('Incorrect index');
      var A = new Array(len);
      var k = 0;
      for (; k < len; k++) A[k] = k === actualIndex ? value : O[k];
      return A;
    }
  });

  // `ArrayBuffer.prototype.slice` method.
  const arrayBufferSpeciesGetter = Object.getOwnPropertyDescriptor({
    get [$species]() { return this; }
  }, $species).get;
  Object.defineProperty($ArrayBuffer, $species, {
    configurable: true,
    get: arrayBufferSpeciesGetter
  });
  const arrayBufferSlice = {
    slice(start, end) {
      var O = this;
      var length = arrayBufferByteLength(O);
      if (arrayBufferDetached(O)) throw new $TypeError('ArrayBuffer is detached');
      var relativeStart = start === undefined ? 0 : toIntegerOrInfinity(start);
      var first = relativeStart === -Infinity ? 0 : relativeStart < 0 ? max(length + relativeStart, 0) : min(relativeStart, length);
      var relativeEnd = end === undefined ? length : toIntegerOrInfinity(end);
      var final = relativeEnd === -Infinity ? 0 : relativeEnd < 0 ? max(length + relativeEnd, 0) : min(relativeEnd, length);
      var newLength = max(final - first, 0);
      var C = O.constructor;
      if (C === undefined) C = $ArrayBuffer;
      else {
        if (!isObject(C)) throw new $TypeError('ArrayBuffer constructor must be an object');
        var species = C[$species];
        C = species === undefined || species === null ? $ArrayBuffer : species;
      }
      if (!isCallable(C)) throw new $TypeError('ArrayBuffer species is not a constructor');
      var target = new C(newLength);
      if (arrayBufferDetached(target)) throw new $TypeError('ArrayBuffer species result is detached');
      if (target === O) throw new $TypeError('ArrayBuffer species returned the source buffer');
      var targetLength = arrayBufferByteLength(target);
      if (newLength > targetLength) throw new $TypeError('ArrayBuffer species result is too small');
      if (arrayBufferDetached(O)) throw new $TypeError('ArrayBuffer is detached');
      var sourceLength = arrayBufferByteLength(O);
      var copyLength = min(newLength, max(sourceLength - first, 0));
      if (copyLength > 0) {
        arrayBufferCopyBytes(O, first, target, 0, copyLength);
      }
      return target;
    }
  }.slice;
  Object.defineProperty($ArrayBuffer.prototype, "slice", {
    value: arrayBufferSlice,
    writable: true,
    configurable: true
  });
})();
