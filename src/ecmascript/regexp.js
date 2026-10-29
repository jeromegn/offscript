// RegExp, its prototype methods, %RegExpStringIteratorPrototype% and
// String.prototype.matchAll (ECMA-262 §22.2). Matching runs in the embedded
// engine through the private __es helpers; see docs/regexp-engine.md.
var RegExp = (function (es, ObjectIntrinsic, TypeErrorIntrinsic, SymbolIntrinsic) {
  'use strict';
  var defineProperty = ObjectIntrinsic.defineProperty;
  var getOwnPropertyDescriptor = ObjectIntrinsic.getOwnPropertyDescriptor;
  var objectIs = ObjectIntrinsic.is;
  var callFunction = Function.prototype.call.bind(Function.prototype.call);
  var reflectApply = Reflect.apply;
  var StringIntrinsic = String;
  var markBuiltin = es.promise_static_builtin;
  var alloc = es.regexp_alloc;
  var initialize = es.regexp_initialize;
  var hasSlot = es.regexp_has_slot;
  var originalSource = es.regexp_source;
  var originalFlags = es.regexp_flags;
  var flagBits = es.regexp_flag_bits;
  var matchAt = es.regexp_match_at;
  var lastEnd = es.regexp_last_end;
  var register = es.regexp_register;
  var execIsBuiltin = es.regexp_exec_is_builtin;
  var nativeSplit = es.regexp_split;
  var nativeReplaceGlobal = es.regexp_replace_global;
  var nativeMatchGlobal = es.regexp_match_global;
  var testAt = es.regexp_test_at;
  var arrayJoin = Array.prototype.join;
  // CreateDataProperty: never an inherited indexed setter.
  var defineIndex = es.define_array_data_property;
  var stringSlice = String.prototype.slice;
  var stringIndexOf = String.prototype.indexOf;
  var charCodeAt = String.prototype.charCodeAt;
  var fromCharCode = String.fromCharCode;
  var numberToString = Number.prototype.toString;
  var symbolMatch = SymbolIntrinsic.match;
  var symbolMatchAll = SymbolIntrinsic.matchAll;
  var symbolReplace = SymbolIntrinsic.replace;
  var symbolSearch = SymbolIntrinsic.search;
  var symbolSplit = SymbolIntrinsic.split;
  var symbolSpecies = SymbolIntrinsic.species;
  var symbolIterator = SymbolIntrinsic.iterator;
  var IteratorPrototype = ObjectIntrinsic.getPrototypeOf(ObjectIntrinsic.getPrototypeOf([][symbolIterator]()));
  var MAX_LENGTH = 9007199254740991;

  function isObject(value) {
    return (typeof value === 'object' && value !== null) || typeof value === 'function';
  }
  function toLength(value) {
    var number = +value;
    if (number !== number || number <= 0) return 0;
    if (number === Infinity) return MAX_LENGTH;
    number = number < 0 ? -Math.floor(-number) : Math.floor(number);
    return number > MAX_LENGTH ? MAX_LENGTH : number;
  }
  function toString(value) {
    if (typeof value === 'string') return value;
    if (typeof value === 'symbol') throw new TypeErrorIntrinsic('Cannot convert a Symbol value to a string');
    return StringIntrinsic(value);
  }
  function requireRegExp(value, name) {
    if (!hasSlot(value)) throw new TypeErrorIntrinsic('RegExp.prototype.' + name + ' requires a RegExp object');
  }
  function requireObject(value, name) {
    if (!isObject(value)) throw new TypeErrorIntrinsic('RegExp.prototype.' + name + ' requires an object receiver');
  }
  function advanceStringIndex(string, index, unicode) {
    if (!unicode || index + 1 >= string.length) return index + 1;
    var lead = callFunction(charCodeAt, string, index);
    if (lead < 0xD800 || lead > 0xDBFF) return index + 1;
    var trail = callFunction(charCodeAt, string, index + 1);
    return trail >= 0xDC00 && trail <= 0xDFFF ? index + 2 : index + 1;
  }
  function speciesConstructor(object, fallback) {
    var constructor = object.constructor;
    if (constructor === undefined) return fallback;
    if (!isObject(constructor)) throw new TypeErrorIntrinsic('object.constructor is not an object');
    var species = constructor[symbolSpecies];
    if (species === undefined || species === null) return fallback;
    if (es.is_constructor(species)) return species;
    throw new TypeErrorIntrinsic('object.constructor[Symbol.species] is not a constructor');
  }

  // RegExpInitialize after RegExpAlloc.
  function regExpInitialize(object, pattern, flags) {
    var source = pattern === undefined ? '' : toString(pattern);
    var flagString = flags === undefined ? '' : toString(flags);
    initialize(object, source, flagString);
    object.lastIndex = 0;
    return object;
  }

  function RegExp(pattern, flags) {
    var patternIsRegExp = isRegExp(pattern);
    var object;
    if (new.target === undefined) {
      if (patternIsRegExp && flags === undefined && pattern.constructor === RegExp) return pattern;
    }
    var source, flagValue;
    if (hasSlot(pattern)) {
      source = originalSource(pattern);
      flagValue = flags === undefined ? originalFlags(pattern) : flags;
    } else if (patternIsRegExp) {
      source = pattern.source;
      flagValue = flags === undefined ? pattern.flags : flags;
    } else {
      source = pattern;
      flagValue = flags;
    }
    if (new.target === undefined) {
      object = ObjectIntrinsic.create(prototype);
    } else {
      object = this;
    }
    alloc(object);
    return regExpInitialize(object, source, flagValue);
  }
  var prototype = RegExp.prototype;

  function isRegExp(value) {
    if (!isObject(value)) return false;
    var matcher = value[symbolMatch];
    if (matcher !== undefined) return !!matcher;
    return hasSlot(value);
  }

  // RegExpBuiltinExec
  function builtinExec(regexp, string) {
    var lastIndex = toLength(regexp.lastIndex);
    var bits = flagBits(regexp);
    var global = (bits & 2) !== 0;
    var sticky = (bits & 128) !== 0;
    if (!global && !sticky) lastIndex = 0;
    if (lastIndex > string.length) {
      if (global || sticky) regexp.lastIndex = 0;
      return null;
    }
    var result = matchAt(regexp, string, lastIndex, sticky);
    if (result === null) {
      if (global || sticky) regexp.lastIndex = 0;
      return null;
    }
    if (global || sticky) regexp.lastIndex = lastEnd();
    return result;
  }

  // RegExpBuiltinExec(R, S) !== null, without the match array.
  function builtinTest(regexp, string) {
    var lastIndex = toLength(regexp.lastIndex);
    var bits = flagBits(regexp);
    var global = (bits & 2) !== 0;
    var sticky = (bits & 128) !== 0;
    if (!global && !sticky) lastIndex = 0;
    if (lastIndex > string.length || !testAt(regexp, string, lastIndex, sticky)) {
      if (global || sticky) regexp.lastIndex = 0;
      return false;
    }
    if (global || sticky) regexp.lastIndex = lastEnd();
    return true;
  }

  // RegExpExec
  function regExpExec(regexp, string) {
    var exec = regexp.exec;
    if (typeof exec === 'function') {
      var result = callFunction(exec, regexp, string);
      if (result !== null && !isObject(result)) throw new TypeErrorIntrinsic('RegExp exec method returned something other than an Object or null');
      return result;
    }
    requireRegExp(regexp, 'exec');
    return builtinExec(regexp, string);
  }

  function escapePattern(source) {
    if (source === '') return '(?:)';
    var result = '';
    var inClass = false;
    for (var i = 0; i < source.length; i++) {
      var c = source[i];
      if (c === '\\') {
        result += c;
        if (i + 1 < source.length) {
          i++;
          c = source[i];
        } else {
          continue;
        }
      } else if (c === '/' && !inClass) {
        c = '\\/';
      } else if (c === '[') {
        inClass = true;
      } else if (c === ']') {
        inClass = false;
      }
      if (c === '\n') c = '\\n';
      else if (c === '\r') c = '\\r';
      else if (c === ' ') c = '\\u2028';
      else if (c === ' ') c = '\\u2029';
      result += c;
    }
    return result;
  }

  // GetSubstitution
  function getSubstitution(matched, string, position, captures, namedCaptures, template) {
    var result = '';
    var length = template.length;
    var stringLength = string.length;
    var i = 0;
    while (i < length) {
      var dollar = callFunction(stringIndexOf, template, '$', i);
      if (dollar < 0 || dollar + 1 >= length) break;
      result += callFunction(stringSlice, template, i, dollar);
      i = dollar;
      var next = template[i + 1];
      if (next === '$') {
        result += '$';
        i += 2;
      } else if (next === '`') {
        result += callFunction(stringSlice, string, 0, position);
        i += 2;
      } else if (next === '&') {
        result += matched;
        i += 2;
      } else if (next === "'") {
        var tail = position + matched.length;
        if (tail < stringLength) result += callFunction(stringSlice, string, tail);
        i += 2;
      } else if (next >= '0' && next <= '9') {
        var digitCount = 1;
        var index = callFunction(charCodeAt, next, 0) - 48;
        if (i + 2 < length) {
          var second = template[i + 2];
          if (second >= '0' && second <= '9') {
            digitCount = 2;
            index = index * 10 + (callFunction(charCodeAt, second, 0) - 48);
          }
        }
        if (digitCount === 2 && index > captures.length) {
          digitCount = 1;
          index = callFunction(charCodeAt, next, 0) - 48;
        }
        if (index >= 1 && index <= captures.length) {
          var capture = captures[index - 1];
          if (capture !== undefined) result += capture;
        } else {
          result += callFunction(stringSlice, template, i, i + 1 + digitCount);
        }
        i += 1 + digitCount;
      } else if (next === '<') {
        var close = callFunction(stringIndexOf, template, '>', i);
        if (close < 0 || namedCaptures === undefined) {
          result += '$<';
          i += 2;
        } else {
          var groupName = callFunction(stringSlice, template, i + 2, close);
          var namedCapture = namedCaptures[groupName];
          if (namedCapture !== undefined) result += toString(namedCapture);
          i = close + 1;
        }
      } else {
        result += '$';
        i += 1;
      }
    }
    return result + callFunction(stringSlice, template, i);
  }

  var methods = {
    exec(string) {
      requireRegExp(this, 'exec');
      return builtinExec(this, toString(string));
    },
    test(string) {
      requireObject(this, 'test');
      var s = toString(string);
      if (execIsBuiltin(this)) return builtinTest(this, s);
      return regExpExec(this, s) !== null;
    },
    toString() {
      requireObject(this, 'toString');
      return '/' + toString(this.source) + '/' + toString(this.flags);
    },
    compile(pattern, flags) {
      requireRegExp(this, 'compile');
      var source = pattern;
      var flagValue = flags;
      if (hasSlot(pattern)) {
        if (flags !== undefined) throw new TypeErrorIntrinsic('Cannot supply flags when constructing one RegExp from another');
        source = originalSource(pattern);
        flagValue = originalFlags(pattern);
      }
      return regExpInitialize(this, source, flagValue);
    },
    [symbolMatch](string) {
      requireObject(this, '[Symbol.match]');
      var rx = this;
      var s = toString(string);
      var flags = toString(rx.flags);
      if (callFunction(stringIndexOf, flags, 'g') < 0) return regExpExec(rx, s);
      var fullUnicode = callFunction(stringIndexOf, flags, 'u') >= 0 || callFunction(stringIndexOf, flags, 'v') >= 0;
      rx.lastIndex = 0;
      // Without guest code between the iterations, one native loop is
      // equivalent; the empty-match step uses the flags string's u and v.
      if (execIsBuiltin(rx) && (flagBits(rx) & 2) !== 0) {
        var matches = nativeMatchGlobal(rx, s, fullUnicode);
        rx.lastIndex = 0;
        return matches;
      }
      var result = [];
      var n = 0;
      for (;;) {
        var match = regExpExec(rx, s);
        if (match === null) return n === 0 ? null : result;
        var matchStr = toString(match[0]);
        defineIndex(result, n, matchStr);
        if (matchStr === '') {
          var thisIndex = toLength(rx.lastIndex);
          rx.lastIndex = advanceStringIndex(s, thisIndex, fullUnicode);
        }
        n++;
      }
    },
    [symbolMatchAll](string) {
      requireObject(this, '[Symbol.matchAll]');
      var s = toString(string);
      var C = speciesConstructor(this, RegExp);
      var flags = toString(this.flags);
      var matcher = new C(this, flags);
      matcher.lastIndex = toLength(this.lastIndex);
      var global = callFunction(stringIndexOf, flags, 'g') >= 0;
      var fullUnicode = callFunction(stringIndexOf, flags, 'u') >= 0 || callFunction(stringIndexOf, flags, 'v') >= 0;
      return new RegExpStringIterator(matcher, s, global, fullUnicode);
    },
    [symbolReplace](string, replaceValue) {
      requireObject(this, '[Symbol.replace]');
      var rx = this;
      var s = toString(string);
      var lengthS = s.length;
      var functionalReplace = typeof replaceValue === 'function';
      if (!functionalReplace) replaceValue = toString(replaceValue);
      var flags = toString(rx.flags);
      var global = callFunction(stringIndexOf, flags, 'g') >= 0;
      var fullUnicode = false;
      if (global) {
        fullUnicode = callFunction(stringIndexOf, flags, 'u') >= 0 || callFunction(stringIndexOf, flags, 'v') >= 0;
        rx.lastIndex = 0;
        if (!functionalReplace && execIsBuiltin(rx) && (flagBits(rx) & 2) !== 0) {
          var replaced = nativeReplaceGlobal(rx, s, replaceValue, fullUnicode);
          rx.lastIndex = 0;
          return replaced;
        }
      }
      var results = [];
      var count = 0;
      for (;;) {
        var result = regExpExec(rx, s);
        if (result === null) break;
        defineIndex(results, count++, result);
        if (!global) break;
        var matchStr = toString(result[0]);
        if (matchStr === '') {
          var thisIndex = toLength(rx.lastIndex);
          rx.lastIndex = advanceStringIndex(s, thisIndex, fullUnicode);
        }
      }
      // Pieces are joined once: repeated concatenation would copy the
      // accumulated result for every match.
      var pieces = [];
      var pieceCount = 0;
      var nextSourcePosition = 0;
      for (var k = 0; k < count; k++) {
        result = results[k];
        var resultLength = toLength(result.length);
        var nCaptures = resultLength > 0 ? resultLength - 1 : 0;
        var matched = toString(result[0]);
        var matchLength = matched.length;
        var position = +result.index;
        position = position !== position ? 0 : (position < 0 ? -Math.floor(-position) : Math.floor(position));
        if (position < 0) position = 0;
        if (position > lengthS) position = lengthS;
        var captures = [];
        for (var n = 1; n <= nCaptures; n++) {
          var capN = result[n];
          if (capN !== undefined) capN = toString(capN);
          defineIndex(captures, n - 1, capN);
        }
        var namedCaptures = result.groups;
        var replacement;
        if (functionalReplace) {
          var replacerArgs = [matched];
          for (var c = 0; c < captures.length; c++) defineIndex(replacerArgs, c + 1, captures[c]);
          defineIndex(replacerArgs, captures.length + 1, position);
          defineIndex(replacerArgs, captures.length + 2, s);
          if (namedCaptures !== undefined) defineIndex(replacerArgs, captures.length + 3, namedCaptures);
          replacement = toString(reflectApply(replaceValue, undefined, replacerArgs));
        } else {
          if (namedCaptures !== undefined) {
            if (namedCaptures === null) throw new TypeErrorIntrinsic('Cannot convert null to object');
            namedCaptures = ObjectIntrinsic(namedCaptures);
          }
          replacement = getSubstitution(matched, s, position, captures, namedCaptures, replaceValue);
        }
        if (position >= nextSourcePosition) {
          defineIndex(pieces, pieceCount++, callFunction(stringSlice, s, nextSourcePosition, position));
          defineIndex(pieces, pieceCount++, replacement);
          nextSourcePosition = position + matchLength;
        }
      }
      if (nextSourcePosition < lengthS) defineIndex(pieces, pieceCount++, callFunction(stringSlice, s, nextSourcePosition));
      return pieceCount === 1 ? pieces[0] : callFunction(arrayJoin, pieces, '');
    },
    [symbolSearch](string) {
      requireObject(this, '[Symbol.search]');
      var rx = this;
      var s = toString(string);
      var previousLastIndex = rx.lastIndex;
      if (!objectIs(previousLastIndex, 0)) rx.lastIndex = 0;
      var result = regExpExec(rx, s);
      var currentLastIndex = rx.lastIndex;
      if (!objectIs(currentLastIndex, previousLastIndex)) rx.lastIndex = previousLastIndex;
      if (result === null) return -1;
      return result.index;
    },
    [symbolSplit](string, limit) {
      requireObject(this, '[Symbol.split]');
      var rx = this;
      var s = toString(string);
      var C = speciesConstructor(rx, RegExp);
      var flags = toString(rx.flags);
      var unicodeMatching = callFunction(stringIndexOf, flags, 'u') >= 0 || callFunction(stringIndexOf, flags, 'v') >= 0;
      var newFlags = callFunction(stringIndexOf, flags, 'y') >= 0 ? flags : flags + 'y';
      var splitter = new C(rx, newFlags);
      var result = [];
      var lengthA = 0;
      var lim = limit === undefined ? 4294967295 : limit >>> 0;
      if (lim === 0) return result;
      var size = s.length;
      if (size === 0) {
        if (regExpExec(splitter, s) !== null) return result;
        defineIndex(result, 0, s);
        return result;
      }
      if (C === RegExp && execIsBuiltin(splitter)) return nativeSplit(splitter, s, lim);
      var p = 0;
      var q = p;
      while (q < size) {
        splitter.lastIndex = q;
        var z = regExpExec(splitter, s);
        if (z === null) {
          q = advanceStringIndex(s, q, unicodeMatching);
          continue;
        }
        var e = toLength(splitter.lastIndex);
        if (e > size) e = size;
        if (e === p) {
          q = advanceStringIndex(s, q, unicodeMatching);
          continue;
        }
        defineIndex(result, lengthA++, callFunction(stringSlice, s, p, q));
        if (lengthA === lim) return result;
        p = e;
        var numberOfCaptures = toLength(z.length);
        numberOfCaptures = numberOfCaptures > 0 ? numberOfCaptures - 1 : 0;
        for (var i = 1; i <= numberOfCaptures; i++) {
          defineIndex(result, lengthA++, z[i]);
          if (lengthA === lim) return result;
        }
        q = p;
      }
      defineIndex(result, lengthA, callFunction(stringSlice, s, p, size));
      return result;
    },
  };

  function flagGetter(name, bit) {
    return function () {
      if (!isObject(this)) throw new TypeErrorIntrinsic('RegExp.prototype.' + name + ' getter requires an object');
      if (!hasSlot(this)) {
        if (this === prototype) return undefined;
        throw new TypeErrorIntrinsic('RegExp.prototype.' + name + ' getter requires a RegExp object');
      }
      return (flagBits(this) & bit) !== 0;
    };
  }
  var accessors = {
    get flags() {
      if (!isObject(this)) throw new TypeErrorIntrinsic('RegExp.prototype.flags getter requires an object');
      var result = '';
      if (this.hasIndices) result += 'd';
      if (this.global) result += 'g';
      if (this.ignoreCase) result += 'i';
      if (this.multiline) result += 'm';
      if (this.dotAll) result += 's';
      if (this.unicode) result += 'u';
      if (this.unicodeSets) result += 'v';
      if (this.sticky) result += 'y';
      return result;
    },
    get source() {
      if (!isObject(this)) throw new TypeErrorIntrinsic('RegExp.prototype.source getter requires an object');
      if (!hasSlot(this)) {
        if (this === prototype) return '(?:)';
        throw new TypeErrorIntrinsic('RegExp.prototype.source getter requires a RegExp object');
      }
      return escapePattern(originalSource(this));
    },
  };
  var flagNames = [
    ['hasIndices', 1], ['global', 2], ['ignoreCase', 4], ['multiline', 8],
    ['dotAll', 16], ['unicode', 32], ['unicodeSets', 64], ['sticky', 128],
  ];

  defineProperty(RegExp, 'name', {value: 'RegExp', configurable: true});
  defineProperty(RegExp, 'length', {value: 2, configurable: true});
  defineProperty(RegExp, 'prototype', {writable: false});
  var speciesGetter = getOwnPropertyDescriptor({get [symbolSpecies]() { return this; }}, symbolSpecies).get;
  markBuiltin(speciesGetter);
  defineProperty(RegExp, symbolSpecies, {get: speciesGetter, configurable: true});

  var keys = ['exec', 'test', 'toString', 'compile', symbolMatch, symbolMatchAll, symbolReplace, symbolSearch, symbolSplit];
  for (var i = 0; i < keys.length; i++) {
    var method = methods[keys[i]];
    markBuiltin(method);
    defineProperty(prototype, keys[i], {value: method, writable: true, configurable: true});
  }
  var accessorNames = ['flags', 'source'];
  for (i = 0; i < accessorNames.length; i++) {
    var getter = getOwnPropertyDescriptor(accessors, accessorNames[i]).get;
    markBuiltin(getter);
    defineProperty(prototype, accessorNames[i], {get: getter, configurable: true});
  }
  for (i = 0; i < flagNames.length; i++) {
    var flagName = flagNames[i][0];
    var flagAccessor = flagGetter(flagName, flagNames[i][1]);
    markBuiltin(flagAccessor);
    defineProperty(flagAccessor, 'name', {value: 'get ' + flagName, configurable: true});
    defineProperty(prototype, flagName, {get: flagAccessor, configurable: true});
  }

  // RegExp.escape
  var syntaxCharacters = '^$\\.*+?()[]{}|/';
  var otherPunctuators = ',-=<>#&!%:;@~\'`"';
  function hex(code, width) {
    var digits = callFunction(numberToString, code, 16);
    while (digits.length < width) digits = '0' + digits;
    return digits;
  }
  function isWhiteSpaceOrLineTerminator(code) {
    return code === 9 || code === 10 || code === 11 || code === 12 || code === 13 || code === 32 ||
      code === 0xA0 || code === 0x1680 || (code >= 0x2000 && code <= 0x200A) ||
      code === 0x2028 || code === 0x2029 || code === 0x202F || code === 0x205F ||
      code === 0x3000 || code === 0xFEFF;
  }
  var escapeMethods = {
    escape(string) {
      if (typeof string !== 'string') throw new TypeErrorIntrinsic('RegExp.escape requires a string');
      var escaped = '';
      for (var index = 0; index < string.length; index++) {
        var code = callFunction(charCodeAt, string, index);
        var c = string[index];
        if (escaped === '' && ((code >= 48 && code <= 57) || (code >= 65 && code <= 90) || (code >= 97 && code <= 122))) {
          escaped += '\\x' + hex(code, 2);
        } else if (callFunction(stringIndexOf, syntaxCharacters, c) >= 0) {
          escaped += '\\' + c;
        } else if (code === 9) {
          escaped += '\\t';
        } else if (code === 10) {
          escaped += '\\n';
        } else if (code === 11) {
          escaped += '\\v';
        } else if (code === 12) {
          escaped += '\\f';
        } else if (code === 13) {
          escaped += '\\r';
        } else if (code >= 0xD800 && code <= 0xDBFF && index + 1 < string.length &&
                   callFunction(charCodeAt, string, index + 1) >= 0xDC00 &&
                   callFunction(charCodeAt, string, index + 1) <= 0xDFFF) {
          escaped += c + string[index + 1];
          index++;
        } else if (callFunction(stringIndexOf, otherPunctuators, c) >= 0 || isWhiteSpaceOrLineTerminator(code) ||
                   (code >= 0xD800 && code <= 0xDFFF)) {
          escaped += code <= 0xFF ? '\\x' + hex(code, 2) : '\\u' + hex(code, 4);
        } else {
          escaped += c;
        }
      }
      return escaped;
    },
  };
  markBuiltin(escapeMethods.escape);
  defineProperty(RegExp, 'escape', {value: escapeMethods.escape, writable: true, configurable: true});

  // %RegExpStringIteratorPrototype%
  class RegExpStringIterator {
    #regexp;
    #string;
    #global;
    #unicode;
    #done = false;
    constructor(regexp, string, global, unicode) {
      this.#regexp = regexp;
      this.#string = string;
      this.#global = global;
      this.#unicode = unicode;
    }
    static next(iterator) {
      if (!isObject(iterator) || !(#regexp in iterator)) {
        throw new TypeErrorIntrinsic('%RegExpStringIteratorPrototype%.next requires a RegExp String Iterator');
      }
      if (iterator.#done) return {value: undefined, done: true};
      var regexp = iterator.#regexp;
      var string = iterator.#string;
      var match = regExpExec(regexp, string);
      if (match === null) {
        iterator.#done = true;
        return {value: undefined, done: true};
      }
      if (!iterator.#global) {
        iterator.#done = true;
        return {value: match, done: false};
      }
      if (toString(match[0]) === '') {
        var thisIndex = toLength(regexp.lastIndex);
        regexp.lastIndex = advanceStringIndex(string, thisIndex, iterator.#unicode);
      }
      return {value: match, done: false};
    }
  }
  var iteratorPrototype = RegExpStringIterator.prototype;
  ObjectIntrinsic.setPrototypeOf(iteratorPrototype, IteratorPrototype);
  delete iteratorPrototype.constructor;
  var iteratorNext = RegExpStringIterator.next;
  var iteratorMethods = {
    next() {
      return iteratorNext(this);
    },
  };
  markBuiltin(iteratorMethods.next);
  defineProperty(iteratorPrototype, 'next', {value: iteratorMethods.next, writable: true, configurable: true});
  defineProperty(iteratorPrototype, SymbolIntrinsic.toStringTag, {value: 'RegExp String Iterator', configurable: true});

  // String.prototype.matchAll
  var stringMethods = {
    matchAll(regexp) {
      if (this === undefined || this === null) throw new TypeErrorIntrinsic('String.prototype.matchAll called on null or undefined');
      if (regexp !== undefined && regexp !== null) {
        if (isRegExp(regexp)) {
          var flags = regexp.flags;
          if (flags === undefined || flags === null) throw new TypeErrorIntrinsic('RegExp flags must be coercible to string');
          if (callFunction(stringIndexOf, toString(flags), 'g') < 0) throw new TypeErrorIntrinsic('String.prototype.matchAll requires a global RegExp');
        }
        if (isObject(regexp)) {
          var matcher = regexp[symbolMatchAll];
          if (matcher !== undefined && matcher !== null) {
            if (typeof matcher !== 'function') throw new TypeErrorIntrinsic('Symbol.matchAll method is not callable');
            return callFunction(matcher, regexp, this);
          }
        }
      }
      var s = toString(this);
      var rx = es.regexp_create(regexp, 'g');
      return rx[symbolMatchAll](s);
    },
  };
  markBuiltin(stringMethods.matchAll);
  defineProperty(String.prototype, 'matchAll', {value: stringMethods.matchAll, writable: true, configurable: true});

  register(RegExp, prototype, methods.exec);
  return RegExp;
})(__es, Object, TypeError, Symbol);
