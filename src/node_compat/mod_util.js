// node:util — inspect, format, promisify and friends.
//
// Ported from Node.js lib/util.js, lib/internal/util.js,
// lib/internal/util/inspect.js, lib/internal/util/comparisons.js,
// lib/internal/util/debuglog.js and lib/internal/util/parse_args/*.js
// (MIT License, Copyright Joyent, Inc. and other Node contributors).
//
// This module deliberately contains no RegExp literals: importing node:util
// (often only for `promisify` or `inspect`) must not link the RegExp engine
// into a program that otherwise does not use it. Pattern checks from the
// upstream sources are hand-written scanners with the same semantics.

import types from 'node:util/types';

// ---------------------------------------------------------------------------
// Host hooks and shared internals
// ---------------------------------------------------------------------------

const es = typeof __es !== 'undefined' && __es !== null ? __es : null;
const core = es !== null && es.node_core ? es.node_core : null;
const coreErrors = core !== null && core.errors ? core.errors : null;
const hostTypeOf = es !== null && typeof es.node_type_of === 'function' ? es.node_type_of : null;
const promiseState = es !== null && typeof es.promise_state === 'function' &&
  typeof es.promise_result === 'function' ? es.promise_state : null;
const promiseResult = promiseState !== null ? es.promise_result : null;

// Brand tags, see node:util/types. The fallback (no host hook) composes the
// public predicates and is only meant for running this file under Node.
const kTagPredicates = [
  [types.isArrayBuffer, 1], [types.isSharedArrayBuffer, 2], [types.isDataView, 3],
  [types.isInt8Array, 4], [types.isUint8Array, 5], [types.isUint8ClampedArray, 6],
  [types.isInt16Array, 7], [types.isUint16Array, 8], [types.isInt32Array, 9],
  [types.isUint32Array, 10], [types.isFloat16Array, 11], [types.isFloat32Array, 12],
  [types.isFloat64Array, 13], [types.isBigInt64Array, 14], [types.isBigUint64Array, 15],
  [types.isDate, 16], [types.isRegExp, 17], [types.isPromise, 18], [types.isMap, 19],
  [types.isSet, 20], [types.isWeakMap, 21], [types.isWeakSet, 22], [types.isProxy, 23],
  [types.isNativeError, 24], [types.isArgumentsObject, 25], [types.isBooleanObject, 28],
  [types.isNumberObject, 29], [types.isStringObject, 30], [types.isSymbolObject, 31],
  [types.isBigIntObject, 32], [types.isMapIterator, 33], [types.isSetIterator, 34],
];

function fallbackTypeOf(value) {
  if (typeof value === 'function') {
    const generator = types.isGeneratorFunction(value);
    if (types.isAsyncFunction(value)) return generator ? 37 : 35;
    return generator ? 36 : 0;
  }
  for (let i = 0; i < kTagPredicates.length; i++) {
    if (kTagPredicates[i][0](value)) return kTagPredicates[i][1];
  }
  if (types.isGeneratorObject(value)) {
    return Object.prototype.toString.call(value) === '[object AsyncGenerator]' ? 27 : 26;
  }
  return 0;
}

const typeOfObject = hostTypeOf !== null ? hostTypeOf : fallbackTypeOf;

function typeOf(value) {
  if (value === null || (typeof value !== 'object' && typeof value !== 'function')) return 0;
  return typeOfObject(value);
}

const ObjectPrototypeHasOwnProperty = Object.prototype.hasOwnProperty;
const ObjectPrototypePropertyIsEnumerable = Object.prototype.propertyIsEnumerable;
const hasOwn = (obj, key) => ObjectPrototypeHasOwnProperty.call(obj, key);
const hasEnumerable = (obj, key) => ObjectPrototypePropertyIsEnumerable.call(obj, key);
const objectToString = (value) => Object.prototype.toString.call(value);
const getProcess = () => globalThis.process;

// ---------------------------------------------------------------------------
// Errors and validators (shared with the other node_compat modules when the
// prelude is present).
// ---------------------------------------------------------------------------

function makeNodeError(Base, code, message) {
  if (coreErrors !== null) return coreErrors.makeNodeError(Base, code, message);
  const error = new Base(message);
  Object.defineProperty(error, 'toString', {
    value() { return `${this.name} [${code}]: ${this.message}`; },
    enumerable: false, writable: true, configurable: true,
  });
  error.code = code;
  return error;
}

function describeReceived(value) {
  if (value == null) return ` Received ${value}`;
  if (typeof value === 'function') return ` Received function ${value.name}`;
  if (typeof value === 'object') {
    const ctor = value.constructor;
    if (ctor && typeof ctor.name === 'string' && ctor.name !== '') return ` Received an instance of ${ctor.name}`;
    return ` Received ${inspect(value, { depth: -1 })}`;
  }
  let inspected = inspect(value, { colors: false });
  if (inspected.length > 28) inspected = `${inspected.slice(0, 25)}...`;
  return ` Received type ${typeof value} (${inspected})`;
}

const kPrimitiveTypeNames = ['string', 'function', 'number', 'object', 'boolean', 'bigint', 'symbol'];

function formatList(list) {
  return list.length > 2 ? `${list.slice(0, -1).join(', ')}, or ${list[list.length - 1]}` : list.join(' or ');
}

// Reduced form of Node's message builder, used without the shared prelude.
function ERR_INVALID_ARG_TYPE(name, expected, actual) {
  if (coreErrors !== null) return coreErrors.ERR_INVALID_ARG_TYPE(name, expected, actual);
  const typeNames = [];
  const instances = [];
  const other = [];
  for (const value of Array.isArray(expected) ? expected : [expected]) {
    const lower = value.toLowerCase();
    if (kPrimitiveTypeNames.includes(lower) && (value === lower || value === 'Function' || value === 'Object')) {
      typeNames.push(lower);
    } else if (isUpperCode(value.charCodeAt(0))) {
      instances.push(value);
    } else {
      other.push(value);
    }
  }
  const parts = [];
  if (typeNames.length > 0) parts.push(`${typeNames.length > 1 ? 'one of type' : 'of type'} ${formatList(typeNames)}`);
  if (instances.length > 0) parts.push(`an instance of ${formatList(instances)}`);
  if (other.length > 0) parts.push(formatList(other));
  const subject = name.endsWith(' argument') ? name : `"${name}" ${name.includes('.') ? 'property' : 'argument'}`;
  return makeNodeError(TypeError, 'ERR_INVALID_ARG_TYPE',
    `The ${subject} must be ${parts.join(' or ')}.${describeReceived(actual)}`);
}

function ERR_INVALID_ARG_VALUE(name, value, reason = 'is invalid') {
  if (coreErrors !== null) return coreErrors.ERR_INVALID_ARG_VALUE(name, value, reason);
  let inspected = inspect(value);
  if (inspected.length > 128) inspected = `${inspected.slice(0, 128)}...`;
  const type = name.includes('.') ? 'property' : 'argument';
  return makeNodeError(TypeError, 'ERR_INVALID_ARG_VALUE', `The ${type} '${name}' ${reason}. Received ${inspected}`);
}

function ERR_OUT_OF_RANGE(name, range, input) {
  if (coreErrors !== null) return coreErrors.ERR_OUT_OF_RANGE(name, range, input);
  return makeNodeError(RangeError, 'ERR_OUT_OF_RANGE',
    `The value of "${name}" is out of range. It must be ${range}. Received ${inspect(input)}`);
}

function validateFunction(value, name) {
  if (typeof value !== 'function') throw ERR_INVALID_ARG_TYPE(name, 'Function', value);
}

function validateString(value, name) {
  if (typeof value !== 'string') throw ERR_INVALID_ARG_TYPE(name, 'string', value);
}

function validateBoolean(value, name) {
  if (typeof value !== 'boolean') throw ERR_INVALID_ARG_TYPE(name, 'boolean', value);
}

function validateNumber(value, name) {
  if (typeof value !== 'number') throw ERR_INVALID_ARG_TYPE(name, 'number', value);
}

function validateArray(value, name) {
  if (!Array.isArray(value)) throw ERR_INVALID_ARG_TYPE(name, 'Array', value);
}

function validateObject(value, name, allowArray, allowFunction) {
  if (value === null || (typeof value !== 'object' && !(allowFunction && typeof value === 'function')) ||
      (!allowArray && Array.isArray(value))) {
    throw ERR_INVALID_ARG_TYPE(name, 'Object', value);
  }
}

function validateOneOf(value, name, oneOf) {
  if (!oneOf.includes(value)) {
    const allowed = oneOf.map((v) => (typeof v === 'string' ? `'${v}'` : String(v))).join(', ');
    throw ERR_INVALID_ARG_VALUE(name, value, `must be one of: ${allowed}`);
  }
}

// ---------------------------------------------------------------------------
// Character-class scanners replacing the upstream regular expressions
// ---------------------------------------------------------------------------

const isDigitCode = (c) => c >= 48 && c <= 57;
const isUpperCode = (c) => c >= 65 && c <= 90;
const isLowerCode = (c) => c >= 97 && c <= 122;

// /^[a-zA-Z_][a-zA-Z_0-9]*$/
function isIdentifierKey(key) {
  const n = key.length;
  if (n === 0) return false;
  let c = key.charCodeAt(0);
  if (!(isUpperCode(c) || isLowerCode(c) || c === 95)) return false;
  for (let i = 1; i < n; i++) {
    c = key.charCodeAt(i);
    if (!(isUpperCode(c) || isLowerCode(c) || c === 95 || isDigitCode(c))) return false;
  }
  return true;
}

// /^(0|[1-9][0-9]*)$/
function isCanonicalNumberKey(key) {
  const n = key.length;
  if (n === 0) return false;
  const first = key.charCodeAt(0);
  if (!isDigitCode(first) || (first === 48 && n > 1)) return false;
  for (let i = 1; i < n; i++) {
    if (!isDigitCode(key.charCodeAt(i))) return false;
  }
  return true;
}

// Array index: canonical numeric string below 2 ** 32 - 1.
function isArrayIndexKey(key) {
  return key.length <= 10 && isCanonicalNumberKey(key) && +key < 4294967295;
}

// /\u001b\[\d\d?m/g replaced with ''.
function removeColors(str) {
  let index = str.indexOf('\u001b[');
  if (index === -1) return str;
  let result = '';
  let last = 0;
  while (index !== -1) {
    let end = index + 2;
    if (end < str.length && isDigitCode(str.charCodeAt(end))) {
      end++;
      if (end < str.length && isDigitCode(str.charCodeAt(end))) end++;
      if (str.charCodeAt(end) === 109) {
        result += str.slice(last, index);
        last = end + 1;
        index = str.indexOf('\u001b[', last);
        continue;
      }
    }
    index = str.indexOf('\u001b[', index + 1);
  }
  return result + str.slice(last);
}

// ---------------------------------------------------------------------------
// inspect()
// ---------------------------------------------------------------------------

const customInspectSymbol = Symbol.for('nodejs.util.inspect.custom');

const inspectDefaultOptions = Object.seal({
  showHidden: false,
  depth: 2,
  colors: false,
  customInspect: true,
  showProxy: false,
  maxArrayLength: 100,
  maxStringLength: 10000,
  breakLength: 80,
  compact: 3,
  sorted: false,
  getters: false,
  numericSeparator: false,
});

const kObjectType = 0;
const kArrayType = 1;
const kArrayExtrasType = 2;
const kMinLineLength = 16;
const kWeak = 0;
const kIterator = 1;
const kMapEntries = 2;

// Escaped control characters (plus the single quote and the backslash).
const meta = [
  '\\x00', '\\x01', '\\x02', '\\x03', '\\x04', '\\x05', '\\x06', '\\x07',
  '\\b', '\\t', '\\n', '\\x0B', '\\f', '\\r', '\\x0E', '\\x0F',
  '\\x10', '\\x11', '\\x12', '\\x13', '\\x14', '\\x15', '\\x16', '\\x17',
  '\\x18', '\\x19', '\\x1A', '\\x1B', '\\x1C', '\\x1D', '\\x1E', '\\x1F',
  '', '', '', '', '', '', '', "\\'", '', '', '', '', '', '', '', '',
  '', '', '', '', '', '', '', '', '', '', '', '', '', '', '', '',
  '', '', '', '', '', '', '', '', '', '', '', '', '', '', '', '',
  '', '', '', '', '', '', '', '', '', '', '', '', '\\\\', '', '', '',
  '', '', '', '', '', '', '', '', '', '', '', '', '', '', '', '',
  '', '', '', '', '', '', '', '', '', '', '', '', '', '', '', '\\x7F',
  '\\x80', '\\x81', '\\x82', '\\x83', '\\x84', '\\x85', '\\x86', '\\x87',
  '\\x88', '\\x89', '\\x8A', '\\x8B', '\\x8C', '\\x8D', '\\x8E', '\\x8F',
  '\\x90', '\\x91', '\\x92', '\\x93', '\\x94', '\\x95', '\\x96', '\\x97',
  '\\x98', '\\x99', '\\x9A', '\\x9B', '\\x9C', '\\x9D', '\\x9E', '\\x9F',
];

// Escapes control characters, the backslash, lone surrogates and (when
// `singleQuote` is 39) the single quote. Returns `str` itself when nothing
// needs escaping.
function escapeString(str, singleQuote) {
  let result = '';
  let last = 0;
  const len = str.length;
  for (let i = 0; i < len; i++) {
    const point = str.charCodeAt(i);
    if (point === singleQuote || point === 92 || point < 32 || (point > 126 && point < 160)) {
      result += last === i ? meta[point] : `${str.slice(last, i)}${meta[point]}`;
      last = i + 1;
    } else if (point >= 0xd800 && point <= 0xdfff) {
      if (point <= 0xdbff && i + 1 < len) {
        const next = str.charCodeAt(i + 1);
        if (next >= 0xdc00 && next <= 0xdfff) {
          i++;
          continue;
        }
      }
      result += `${str.slice(last, i)}\\u${point.toString(16)}`;
      last = i + 1;
    }
  }
  if (last === 0) return str;
  if (last !== len) result += str.slice(last);
  return result;
}

function strEscape(str) {
  let singleQuote = 39;
  let quote = "'";
  if (str.includes("'")) {
    if (!str.includes('"')) {
      singleQuote = -1;
      quote = '"';
    } else if (!str.includes('`') && !str.includes('${')) {
      singleQuote = -2;
      quote = '`';
    }
  }
  return `${quote}${escapeString(str, singleQuote)}${quote}`;
}

function stylizeWithColor(str, styleType) {
  const style = inspect.styles[styleType];
  if (style !== undefined) {
    const color = inspect.colors[style];
    if (color !== undefined) return `\u001b[${color[0]}m${str}\u001b[${color[1]}m`;
  }
  return str;
}

function stylizeNoColor(str) {
  return str;
}

function getEmptyFormatArray() {
  return [];
}

function isInstanceof(object, proto) {
  try {
    return object instanceof proto;
  } catch {
    return false;
  }
}

let builtInObjects;
function isBuiltInName(name) {
  if (builtInObjects === undefined) {
    builtInObjects = new Set();
    const names = Object.getOwnPropertyNames(globalThis);
    for (let i = 0; i < names.length; i++) {
      const n = names[i];
      if (n.length < 2 || !isUpperCode(n.charCodeAt(0))) continue;
      let ok = true;
      for (let j = 1; j < n.length; j++) {
        const c = n.charCodeAt(j);
        if (!(isUpperCode(c) || isLowerCode(c) || isDigitCode(c))) {
          ok = false;
          break;
        }
      }
      if (ok) builtInObjects.add(n);
    }
  }
  return builtInObjects.has(name);
}

let wellKnownPrototypes;
function getWellKnownPrototypes() {
  if (wellKnownPrototypes === undefined) {
    const TypedArray = Object.getPrototypeOf(Uint8Array);
    wellKnownPrototypes = new Map([
      [Array.prototype, { name: 'Array', constructor: Array }],
      [ArrayBuffer.prototype, { name: 'ArrayBuffer', constructor: ArrayBuffer }],
      [Function.prototype, { name: 'Function', constructor: Function }],
      [Map.prototype, { name: 'Map', constructor: Map }],
      [Set.prototype, { name: 'Set', constructor: Set }],
      [Object.prototype, { name: 'Object', constructor: Object }],
      [TypedArray.prototype, { name: 'TypedArray', constructor: TypedArray }],
      [RegExp.prototype, { name: 'RegExp', constructor: RegExp }],
      [Date.prototype, { name: 'Date', constructor: Date }],
      [DataView.prototype, { name: 'DataView', constructor: DataView }],
      [Error.prototype, { name: 'Error', constructor: Error }],
      [AggregateError.prototype, { name: 'AggregateError', constructor: AggregateError }],
      [RangeError.prototype, { name: 'RangeError', constructor: RangeError }],
      [TypeError.prototype, { name: 'TypeError', constructor: TypeError }],
      [Boolean.prototype, { name: 'Boolean', constructor: Boolean }],
      [Number.prototype, { name: 'Number', constructor: Number }],
      [String.prototype, { name: 'String', constructor: String }],
      [Promise.prototype, { name: 'Promise', constructor: Promise }],
      [WeakMap.prototype, { name: 'WeakMap', constructor: WeakMap }],
      [WeakSet.prototype, { name: 'WeakSet', constructor: WeakSet }],
    ]);
  }
  return wellKnownPrototypes;
}

// Approximates V8's internal class name for objects whose prototype chain
// names no constructor.
function internalGetConstructorName(value) {
  const t = typeOf(value);
  if (typeof value === 'function') return 'Function';
  if (Array.isArray(value)) return 'Array';
  switch (t) {
    case 1: return 'ArrayBuffer';
    case 2: return 'SharedArrayBuffer';
    case 3: return 'DataView';
    case 16: return 'Date';
    case 17: return 'RegExp';
    case 18: return 'Promise';
    case 19: return 'Map';
    case 20: return 'Set';
    case 21: return 'WeakMap';
    case 22: return 'WeakSet';
    case 24: return 'Error';
    default: return 'Object';
  }
}

function getConstructorName(obj, ctx, recurseTimes, protoProps) {
  let firstProto;
  const tmp = obj;
  const known = getWellKnownPrototypes();
  while (obj) {
    const wellKnown = known.get(obj);
    if (wellKnown !== undefined) {
      if (Function.prototype[Symbol.hasInstance].call(wellKnown.constructor, tmp)) {
        if (protoProps !== undefined && firstProto !== obj) {
          addPrototypeProperties(ctx, tmp, firstProto || tmp, recurseTimes, protoProps);
        }
        return wellKnown.name;
      }
    }
    const descriptor = Object.getOwnPropertyDescriptor(obj, 'constructor');
    if (descriptor !== undefined && typeof descriptor.value === 'function' &&
        descriptor.value.name !== '' && isInstanceof(tmp, descriptor.value)) {
      if (protoProps !== undefined && (firstProto !== obj || !isBuiltInName(descriptor.value.name))) {
        addPrototypeProperties(ctx, tmp, firstProto || tmp, recurseTimes, protoProps);
      }
      return String(descriptor.value.name);
    }
    obj = Object.getPrototypeOf(obj);
    if (firstProto === undefined) firstProto = obj;
  }

  if (firstProto === null) return null;

  const res = internalGetConstructorName(tmp);
  if (recurseTimes > ctx.depth && ctx.depth !== null) return `${res} <Complex prototype>`;

  const protoConstr = getConstructorName(firstProto, ctx, recurseTimes + 1, protoProps);
  if (protoConstr === null) {
    return `${res} <${inspect(firstProto, { ...ctx, customInspect: false, depth: -1 })}>`;
  }
  return `${res} <${protoConstr}>`;
}

// Adds user-defined prototype properties (up to three layers) to `output`.
function addPrototypeProperties(ctx, main, obj, recurseTimes, output) {
  let depth = 0;
  let keys;
  let keySet;
  do {
    if (depth !== 0 || main === obj) {
      obj = Object.getPrototypeOf(obj);
      if (obj === null) return;
      const descriptor = Object.getOwnPropertyDescriptor(obj, 'constructor');
      if (descriptor !== undefined && typeof descriptor.value === 'function' &&
          isBuiltInName(descriptor.value.name)) {
        return;
      }
    }
    if (depth === 0) {
      keySet = new Set();
    } else {
      for (let i = 0; i < keys.length; i++) keySet.add(keys[i]);
    }
    keys = Reflect.ownKeys(obj);
    ctx.seen.push(main);
    for (const key of keys) {
      if (key === 'constructor' || hasOwn(main, key) || (depth !== 0 && keySet.has(key))) continue;
      const desc = Object.getOwnPropertyDescriptor(obj, key);
      if (typeof desc.value === 'function') continue;
      const value = formatProperty(ctx, obj, recurseTimes, key, kObjectType, desc, main);
      output.push(ctx.colors ? `\u001b[2m${value}\u001b[22m` : value);
    }
    ctx.seen.pop();
  } while (++depth !== 3);
}

function getPrefix(constructor, tag, fallback, size = '') {
  if (constructor === null) {
    if (tag !== '' && fallback !== tag) return `[${fallback}${size}: null prototype] [${tag}] `;
    return `[${fallback}${size}: null prototype] `;
  }
  if (tag !== '') {
    const dot = tag.lastIndexOf('.');
    if (constructor === (dot >= 1 ? tag.slice(dot + 1) : tag)) return `${tag}${size} `;
    return `${constructor}${size} [${tag}] `;
  }
  return `${constructor}${size} `;
}

function getKeys(value, showHidden) {
  let keys;
  const symbols = Object.getOwnPropertySymbols(value);
  if (showHidden) {
    keys = Object.getOwnPropertyNames(value);
    for (let i = 0; i < symbols.length; i++) keys.push(symbols[i]);
  } else {
    try {
      keys = Object.keys(value);
    } catch (err) {
      // A namespace object of an unevaluated module throws on enumeration.
      if (!types.isModuleNamespaceObject(value)) throw err;
      keys = Object.getOwnPropertyNames(value);
    }
    for (let i = 0; i < symbols.length; i++) {
      if (hasEnumerable(value, symbols[i])) keys.push(symbols[i]);
    }
  }
  return keys;
}

// Own non-index keys (strings, then symbols); enumerable ones only unless
// `showHidden`.
function getOwnNonIndexProperties(obj, showHidden) {
  const out = [];
  if (showHidden) {
    const names = Object.getOwnPropertyNames(obj);
    for (let i = 0; i < names.length; i++) {
      if (!isArrayIndexKey(names[i])) out.push(names[i]);
    }
  } else {
    // Index keys always precede the other string keys.
    const keys = Object.keys(obj);
    let start = keys.length;
    while (start > 0 && !isArrayIndexKey(keys[start - 1])) start--;
    for (let i = start; i < keys.length; i++) out.push(keys[i]);
  }
  const symbols = Object.getOwnPropertySymbols(obj);
  for (let i = 0; i < symbols.length; i++) {
    if (showHidden || hasEnumerable(obj, symbols[i])) out.push(symbols[i]);
  }
  return out;
}

function getCtxStyle(value, constructor, tag) {
  let fallback = '';
  if (constructor === null) {
    fallback = internalGetConstructorName(value);
    if (fallback === tag) fallback = 'Object';
  }
  return getPrefix(constructor, tag, fallback);
}

function getUserOptions(ctx, isCrossContext) {
  const ret = {
    stylize: ctx.stylize,
    showHidden: ctx.showHidden,
    depth: ctx.depth,
    colors: ctx.colors,
    customInspect: ctx.customInspect,
    showProxy: ctx.showProxy,
    maxArrayLength: ctx.maxArrayLength,
    maxStringLength: ctx.maxStringLength,
    breakLength: ctx.breakLength,
    compact: ctx.compact,
    sorted: ctx.sorted,
    getters: ctx.getters,
    numericSeparator: ctx.numericSeparator,
    ...ctx.userOptions,
  };
  if (isCrossContext) {
    Object.setPrototypeOf(ret, null);
    for (const key of Object.keys(ret)) {
      if ((typeof ret[key] === 'object' || typeof ret[key] === 'function') && ret[key] !== null) {
        delete ret[key];
      }
    }
    ret.stylize = Object.setPrototypeOf((value, flavour) => {
      let stylized;
      try {
        stylized = `${ctx.stylize(value, flavour)}`;
      } catch {
        // Continue regardless of error.
      }
      if (typeof stylized !== 'string') return value;
      return stylized;
    }, null);
  }
  return ret;
}

function inspect(value, opts) {
  const ctx = {
    budget: {},
    indentationLvl: 0,
    seen: [],
    currentDepth: 0,
    stylize: stylizeNoColor,
    showHidden: inspectDefaultOptions.showHidden,
    depth: inspectDefaultOptions.depth,
    colors: inspectDefaultOptions.colors,
    customInspect: inspectDefaultOptions.customInspect,
    showProxy: inspectDefaultOptions.showProxy,
    maxArrayLength: inspectDefaultOptions.maxArrayLength,
    maxStringLength: inspectDefaultOptions.maxStringLength,
    breakLength: inspectDefaultOptions.breakLength,
    compact: inspectDefaultOptions.compact,
    sorted: inspectDefaultOptions.sorted,
    getters: inspectDefaultOptions.getters,
    numericSeparator: inspectDefaultOptions.numericSeparator,
  };
  if (arguments.length > 1) {
    // Legacy: inspect(value, showHidden, depth, colors)
    if (arguments.length > 2) {
      if (arguments[2] !== undefined) ctx.depth = arguments[2];
      if (arguments.length > 3 && arguments[3] !== undefined) ctx.colors = arguments[3];
    }
    if (typeof opts === 'boolean') {
      ctx.showHidden = opts;
    } else if (opts) {
      const optKeys = Object.keys(opts);
      for (let i = 0; i < optKeys.length; ++i) {
        const key = optKeys[i];
        if (hasOwn(inspectDefaultOptions, key) || key === 'stylize') {
          ctx[key] = opts[key];
        } else if (ctx.userOptions === undefined) {
          ctx.userOptions = opts;
        }
      }
    }
  }
  if (ctx.colors) ctx.stylize = stylizeWithColor;
  if (ctx.maxArrayLength === null) ctx.maxArrayLength = Infinity;
  if (ctx.maxStringLength === null) ctx.maxStringLength = Infinity;
  return formatValue(ctx, value, 0);
}

inspect.custom = customInspectSymbol;

Object.defineProperty(inspect, 'defaultOptions', {
  __proto__: null,
  get() {
    return inspectDefaultOptions;
  },
  set(options) {
    validateObject(options, 'options');
    return Object.assign(inspectDefaultOptions, options);
  },
});

const defaultFG = 39;
const defaultBG = 49;
inspect.colors = {
  __proto__: null,
  reset: [0, 0],
  bold: [1, 22],
  dim: [2, 22],
  italic: [3, 23],
  underline: [4, 24],
  blink: [5, 25],
  inverse: [7, 27],
  hidden: [8, 28],
  strikethrough: [9, 29],
  doubleunderline: [21, 24],
  black: [30, defaultFG],
  red: [31, defaultFG],
  green: [32, defaultFG],
  yellow: [33, defaultFG],
  blue: [34, defaultFG],
  magenta: [35, defaultFG],
  cyan: [36, defaultFG],
  white: [37, defaultFG],
  bgBlack: [40, defaultBG],
  bgRed: [41, defaultBG],
  bgGreen: [42, defaultBG],
  bgYellow: [43, defaultBG],
  bgBlue: [44, defaultBG],
  bgMagenta: [45, defaultBG],
  bgCyan: [46, defaultBG],
  bgWhite: [47, defaultBG],
  framed: [51, 54],
  overlined: [53, 55],
  gray: [90, defaultFG],
  redBright: [91, defaultFG],
  greenBright: [92, defaultFG],
  yellowBright: [93, defaultFG],
  blueBright: [94, defaultFG],
  magentaBright: [95, defaultFG],
  cyanBright: [96, defaultFG],
  whiteBright: [97, defaultFG],
  bgGray: [100, defaultBG],
  bgRedBright: [101, defaultBG],
  bgGreenBright: [102, defaultBG],
  bgYellowBright: [103, defaultBG],
  bgBlueBright: [104, defaultBG],
  bgMagentaBright: [105, defaultBG],
  bgCyanBright: [106, defaultBG],
  bgWhiteBright: [107, defaultBG],
};

function defineColorAlias(target, alias) {
  Object.defineProperty(inspect.colors, alias, {
    __proto__: null,
    get() {
      return this[target];
    },
    set(value) {
      this[target] = value;
    },
    configurable: true,
    enumerable: false,
  });
}

defineColorAlias('gray', 'grey');
defineColorAlias('gray', 'blackBright');
defineColorAlias('bgGray', 'bgGrey');
defineColorAlias('bgGray', 'bgBlackBright');
defineColorAlias('dim', 'faint');
defineColorAlias('strikethrough', 'crossedout');
defineColorAlias('strikethrough', 'strikeThrough');
defineColorAlias('strikethrough', 'crossedOut');
defineColorAlias('hidden', 'conceal');
defineColorAlias('inverse', 'swapColors');
defineColorAlias('inverse', 'swapcolors');
defineColorAlias('doubleunderline', 'doubleUnderline');

inspect.styles = Object.assign({ __proto__: null }, {
  special: 'cyan',
  number: 'yellow',
  bigint: 'yellow',
  boolean: 'yellow',
  undefined: 'grey',
  null: 'bold',
  string: 'green',
  symbol: 'green',
  date: 'magenta',
  regexp: 'red',
  module: 'underline',
});

function isStackOverflowError(err) {
  return err !== null && typeof err === 'object' && err.name === 'RangeError' &&
    typeof err.message === 'string' && err.message.toLowerCase().includes('call stack');
}

// Web URL / URLSearchParams formatting matching Node's own inspect.custom
// methods, for host implementations that do not provide one.
function isURLInstance(value) {
  const URLCtor = globalThis.URL;
  return typeof URLCtor === 'function' && isInstanceof(value, URLCtor);
}

function isURLSearchParamsInstance(value) {
  const Ctor = globalThis.URLSearchParams;
  return typeof Ctor === 'function' && isInstanceof(value, Ctor);
}

function formatURL(ctx, value, recurseTimes) {
  const depth = ctx.depth === null ? null : ctx.depth - recurseTimes;
  if (typeof depth === 'number' && depth < 0) return undefined;
  const constructor = value.constructor || globalThis.URL;
  const obj = { __proto__: { constructor } };
  obj.href = value.href;
  obj.origin = value.origin;
  obj.protocol = value.protocol;
  obj.username = value.username;
  obj.password = value.password;
  obj.host = value.host;
  obj.hostname = value.hostname;
  obj.port = value.port;
  obj.pathname = value.pathname;
  obj.search = value.search;
  obj.searchParams = value.searchParams;
  obj.hash = value.hash;
  return `${constructor.name} ${inspect(obj, getUserOptions(ctx, false))}`;
}

function formatURLSearchParams(ctx, value, recurseTimes) {
  const depth = ctx.depth === null ? null : ctx.depth - recurseTimes;
  if (typeof depth === 'number' && depth < 0) return ctx.stylize('[Object]', 'special');
  const separator = ', ';
  const innerOpts = getUserOptions(ctx, false);
  if (depth !== null) innerOpts.depth = depth - 1;
  const output = [];
  for (const { 0: k, 1: v } of value) {
    output.push(`${inspect(k, innerOpts)} => ${inspect(v, innerOpts)}`);
  }
  let length = -separator.length;
  for (let i = 0; i < output.length; i++) length += removeColors(output[i]).length + separator.length;
  const name = value.constructor.name;
  if (length > ctx.breakLength) return `${name} {\n  ${output.join(',\n  ')} }`;
  if (output.length) return `${name} { ${output.join(separator)} }`;
  return `${name} {}`;
}

function formatValue(ctx, value, recurseTimes, typedArray) {
  if (typeof value !== 'object' && typeof value !== 'function') {
    return formatPrimitive(ctx.stylize, value, ctx);
  }
  if (value === null) return ctx.stylize('null', 'null');

  const context = value;

  if (ctx.customInspect) {
    const maybeCustom = value[customInspectSymbol];
    if (typeof maybeCustom === 'function' &&
        maybeCustom !== inspect &&
        Object.getOwnPropertyDescriptor(value, 'constructor')?.value?.prototype !== value) {
      const depth = ctx.depth === null ? null : ctx.depth - recurseTimes;
      const isCrossContext = !Function.prototype[Symbol.hasInstance].call(Object, context);
      const ret = maybeCustom.call(context, depth, getUserOptions(ctx, isCrossContext), inspect);
      if (ret !== context) {
        if (typeof ret !== 'string') return formatValue(ctx, ret, recurseTimes);
        return ret.replaceAll('\n', `\n${' '.repeat(ctx.indentationLvl)}`);
      }
    }
  }

  if (ctx.seen.includes(value)) {
    let index = 1;
    if (ctx.circular === undefined) {
      ctx.circular = new Map();
      ctx.circular.set(value, index);
    } else {
      index = ctx.circular.get(value);
      if (index === undefined) {
        index = ctx.circular.size + 1;
        ctx.circular.set(value, index);
      }
    }
    return ctx.stylize(`[Circular *${index}]`, 'special');
  }

  // Hosts whose URL classes lack Node's inspect.custom methods.
  if (ctx.customInspect && value[customInspectSymbol] === undefined) {
    if (isURLInstance(value)) {
      const ret = formatURL(ctx, value, recurseTimes);
      if (ret !== undefined) return ret.replaceAll('\n', `\n${' '.repeat(ctx.indentationLvl)}`);
    } else if (isURLSearchParamsInstance(value)) {
      return formatURLSearchParams(ctx, value, recurseTimes);
    }
  }

  return formatRaw(ctx, value, recurseTimes, typedArray);
}

function isErrorLike(value) {
  return typeOf(value) === 24 || value instanceof Error;
}

function formatRaw(ctx, value, recurseTimes, typedArray) {
  let keys;
  let protoProps;
  if (ctx.showHidden && (recurseTimes <= ctx.depth || ctx.depth === null)) protoProps = [];

  const constructor = getConstructorName(value, ctx, recurseTimes, protoProps);
  if (protoProps !== undefined && protoProps.length === 0) protoProps = undefined;

  let tag = '';
  try {
    tag = value[Symbol.toStringTag];
  } catch {
    // Ignore error.
  }
  if (typeof tag !== 'string' ||
      (tag !== '' && (ctx.showHidden ? hasOwn : hasEnumerable)(value, Symbol.toStringTag))) {
    tag = '';
  }
  const t = typeOf(value);
  let base = '';
  let formatter = getEmptyFormatArray;
  let braces;
  let noIterator = true;
  let i = 0;
  let extrasType = kObjectType;
  let extraKeys;

  if (Symbol.iterator in value || constructor === null) {
    noIterator = false;
    if (Array.isArray(value)) {
      const prefix = (constructor !== 'Array' || tag !== '') ?
        getPrefix(constructor, tag, 'Array', `(${value.length})`) : '';
      keys = getOwnNonIndexProperties(value, ctx.showHidden);
      braces = [`${prefix}[`, ']'];
      if (value.length === 0 && keys.length === 0 && protoProps === undefined) return `${braces[0]}]`;
      extrasType = kArrayExtrasType;
      formatter = formatArray;
    } else if (t === 20) {
      const size = setSize(value);
      const prefix = getPrefix(constructor, tag, 'Set', `(${size})`);
      keys = getKeys(value, ctx.showHidden);
      formatter = constructor !== null ?
        (c, v, r) => formatSet(value, c, v, r) :
        (c, v, r) => formatSet(Set.prototype.values.call(value), c, v, r, size);
      if (size === 0 && keys.length === 0 && protoProps === undefined) return `${prefix}{}`;
      braces = [`${prefix}{`, '}'];
    } else if (t === 19) {
      const size = mapSize(value);
      const prefix = getPrefix(constructor, tag, 'Map', `(${size})`);
      keys = getKeys(value, ctx.showHidden);
      formatter = constructor !== null ?
        (c, v, r) => formatMap(value, c, v, r) :
        (c, v, r) => formatMap(Map.prototype.entries.call(value), c, v, r, size);
      if (size === 0 && keys.length === 0 && protoProps === undefined) return `${prefix}{}`;
      braces = [`${prefix}{`, '}'];
    } else if (t >= 4 && t <= 15) {
      keys = getOwnNonIndexProperties(value, ctx.showHidden);
      let bound = value;
      let fallback = '';
      if (constructor === null) {
        fallback = typedArrayTagGetter.call(value);
        bound = new globalThis[fallback](value);
      }
      const size = typedArrayLengthGetter.call(value);
      const prefix = getPrefix(constructor, tag, fallback, `(${size})`);
      braces = [`${prefix}[`, ']'];
      if (value.length === 0 && keys.length === 0 && !ctx.showHidden) return `${braces[0]}]`;
      formatter = (c) => formatTypedArray(bound, size, c);
      extrasType = kArrayExtrasType;
      if (ctx.showHidden) {
        extraKeys = ['BYTES_PER_ELEMENT', 'length', 'byteLength', 'byteOffset', 'buffer'];
        typedArray = true;
      }
    } else if (t === 33) {
      keys = getKeys(value, ctx.showHidden);
      braces = getIteratorBraces('Map', tag);
      formatter = formatUnknownIterator;
    } else if (t === 34) {
      keys = getKeys(value, ctx.showHidden);
      braces = getIteratorBraces('Set', tag);
      formatter = formatUnknownIterator;
    } else {
      noIterator = true;
    }
  }
  if (noIterator) {
    keys = getKeys(value, ctx.showHidden);
    braces = ['{', '}'];
    if (typeof value === 'function') {
      base = getFunctionBase(ctx, value, constructor, tag, t);
      if (keys.length === 0 && protoProps === undefined) return ctx.stylize(base, 'special');
    } else if (constructor === 'Object') {
      if (t === 25) {
        braces[0] = '[Arguments] {';
      } else if (tag !== '') {
        braces[0] = `${getPrefix(constructor, tag, 'Object')}{`;
      }
      if (keys.length === 0 && protoProps === undefined) return `${braces[0]}}`;
    } else if (t === 17) {
      base = RegExp.prototype.toString.call(constructor !== null ? value : new RegExp(value));
      const prefix = getPrefix(constructor, tag, 'RegExp');
      if (prefix !== 'RegExp ') base = `${prefix}${base}`;
      if ((keys.length === 0 && protoProps === undefined) || (recurseTimes > ctx.depth && ctx.depth !== null)) {
        return ctx.stylize(base, 'regexp');
      }
    } else if (t === 16) {
      base = Number.isNaN(Date.prototype.getTime.call(value)) ?
        Date.prototype.toString.call(value) :
        Date.prototype.toISOString.call(value);
      const prefix = getPrefix(constructor, tag, 'Date');
      if (prefix !== 'Date ') base = `${prefix}${base}`;
      if (keys.length === 0 && protoProps === undefined) return ctx.stylize(base, 'date');
    } else if (t === 24 || value instanceof Error) {
      base = formatError(value, constructor, tag, ctx, keys);
      if (keys.length === 0 && protoProps === undefined) return base;
    } else if (t === 1 || t === 2) {
      const arrayType = t === 1 ? 'ArrayBuffer' : 'SharedArrayBuffer';
      const prefix = getPrefix(constructor, tag, arrayType);
      if (typedArray === undefined) {
        formatter = formatArrayBuffer;
      } else if (keys.length === 0 && protoProps === undefined) {
        return `${prefix}{ [byteLength]: ${formatNumber(ctx.stylize, value.byteLength, false)} }`;
      }
      braces[0] = `${prefix}{`;
      extraKeys = ['byteLength'];
    } else if (t === 3) {
      braces[0] = `${getPrefix(constructor, tag, 'DataView')}{`;
      extraKeys = ['byteLength', 'byteOffset', 'buffer'];
    } else if (t === 18) {
      braces[0] = `${getPrefix(constructor, tag, 'Promise')}{`;
      formatter = formatPromise;
    } else if (t === 22) {
      braces[0] = `${getPrefix(constructor, tag, 'WeakSet')}{`;
      formatter = formatWeakCollection;
    } else if (t === 21) {
      braces[0] = `${getPrefix(constructor, tag, 'WeakMap')}{`;
      formatter = formatWeakCollection;
    } else if (types.isModuleNamespaceObject(value)) {
      braces[0] = `${getPrefix(constructor, tag, 'Module')}{`;
      const namespaceKeys = keys;
      formatter = (c, v, r) => formatNamespaceObject(namespaceKeys, c, v, r);
    } else if (t >= 28 && t <= 32) {
      base = getBoxedBase(value, ctx, keys, constructor, tag, t);
      if (keys.length === 0 && protoProps === undefined) return base;
    } else if (isURLInstance(value) && typeof value.href === 'string' &&
               !(recurseTimes > ctx.depth && ctx.depth !== null)) {
      base = value.href;
      if (keys.length === 0 && protoProps === undefined) return base;
    } else {
      if (keys.length === 0 && protoProps === undefined) return `${getCtxStyle(value, constructor, tag)}{}`;
      braces[0] = `${getCtxStyle(value, constructor, tag)}{`;
    }
  }

  if (recurseTimes > ctx.depth && ctx.depth !== null) {
    let constructorName = getCtxStyle(value, constructor, tag).slice(0, -1);
    if (constructor !== null) constructorName = `[${constructorName}]`;
    return ctx.stylize(constructorName, 'special');
  }
  recurseTimes += 1;

  ctx.seen.push(value);
  ctx.currentDepth = recurseTimes;
  let output;
  const indentationLvl = ctx.indentationLvl;
  try {
    output = formatter(ctx, value, recurseTimes);
    if (extraKeys !== undefined) {
      for (i = 0; i < extraKeys.length; i++) {
        let formatted;
        try {
          formatted = formatExtraProperties(ctx, value, recurseTimes, extraKeys[i], typedArray);
        } catch {
          const tempValue = { [extraKeys[i]]: value.buffer[extraKeys[i]] };
          formatted = formatExtraProperties(ctx, tempValue, recurseTimes, extraKeys[i], typedArray);
        }
        output.push(formatted);
      }
    }
    for (i = 0; i < keys.length; i++) {
      output.push(formatProperty(ctx, value, recurseTimes, keys[i], extrasType));
    }
    if (protoProps !== undefined) {
      for (i = 0; i < protoProps.length; i++) output.push(protoProps[i]);
    }
  } catch (err) {
    if (!isStackOverflowError(err)) throw err;
    const constructorName = getCtxStyle(value, constructor, tag).slice(0, -1);
    ctx.seen.pop();
    ctx.indentationLvl = indentationLvl;
    return ctx.stylize(
      `[${constructorName}: Inspection interrupted prematurely. Maximum call stack size exceeded.]`,
      'special');
  }
  if (ctx.circular !== undefined) {
    const index = ctx.circular.get(value);
    if (index !== undefined) {
      const reference = ctx.stylize(`<ref *${index}>`, 'special');
      if (ctx.compact !== true) {
        base = base === '' ? reference : `${reference} ${base}`;
      } else {
        braces[0] = `${reference} ${braces[0]}`;
      }
    }
  }
  ctx.seen.pop();

  if (ctx.sorted) {
    const comparator = ctx.sorted === true ? undefined : ctx.sorted;
    if (extrasType === kObjectType) {
      output.sort(comparator);
    } else if (keys.length > 1) {
      const sorted = output.slice(output.length - keys.length).sort(comparator);
      output.splice(output.length - keys.length, keys.length, ...sorted);
    }
  }

  const res = reduceToSingleString(ctx, output, base, braces, extrasType, recurseTimes, value);
  const budget = ctx.budget[ctx.indentationLvl] || 0;
  const newLength = budget + res.length;
  ctx.budget[ctx.indentationLvl] = newLength;
  if (newLength > 2 ** 27) ctx.depth = -1;
  return res;
}

const TypedArrayPrototype = Object.getPrototypeOf(Uint8Array.prototype);
const typedArrayTagGetter = Object.getOwnPropertyDescriptor(TypedArrayPrototype, Symbol.toStringTag).get;
const typedArrayLengthGetter = Object.getOwnPropertyDescriptor(TypedArrayPrototype, 'length').get;
const setSizeGetter = Object.getOwnPropertyDescriptor(Set.prototype, 'size').get;
const mapSizeGetter = Object.getOwnPropertyDescriptor(Map.prototype, 'size').get;
const setSize = (set) => setSizeGetter.call(set);
const mapSize = (map) => mapSizeGetter.call(map);

function getIteratorBraces(type, tag) {
  if (tag !== `${type} Iterator`) {
    if (tag !== '') tag += '] [';
    tag += `${type} Iterator`;
  }
  return [`[${tag}] {`, '}'];
}

// Iterator contents cannot be previewed without consuming the iterator.
function formatUnknownIterator(ctx) {
  return [ctx.stylize('<items unknown>', 'special')];
}

function getBoxedBase(value, ctx, keys, constructor, tag, t) {
  let fn;
  let type;
  if (t === 29) {
    fn = Number.prototype.valueOf;
    type = 'Number';
  } else if (t === 30) {
    fn = String.prototype.valueOf;
    type = 'String';
    keys.splice(0, value.length);
  } else if (t === 28) {
    fn = Boolean.prototype.valueOf;
    type = 'Boolean';
  } else if (t === 32) {
    fn = BigInt.prototype.valueOf;
    type = 'BigInt';
  } else {
    fn = Symbol.prototype.valueOf;
    type = 'Symbol';
  }
  let base = `[${type}`;
  if (type !== constructor) {
    if (constructor === null) base += ' (null prototype)';
    else base += ` (${constructor})`;
  }
  base += `: ${formatPrimitive(stylizeNoColor, fn.call(value), ctx)}]`;
  if (tag !== '' && tag !== constructor) base += ` [${tag}]`;
  if (keys.length !== 0 || ctx.stylize === stylizeNoColor) return base;
  return ctx.stylize(base, type.toLowerCase());
}

function getClassBase(value, constructor, tag) {
  const hasName = hasOwn(value, 'name');
  const name = (hasName && value.name) || '(anonymous)';
  let base = `class ${name}`;
  if (constructor !== 'Function' && constructor !== null) base += ` [${constructor}]`;
  if (tag !== '' && constructor !== tag) base += ` [${tag}]`;
  if (constructor !== null) {
    const superName = Object.getPrototypeOf(value).name;
    if (superName) base += ` extends ${superName}`;
  } else {
    base += ' extends [null prototype]';
  }
  return `[${base}]`;
}

const isWhiteSpaceCode = (c) => c === 32 || (c >= 9 && c <= 13) || c === 0xa0 || c === 0x1680 ||
  (c >= 0x2000 && c <= 0x200a) || c === 0x2028 || c === 0x2029 || c === 0x202f || c === 0x205f ||
  c === 0x3000 || c === 0xfeff;

// `class` source text (after the keyword) with comments removed, checked
// against /^(\s+[^(]*?)\s*{/.
function isClassSourceAfterKeyword(slice) {
  let stripped = '';
  let i = 0;
  while (i < slice.length) {
    const c = slice.charCodeAt(i);
    if (c === 47 && slice.charCodeAt(i + 1) === 47) {
      const end = slice.indexOf('\n', i + 2);
      if (end === -1) break;
      i = end + 1;
    } else if (c === 47 && slice.charCodeAt(i + 1) === 42) {
      const end = slice.indexOf('*/', i + 2);
      if (end === -1) {
        stripped += slice.slice(i);
        break;
      }
      i = end + 2;
    } else {
      stripped += slice[i];
      i++;
    }
  }
  if (stripped.length === 0 || !isWhiteSpaceCode(stripped.charCodeAt(0))) return false;
  const brace = stripped.indexOf('{');
  return brace !== -1 && !stripped.slice(0, brace).includes('(');
}

function getFunctionBase(ctx, value, constructor, tag, t) {
  let stringified = '';
  try {
    stringified = Function.prototype.toString.call(value);
  } catch {
    // Not a callable with source text: treat as an ordinary function.
  }
  if (stringified.startsWith('class') && stringified[stringified.length - 1] === '}') {
    const slice = stringified.slice(5, -1);
    const bracketIndex = slice.indexOf('{');
    if (bracketIndex !== -1 &&
        (!slice.slice(0, bracketIndex).includes('(') || isClassSourceAfterKeyword(slice))) {
      return getClassBase(value, constructor, tag);
    }
  }
  let type = 'Function';
  if (t === 36 || t === 37) type = `Generator${type}`;
  if (t === 35 || t === 37) type = `Async${type}`;
  let base = `[${type}`;
  if (constructor === null) base += ' (null prototype)';
  if (value.name === '') {
    base += ' (anonymous)';
  } else {
    base += `: ${typeof value.name === 'string' ? value.name : formatValue(ctx, value.name)}`;
  }
  base += ']';
  if (constructor !== type && constructor !== null) base += ` ${constructor}`;
  if (tag !== '' && constructor !== tag) base += ` [${tag}]`;
  return base;
}

function identicalSequenceRange(a, b) {
  for (let i = 0; i < a.length - 3; i++) {
    const pos = b.indexOf(a[i]);
    if (pos !== -1) {
      const rest = b.length - pos;
      if (rest > 3) {
        let len = 1;
        const maxLen = Math.min(a.length - i, rest);
        while (maxLen > len && a[i + len] === b[pos + len]) len++;
        if (len > 3) return [len, i];
      }
    }
  }
  return [0, 0];
}

function getDuplicateErrorFrameRanges(frames) {
  const result = [];
  const lineToPositions = new Map();
  for (let i = 0; i < frames.length; i++) {
    const positions = lineToPositions.get(frames[i]);
    if (positions === undefined) lineToPositions.set(frames[i], [i]);
    else positions[positions.length] = i;
  }
  const minimumDuplicateRange = 3;
  if (frames.length - lineToPositions.size <= minimumDuplicateRange) return result;

  for (let i = 0; i < frames.length - minimumDuplicateRange; i++) {
    const positions = lineToPositions.get(frames[i]);
    if (positions.length === 1 || positions[positions.length - 1] === i) continue;
    const current = positions.indexOf(i) + 1;
    if (current === positions.length) continue;
    let range = positions[positions.length - 1] - i;
    if (range < minimumDuplicateRange) continue;
    let extraSteps;
    if (current + 1 < positions.length) {
      let gcdRange = 0;
      for (let j = current; j < positions.length; j++) {
        let distance = positions[j] - i;
        while (distance !== 0) {
          const remainder = gcdRange % distance;
          if (gcdRange !== 0) {
            extraSteps ??= new Set();
            extraSteps.add(gcdRange);
          }
          gcdRange = distance;
          distance = remainder;
        }
        if (gcdRange === 1) break;
      }
      range = gcdRange;
      if (extraSteps) {
        extraSteps.delete(range);
        extraSteps = [...extraSteps];
      }
    }
    let maxRange = range;
    let maxDuplicates = 0;
    let duplicateRanges = 0;
    for (let nextStart = i + range; ; nextStart += range) {
      let equalFrames = 0;
      for (let j = 0; j < range; j++) {
        if (frames[i + j] !== frames[nextStart + j]) break;
        equalFrames++;
      }
      if (equalFrames !== range) {
        if (!extraSteps?.length) break;
        if (duplicateRanges !== 0 && maxRange * maxDuplicates < range * duplicateRanges) {
          maxRange = range;
          maxDuplicates = duplicateRanges;
        }
        range = extraSteps.pop();
        nextStart = i;
        duplicateRanges = 0;
        continue;
      }
      duplicateRanges++;
    }
    if (maxDuplicates !== 0 && maxRange * maxDuplicates >= range * duplicateRanges) {
      range = maxRange;
      duplicateRanges = maxDuplicates;
    }
    if (duplicateRanges * range >= 3) {
      result.push(i + range, range, duplicateRanges);
      i += range * (duplicateRanges + 1) - 1;
    }
  }
  return result;
}

function getStackString(ctx, error) {
  let stack;
  try {
    stack = error.stack;
  } catch {
    // A throwing stack getter is ignored.
  }
  if (stack) {
    if (typeof stack === 'string') return stack;
    ctx.seen.push(error);
    ctx.indentationLvl += 4;
    const result = formatValue(ctx, stack);
    ctx.indentationLvl -= 4;
    ctx.seen.pop();
    return `${Error.prototype.toString.call(error)}\n    ${result}`;
  }
  return Error.prototype.toString.call(error);
}

function getStackFrames(ctx, err, stack) {
  const frames = stack.split('\n');
  let cause;
  try {
    ({ cause } = err);
  } catch {
    // A throwing cause getter is ignored.
  }
  if (cause != null && isErrorLike(cause)) {
    const causeStack = getStackString(ctx, cause);
    const causeStackStart = causeStack.indexOf('\n    at');
    if (causeStackStart !== -1) {
      const causeFrames = causeStack.slice(causeStackStart + 1).split('\n');
      const { 0: len, 1: offset } = identicalSequenceRange(frames, causeFrames);
      if (len > 0) {
        const skipped = len - 2;
        const msg = `    ... ${skipped} lines matching cause stack trace ...`;
        frames.splice(offset + 1, skipped, ctx.stylize(msg, 'undefined'));
      }
    }
  }
  if (frames.length > 10) {
    const ranges = getDuplicateErrorFrameRanges(frames);
    for (let i = ranges.length - 3; i >= 0; i -= 3) {
      const offset = ranges[i];
      const length = ranges[i + 1];
      const duplicateRanges = ranges[i + 2];
      const msg = `    ... collapsed ${length * duplicateRanges} duplicate lines ` +
        'matching above ' +
        (duplicateRanges > 1 ? `${length} lines ${duplicateRanges} times...` : 'lines ...');
      frames.splice(offset, length * duplicateRanges, ctx.stylize(msg, 'undefined'));
    }
  }
  return frames;
}

// /^([A-Z][a-z_ A-Z0-9[\]()-]+)(?::|\n {4}at)/ or /^([a-z_A-Z0-9-]*Error)$/
function nullPrototypeErrorName(stack) {
  if (stack.length > 0 && isUpperCode(stack.charCodeAt(0))) {
    let j = 1;
    for (; j < stack.length; j++) {
      const c = stack.charCodeAt(j);
      if (!(isLowerCode(c) || isUpperCode(c) || isDigitCode(c) || c === 95 || c === 32 ||
            c === 91 || c === 93 || c === 40 || c === 41 || c === 45)) {
        break;
      }
    }
    if (j >= 2 && (stack.charCodeAt(j) === 58 || stack.startsWith('\n    at', j))) return stack.slice(0, j);
  }
  if (stack.endsWith('Error')) {
    for (let j = 0; j < stack.length; j++) {
      const c = stack.charCodeAt(j);
      if (!(isLowerCode(c) || isUpperCode(c) || isDigitCode(c) || c === 95 || c === 45)) return '';
    }
    return stack;
  }
  return '';
}

function improveStack(stack, constructor, name, tag) {
  let len = name.length;
  if (typeof name !== 'string') {
    stack = stack.replace(`${name}`, `${name} [${getPrefix(constructor, tag, 'Error').slice(0, -1)}]`);
  }
  if (constructor === null ||
      (name.endsWith('Error') && stack.startsWith(name) &&
       (stack.length === len || stack[len] === ':' || stack[len] === '\n'))) {
    let fallback = 'Error';
    if (constructor === null) {
      fallback = nullPrototypeErrorName(stack);
      len = fallback.length;
      fallback ||= 'Error';
    }
    const prefix = getPrefix(constructor, tag, fallback).slice(0, -1);
    if (name !== prefix) {
      if (prefix.includes(name)) {
        if (len === 0) stack = `${prefix}: ${stack}`;
        else stack = `${prefix}${stack.slice(len)}`;
      } else {
        stack = `${prefix} [${name}]${stack.slice(len)}`;
      }
    }
  }
  return stack;
}

function markNodeModules(ctx, line) {
  let tempLine = '';
  let lastPos = 0;
  let searchFrom = 0;
  while (true) {
    const nodeModulePosition = line.indexOf('node_modules', searchFrom);
    if (nodeModulePosition === -1) break;
    const separator = line[nodeModulePosition - 1];
    const after = line[nodeModulePosition + 12];
    if ((after !== '/' && after !== '\\') || (separator !== '/' && separator !== '\\')) {
      searchFrom = nodeModulePosition + 1;
      continue;
    }
    const moduleStart = nodeModulePosition + 13;
    tempLine += line.slice(lastPos, moduleStart);
    let moduleEnd = line.indexOf(separator, moduleStart);
    if (moduleEnd === -1) {
      moduleEnd = line.length;
    } else if (line[moduleStart] === '@') {
      moduleEnd = line.indexOf(separator, moduleEnd + 1);
      if (moduleEnd === -1) moduleEnd = line.length;
    }
    tempLine += ctx.stylize(line.slice(moduleStart, moduleEnd), 'module');
    lastPos = moduleEnd;
    searchFrom = moduleEnd;
  }
  if (lastPos !== 0) line = tempLine + line.slice(lastPos);
  return line;
}

function markCwd(ctx, line, workingDirectory) {
  let cwdStartPos = line.indexOf(workingDirectory);
  let tempLine = '';
  let cwdLength = workingDirectory.length;
  if (cwdStartPos !== -1) {
    if (line.slice(cwdStartPos - 7, cwdStartPos) === 'file://') {
      cwdLength += 7;
      cwdStartPos -= 7;
    }
    const start = line[cwdStartPos - 1] === '(' ? cwdStartPos - 1 : cwdStartPos;
    const end = start !== cwdStartPos && line.endsWith(')') ? -1 : line.length;
    const workingDirectoryEndPos = cwdStartPos + cwdLength + 1;
    const cwdSlice = line.slice(start, workingDirectoryEndPos);
    tempLine += line.slice(0, start);
    tempLine += ctx.stylize(cwdSlice, 'undefined');
    tempLine += line.slice(workingDirectoryEndPos, end);
    if (end === -1) tempLine += ctx.stylize(')', 'undefined');
  } else {
    tempLine += line;
  }
  return tempLine;
}

function safeGetCWD() {
  try {
    const process = getProcess();
    return process && typeof process.cwd === 'function' ? process.cwd() : undefined;
  } catch {
    return undefined;
  }
}

function formatError(err, constructor, tag, ctx, keys) {
  let message;
  let name;
  let stack;
  try {
    stack = getStackString(ctx, err);
  } catch {
    return objectToString(err);
  }
  let messageIsGetterThatThrows = false;
  try {
    message = err.message;
  } catch {
    messageIsGetterThatThrows = true;
  }
  let nameIsGetterThatThrows = false;
  try {
    name = err.name;
  } catch {
    nameIsGetterThatThrows = true;
  }

  if (!ctx.showHidden && keys.length !== 0) {
    const index = keys.indexOf('stack');
    if (index !== -1) keys.splice(index, 1);
    if (!messageIsGetterThatThrows) {
      const messageIndex = keys.indexOf('message');
      if (messageIndex !== -1 && (typeof message !== 'string' || stack.includes(message))) {
        keys.splice(messageIndex, 1);
      }
    }
    if (!nameIsGetterThatThrows) {
      const nameIndex = keys.indexOf('name');
      if (nameIndex !== -1 && (typeof name !== 'string' || stack.includes(name))) {
        keys.splice(nameIndex, 1);
      }
    }
  }
  name ??= 'Error';

  if (hasOwn(err, 'cause') && (keys.length === 0 || !keys.includes('cause'))) keys.push('cause');

  try {
    const errors = err.errors;
    if (Array.isArray(errors) && hasOwn(err, 'errors') && (keys.length === 0 || !keys.includes('errors'))) {
      keys.push('errors');
    }
  } catch {
    // A throwing errors getter is ignored.
  }

  stack = improveStack(stack, constructor, name, tag);

  let pos = (message && stack.indexOf(message)) || -1;
  if (pos !== -1) pos += message.length;
  const stackStart = stack.indexOf('\n    at', pos);
  if (stackStart === -1) {
    stack = `[${stack}]`;
  } else {
    let newStack = stack.slice(0, stackStart);
    const lines = getStackFrames(ctx, err, stack.slice(stackStart + 1));
    if (ctx.colors) {
      const workingDirectory = safeGetCWD();
      for (let line of lines) {
        newStack += '\n';
        line = markNodeModules(ctx, line);
        if (workingDirectory !== undefined) {
          let newLine = markCwd(ctx, line, workingDirectory);
          if (newLine === line) newLine = markCwd(ctx, line, `file://${workingDirectory}`);
          line = newLine;
        }
        newStack += line;
      }
    } else {
      newStack += `\n${lines.join('\n')}`;
    }
    stack = newStack;
  }
  if (ctx.indentationLvl !== 0) {
    stack = stack.replaceAll('\n', `\n${' '.repeat(ctx.indentationLvl)}`);
  }
  return stack;
}

function groupArrayElements(ctx, output, value) {
  let totalLength = 0;
  let maxLength = 0;
  let i = 0;
  let outputLength = output.length;
  if (ctx.maxArrayLength < output.length) outputLength--;
  const separatorSpace = 2;
  const dataLen = new Array(outputLength);
  for (; i < outputLength; i++) {
    const len = getStringWidth(output[i], ctx.colors);
    dataLen[i] = len;
    totalLength += len + separatorSpace;
    if (maxLength < len) maxLength = len;
  }
  const actualMax = maxLength + separatorSpace;
  if (actualMax * 3 + ctx.indentationLvl < ctx.breakLength &&
      (totalLength / actualMax > 5 || maxLength <= 6)) {
    const approxCharHeights = 2.5;
    const averageBias = Math.sqrt(actualMax - totalLength / output.length);
    const biasedMax = Math.max(actualMax - 3 - averageBias, 1);
    const columns = Math.min(
      Math.round(Math.sqrt(approxCharHeights * biasedMax * outputLength) / biasedMax),
      Math.floor((ctx.breakLength - ctx.indentationLvl) / actualMax),
      ctx.compact * 4,
      15,
    );
    if (columns <= 1) return output;
    const tmp = [];
    const maxLineLength = [];
    for (let c = 0; c < columns; c++) {
      let lineMaxLength = 0;
      for (let j = c; j < output.length; j += columns) {
        if (dataLen[j] > lineMaxLength) lineMaxLength = dataLen[j];
      }
      maxLineLength[c] = lineMaxLength + separatorSpace;
    }
    let padStart = true;
    if (value !== undefined) {
      for (let k = 0; k < output.length; k++) {
        if (typeof value[k] !== 'number' && typeof value[k] !== 'bigint') {
          padStart = false;
          break;
        }
      }
    }
    for (let k = 0; k < outputLength; k += columns) {
      const max = Math.min(k + columns, outputLength);
      let str = '';
      let j = k;
      for (; j < max - 1; j++) {
        const padding = maxLineLength[j - k] + output[j].length - dataLen[j];
        str += padStart ? `${output[j]}, `.padStart(padding, ' ') : `${output[j]}, `.padEnd(padding, ' ');
      }
      if (padStart) {
        const padding = maxLineLength[j - k] + output[j].length - dataLen[j] - separatorSpace;
        str += output[j].padStart(padding, ' ');
      } else {
        str += output[j];
      }
      tmp.push(str);
    }
    if (ctx.maxArrayLength < output.length) tmp.push(output[outputLength]);
    output = tmp;
  }
  return output;
}

function addNumericSeparator(integerString) {
  let result = '';
  let i = integerString.length;
  const start = integerString[0] === '-' ? 1 : 0;
  for (; i >= start + 4; i -= 3) result = `_${integerString.slice(i - 3, i)}${result}`;
  return i === integerString.length ? integerString : `${integerString.slice(0, i)}${result}`;
}

function addNumericSeparatorEnd(integerString) {
  let result = '';
  let i = 0;
  for (; i < integerString.length - 3; i += 3) result += `${integerString.slice(i, i + 3)}_`;
  return i === 0 ? integerString : `${result}${integerString.slice(i)}`;
}

const remainingText = (remaining) => `... ${remaining} more item${remaining > 1 ? 's' : ''}`;

function formatNumber(fn, number, numericSeparator) {
  if (Object.is(number, -0)) return fn('-0', 'number');
  if (!numericSeparator) return fn(`${number}`, 'number');
  const numberString = String(number);
  const integer = Math.trunc(number);
  if (integer === number) {
    if (!Number.isFinite(number) || numberString.includes('e')) return fn(numberString, 'number');
    return fn(addNumericSeparator(numberString), 'number');
  }
  if (Number.isNaN(number) || numberString.includes('e')) return fn(numberString, 'number');
  const decimalIndex = numberString.indexOf('.');
  const integerPart = numberString.slice(0, decimalIndex);
  const fractionalPart = numberString.slice(decimalIndex + 1);
  return fn(`${addNumericSeparator(integerPart)}.${addNumericSeparatorEnd(fractionalPart)}`, 'number');
}

function formatBigInt(fn, bigint, numericSeparator) {
  const string = String(bigint);
  if (!numericSeparator) return fn(`${string}n`, 'bigint');
  return fn(`${addNumericSeparator(string)}n`, 'bigint');
}

// Splits after every '\n' (like /(?<=\n)/), never producing a trailing ''.
function splitLinesKeepingNewline(value) {
  const lines = [];
  let start = 0;
  let index = value.indexOf('\n');
  while (index !== -1 && index + 1 < value.length) {
    lines.push(value.slice(start, index + 1));
    start = index + 1;
    index = value.indexOf('\n', start);
  }
  lines.push(value.slice(start));
  return lines;
}

function formatPrimitive(fn, value, ctx) {
  if (typeof value === 'string') {
    let trailer = '';
    if (value.length > ctx.maxStringLength) {
      const remaining = value.length - ctx.maxStringLength;
      value = value.slice(0, ctx.maxStringLength);
      trailer = `... ${remaining} more character${remaining > 1 ? 's' : ''}`;
    }
    if (ctx.compact !== true &&
        value.length > kMinLineLength &&
        value.length > ctx.breakLength - ctx.indentationLvl - 4) {
      const lines = splitLinesKeepingNewline(value);
      let out = '';
      const joiner = ` +\n${' '.repeat(ctx.indentationLvl + 2)}`;
      for (let i = 0; i < lines.length; i++) {
        if (i !== 0) out += joiner;
        out += fn(strEscape(lines[i]), 'string');
      }
      return out + trailer;
    }
    return fn(strEscape(value), 'string') + trailer;
  }
  if (typeof value === 'number') return formatNumber(fn, value, ctx.numericSeparator);
  if (typeof value === 'bigint') return formatBigInt(fn, value, ctx.numericSeparator);
  if (typeof value === 'boolean') return fn(`${value}`, 'boolean');
  if (typeof value === 'undefined') return fn('undefined', 'undefined');
  return fn(Symbol.prototype.toString.call(value), 'symbol');
}

function formatNamespaceObject(keys, ctx, value, recurseTimes) {
  const output = new Array(keys.length);
  for (let i = 0; i < keys.length; i++) {
    try {
      output[i] = formatProperty(ctx, value, recurseTimes, keys[i], kObjectType);
    } catch (err) {
      if (!(err instanceof ReferenceError)) throw err;
      const tmp = { [keys[i]]: '' };
      output[i] = formatProperty(ctx, tmp, recurseTimes, keys[i], kObjectType);
      const pos = output[i].lastIndexOf(' ');
      output[i] = output[i].slice(0, pos + 1) + ctx.stylize('<uninitialized>', 'special');
    }
  }
  keys.length = 0;
  return output;
}

function formatSpecialArray(ctx, value, recurseTimes, maxLength, output, i) {
  const keys = Object.keys(value);
  let index = i;
  for (; i < keys.length && output.length < maxLength; i++) {
    const key = keys[i];
    const tmp = +key;
    if (tmp > 2 ** 32 - 2) break;
    if (`${index}` !== key) {
      if (!isCanonicalNumberKey(key)) break;
      const emptyItems = tmp - index;
      output.push(ctx.stylize(`<${emptyItems} empty item${emptyItems > 1 ? 's' : ''}>`, 'undefined'));
      index = tmp;
      if (output.length === maxLength) break;
    }
    output.push(formatProperty(ctx, value, recurseTimes, key, kArrayType));
    index++;
  }
  const remaining = value.length - index;
  if (output.length !== maxLength) {
    if (remaining > 0) {
      output.push(ctx.stylize(`<${remaining} empty item${remaining > 1 ? 's' : ''}>`, 'undefined'));
    }
  } else if (remaining > 0) {
    output.push(remainingText(remaining));
  }
  return output;
}

const hexDigits = '0123456789abcdef';

function formatArrayBuffer(ctx, value) {
  let buffer;
  try {
    buffer = new Uint8Array(value);
  } catch {
    return [ctx.stylize('(detached)', 'special')];
  }
  const len = Math.min(ctx.maxArrayLength, buffer.length);
  let str = '';
  for (let i = 0; i < len; i++) {
    const byte = buffer[i];
    if (i !== 0) str += ' ';
    str += hexDigits[byte >> 4] + hexDigits[byte & 15];
  }
  const remaining = buffer.length - ctx.maxArrayLength;
  if (remaining > 0) str += ` ... ${remaining} more byte${remaining > 1 ? 's' : ''}`;
  return [`${ctx.stylize('[Uint8Contents]', 'special')}: <${str}>`];
}

function formatArray(ctx, value, recurseTimes) {
  const valLen = value.length;
  const len = Math.min(Math.max(0, ctx.maxArrayLength), valLen);
  const remaining = valLen - len;
  const output = [];
  for (let i = 0; i < len; i++) {
    const desc = Object.getOwnPropertyDescriptor(value, i);
    if (desc === undefined) return formatSpecialArray(ctx, value, recurseTimes, len, output, i);
    output.push(formatProperty(ctx, value, recurseTimes, i, kArrayType, desc));
  }
  if (remaining > 0) output.push(remainingText(remaining));
  return output;
}

function formatTypedArray(value, length, ctx) {
  const maxLength = Math.min(Math.max(0, ctx.maxArrayLength), length);
  const remaining = value.length - maxLength;
  const output = new Array(maxLength);
  const elementFormatter = value.length > 0 && typeof value[0] === 'number' ? formatNumber : formatBigInt;
  for (let i = 0; i < maxLength; ++i) {
    output[i] = elementFormatter(ctx.stylize, value[i], ctx.numericSeparator);
  }
  if (remaining > 0) output[maxLength] = remainingText(remaining);
  return output;
}

// `iterable` is the Set itself, or a values iterator for null-prototype Sets.
function formatSet(iterable, ctx, ignored, recurseTimes, size) {
  const length = size === undefined ? iterable.size : size;
  const maxLength = Math.min(Math.max(0, ctx.maxArrayLength), length);
  const remaining = length - maxLength;
  const output = [];
  ctx.indentationLvl += 2;
  let i = 0;
  for (const v of iterable) {
    if (i >= maxLength) break;
    output.push(formatValue(ctx, v, recurseTimes));
    i++;
  }
  if (remaining > 0) output.push(remainingText(remaining));
  ctx.indentationLvl -= 2;
  return output;
}

function formatMap(iterable, ctx, ignored, recurseTimes, size) {
  const length = size === undefined ? iterable.size : size;
  const maxLength = Math.min(Math.max(0, ctx.maxArrayLength), length);
  const remaining = length - maxLength;
  const output = [];
  ctx.indentationLvl += 2;
  let i = 0;
  for (const { 0: k, 1: v } of iterable) {
    if (i >= maxLength) break;
    output.push(`${formatValue(ctx, k, recurseTimes)} => ${formatValue(ctx, v, recurseTimes)}`);
    i++;
  }
  if (remaining > 0) output.push(remainingText(remaining));
  ctx.indentationLvl -= 2;
  return output;
}

function formatWeakCollection(ctx) {
  return [ctx.stylize('<items unknown>', 'special')];
}

function formatPromise(ctx, value, recurseTimes) {
  if (promiseState === null) return [ctx.stylize('<unknown>', 'special')];
  const state = promiseState(value);
  if (state === 0) return [ctx.stylize('<pending>', 'special')];
  ctx.indentationLvl += 2;
  const str = formatValue(ctx, promiseResult(value), recurseTimes);
  ctx.indentationLvl -= 2;
  return [state === 2 ? `${ctx.stylize('<rejected>', 'special')} ${str}` : str];
}

function formatExtraProperties(ctx, value, recurseTimes, key, typedArray) {
  ctx.indentationLvl += 2;
  const str = formatValue(ctx, value[key], recurseTimes, typedArray);
  ctx.indentationLvl -= 2;
  return `${ctx.stylize(`[${key}]`, 'string')}: ${str}`;
}

function formatProperty(ctx, value, recurseTimes, key, type, desc, original = value) {
  let name;
  let str;
  let extra = ' ';
  desc ??= Object.getOwnPropertyDescriptor(value, key) || { value: value[key], enumerable: true };
  if (desc.value !== undefined) {
    const diff = (ctx.compact !== true || type !== kObjectType) ? 2 : 3;
    ctx.indentationLvl += diff;
    str = formatValue(ctx, desc.value, recurseTimes);
    if (diff === 3 && ctx.breakLength < getStringWidth(str, ctx.colors)) {
      extra = `\n${' '.repeat(ctx.indentationLvl)}`;
    }
    ctx.indentationLvl -= diff;
  } else if (desc.get !== undefined) {
    const label = desc.set !== undefined ? 'Getter/Setter' : 'Getter';
    const s = ctx.stylize;
    const sp = 'special';
    if (ctx.getters && (ctx.getters === true ||
          (ctx.getters === 'get' && desc.set === undefined) ||
          (ctx.getters === 'set' && desc.set !== undefined))) {
      ctx.indentationLvl += 2;
      try {
        const tmp = desc.get.call(original);
        if (tmp === null) {
          str = `${s(`[${label}:`, sp)} ${s('null', 'null')}${s(']', sp)}`;
        } else if (typeof tmp === 'object' || typeof tmp === 'function') {
          str = `${s(`[${label}]`, sp)} ${formatValue(ctx, tmp, recurseTimes)}`;
        } else {
          str = `${s(`[${label}:`, sp)} ${formatPrimitive(s, tmp, ctx)}${s(']', sp)}`;
        }
      } catch (err) {
        const message = `<Inspection threw (${formatValue(ctx, err, recurseTimes)})>`;
        str = `${s(`[${label}:`, sp)} ${message}${s(']', sp)}`;
      }
      ctx.indentationLvl -= 2;
    } else {
      str = ctx.stylize(`[${label}]`, sp);
    }
  } else if (desc.set !== undefined) {
    str = ctx.stylize('[Setter]', 'special');
  } else {
    str = ctx.stylize('undefined', 'undefined');
  }
  if (type === kArrayType) return str;
  if (typeof key === 'symbol') {
    name = ctx.stylize(escapeString(Symbol.prototype.toString.call(key), 39), 'symbol');
  } else if (isIdentifierKey(key)) {
    name = key === '__proto__' ? "['__proto__']" : ctx.stylize(key, 'name');
  } else {
    name = ctx.stylize(strEscape(key), 'string');
  }
  if (desc.enumerable === false) name = `[${name}]`;
  return `${name}:${extra}${str}`;
}

function isBelowBreakLength(ctx, output, start, base) {
  if (ctx.breakLength === Infinity) {
    if (base !== '' && base.includes('\n')) return false;
    for (let i = 0; i < output.length; i++) {
      if (typeof output[i] === 'string' && output[i].includes('\n')) return false;
    }
    return true;
  }
  let totalLength = output.length + start;
  if (totalLength + output.length > ctx.breakLength) return false;
  for (let i = 0; i < output.length; i++) {
    totalLength += ctx.colors ? removeColors(output[i]).length : output[i].length;
    if (totalLength > ctx.breakLength) return false;
  }
  return base === '' || !base.includes('\n');
}

function reduceToSingleString(ctx, output, base, braces, extrasType, recurseTimes, value) {
  if (ctx.compact !== true) {
    if (typeof ctx.compact === 'number' && ctx.compact >= 1) {
      const entries = output.length;
      if (extrasType === kArrayExtrasType && entries > 6) {
        output = groupArrayElements(ctx, output, value);
      }
      if (ctx.currentDepth - recurseTimes < ctx.compact && entries === output.length) {
        const start = output.length + ctx.indentationLvl + braces[0].length + base.length + 10;
        if (isBelowBreakLength(ctx, output, start, base)) {
          const joinedOutput = output.join(', ');
          if (!joinedOutput.includes('\n')) {
            return `${base ? `${base} ` : ''}${braces[0]} ${joinedOutput} ${braces[1]}`;
          }
        }
      }
    }
    const indentation = `\n${' '.repeat(ctx.indentationLvl)}`;
    return `${base ? `${base} ` : ''}${braces[0]}${indentation}  ${
      output.join(`,${indentation}  `)}${indentation}${braces[1]}`;
  }
  if (isBelowBreakLength(ctx, output, 0, base)) {
    return `${braces[0]}${base ? ` ${base}` : ''} ${output.join(', ')} ${braces[1]}`;
  }
  const indentation = ' '.repeat(ctx.indentationLvl);
  const ln = base === '' && braces[0].length === 1 ? ' ' : `${base ? ` ${base}` : ''}\n${indentation}  `;
  return `${braces[0]}${ln}${output.join(`,\n${indentation}  `)} ${braces[1]}`;
}

// ---------------------------------------------------------------------------
// String width and VT control characters
// ---------------------------------------------------------------------------

function isFullWidthCodePoint(code) {
  return code >= 0x1100 && (
    code <= 0x115f ||
    code === 0x2329 ||
    code === 0x232a ||
    (code >= 0x2e80 && code <= 0x3247 && code !== 0x303f) ||
    (code >= 0x3250 && code <= 0x4dbf) ||
    (code >= 0x4e00 && code <= 0xa4c6) ||
    (code >= 0xa960 && code <= 0xa97c) ||
    (code >= 0xac00 && code <= 0xd7a3) ||
    (code >= 0xf900 && code <= 0xfaff) ||
    (code >= 0xfe10 && code <= 0xfe19) ||
    (code >= 0xfe30 && code <= 0xfe6b) ||
    (code >= 0xff01 && code <= 0xff60) ||
    (code >= 0xffe0 && code <= 0xffe6) ||
    (code >= 0x1b000 && code <= 0x1b001) ||
    (code >= 0x1f200 && code <= 0x1f251) ||
    (code >= 0x1f300 && code <= 0x1f64f) ||
    (code >= 0x20000 && code <= 0x3fffd)
  );
}

function isZeroWidthCodePoint(code) {
  return code <= 0x1F ||
    (code >= 0x7F && code <= 0x9F) ||
    (code >= 0x300 && code <= 0x36F) ||
    (code >= 0x200B && code <= 0x200F) ||
    (code >= 0x20D0 && code <= 0x20FF) ||
    (code >= 0xFE00 && code <= 0xFE0F) ||
    (code >= 0xFE20 && code <= 0xFE2F) ||
    (code >= 0xE0100 && code <= 0xE01EF);
}

function getStringWidth(str, removeControlChars = true) {
  if (removeControlChars) str = stripVTControlCharactersUnchecked(str);
  let width = 0;
  for (let i = 0; i < str.length; i++) {
    let code = str.charCodeAt(i);
    if (code < 127) {
      width += code >= 32 ? 1 : 0;
      continue;
    }
    if (code >= 0xd800 && code <= 0xdbff && i + 1 < str.length) {
      const next = str.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        code = (code - 0xd800) * 0x400 + next - 0xdc00 + 0x10000;
        i++;
      }
    }
    if (isFullWidthCodePoint(code)) width += 2;
    else if (!isZeroWidthCodePoint(code)) width++;
  }
  return width;
}

// [\dA-PR-TZcf-nq-uy=><~]
function isAnsiFinalCode(c) {
  return isDigitCode(c) || (c >= 65 && c <= 80) || (c >= 82 && c <= 84) || c === 90 || c === 99 ||
    (c >= 102 && c <= 110) || (c >= 113 && c <= 117) || c === 121 || c === 61 || c === 62 ||
    c === 60 || c === 126;
}

// Greedy `(?:\d{1,4}(?:[;:]\d{0,4})*)?` followed by a final character, with
// the backtracking order of the regular expression. Returns the end of the
// match or -1.
function matchAnsiParams(str, pos) {
  const len = str.length;
  let digits = 0;
  while (digits < 4 && pos + digits < len && isDigitCode(str.charCodeAt(pos + digits))) digits++;
  for (let n = digits; n >= 1; n--) {
    const end = matchAnsiParamTail(str, pos + n);
    if (end !== -1) return end;
  }
  // The optional group matched nothing.
  return pos < len && isAnsiFinalCode(str.charCodeAt(pos)) ? pos + 1 : -1;
}

function matchAnsiParamTail(str, pos) {
  const len = str.length;
  const c = str.charCodeAt(pos);
  if (pos < len && (c === 59 || c === 58)) {
    let digits = 0;
    while (digits < 4 && pos + 1 + digits < len && isDigitCode(str.charCodeAt(pos + 1 + digits))) digits++;
    for (let n = digits; n >= 0; n--) {
      const end = matchAnsiParamTail(str, pos + 1 + n);
      if (end !== -1) return end;
    }
  }
  return pos < len && isAnsiFinalCode(c) ? pos + 1 : -1;
}

// Length of the ANSI escape sequence at `pos` (ESC or CSI), or 0. Matches
// the alternation used by Node (chalk/ansi-regex):
//   \u001B\][\s\S]*?(?:\u0007|\u001B\|\u009C)
//   [\u001B\u009B][[\]()#;?]*(?:\d{1,4}(?:[;:]\d{0,4})*)?[\dA-PR-TZcf-nq-uy=><~]
function ansiSequenceEnd(str, pos) {
  const len = str.length;
  if (str.charCodeAt(pos) === 0x1b && str.charCodeAt(pos + 1) === 93) {
    for (let i = pos + 2; i < len; i++) {
      const c = str.charCodeAt(i);
      if (c === 0x07 || c === 0x9c) return i + 1;
      if (c === 0x1b && str.charCodeAt(i + 1) === 92) return i + 2;
    }
  }
  let i = pos + 1;
  while (i < len) {
    const c = str.charCodeAt(i);
    if (c === 91 || c === 93 || c === 40 || c === 41 || c === 35 || c === 59 || c === 63) i++;
    else break;
  }
  return matchAnsiParams(str, i);
}

function stripVTControlCharactersUnchecked(str) {
  if (str.indexOf('\u001B') === -1 && str.indexOf('\u009B') === -1) return str;
  let result = '';
  let last = 0;
  for (let i = 0; i < str.length; i++) {
    const c = str.charCodeAt(i);
    if (c !== 0x1b && c !== 0x9b) continue;
    const end = ansiSequenceEnd(str, i);
    if (end === -1) continue;
    result += str.slice(last, i);
    last = end;
    i = end - 1;
  }
  return last === 0 ? str : result + str.slice(last);
}

function stripVTControlCharacters(str) {
  validateString(str, 'str');
  return stripVTControlCharactersUnchecked(str);
}

// ---------------------------------------------------------------------------
// format()
// ---------------------------------------------------------------------------

function hasBuiltInToString(value) {
  let hasOwnToString = hasOwn;
  let hasOwnToPrimitive = hasOwn;
  if (typeof value.toString !== 'function') {
    if (typeof value[Symbol.toPrimitive] !== 'function') return true;
    if (hasOwn(value, Symbol.toPrimitive)) return false;
    hasOwnToString = returnFalse;
  } else if (hasOwn(value, 'toString')) {
    return false;
  } else if (typeof value[Symbol.toPrimitive] !== 'function') {
    hasOwnToPrimitive = returnFalse;
  } else if (hasOwn(value, Symbol.toPrimitive)) {
    return false;
  }
  let pointer = value;
  do {
    pointer = Object.getPrototypeOf(pointer);
  } while (!hasOwnToString(pointer, 'toString') && !hasOwnToPrimitive(pointer, Symbol.toPrimitive));
  const descriptor = Object.getOwnPropertyDescriptor(pointer, 'constructor');
  return descriptor !== undefined && typeof descriptor.value === 'function' &&
    isBuiltInName(descriptor.value.name);
}

function returnFalse() {
  return false;
}

const firstErrorLine = (error) => String(error.message).split('\n', 1)[0];
let circularErrorMessage;
function tryStringify(arg) {
  try {
    return JSON.stringify(arg);
  } catch (err) {
    if (!circularErrorMessage) {
      try {
        const a = {};
        a.a = a;
        JSON.stringify(a);
      } catch (circularError) {
        circularErrorMessage = firstErrorLine(circularError);
      }
    }
    if (err.name === 'TypeError' && firstErrorLine(err) === circularErrorMessage) return '[Circular]';
    throw err;
  }
}

function format(...args) {
  return formatWithOptionsInternal(undefined, args);
}

function formatWithOptions(inspectOptions, ...args) {
  validateObject(inspectOptions, 'inspectOptions', true);
  return formatWithOptionsInternal(inspectOptions, args);
}

function formatNumberNoColor(number, options) {
  return formatNumber(stylizeNoColor, number,
    options?.numericSeparator ?? inspectDefaultOptions.numericSeparator);
}

function formatBigIntNoColor(bigint, options) {
  return formatBigInt(stylizeNoColor, bigint,
    options?.numericSeparator ?? inspectDefaultOptions.numericSeparator);
}

function formatWithOptionsInternal(inspectOptions, args) {
  const first = args[0];
  let a = 0;
  let str = '';
  let join = '';

  if (typeof first === 'string') {
    if (args.length === 1) return first;
    let tempStr;
    let lastPos = 0;
    for (let i = 0; i < first.length - 1; i++) {
      if (first.charCodeAt(i) === 37) { // '%'
        const nextChar = first.charCodeAt(++i);
        if (a + 1 !== args.length) {
          switch (nextChar) {
            case 115: { // 's'
              const tempArg = args[++a];
              if (typeof tempArg === 'number') {
                tempStr = formatNumberNoColor(tempArg, inspectOptions);
              } else if (typeof tempArg === 'bigint') {
                tempStr = formatBigIntNoColor(tempArg, inspectOptions);
              } else if (typeof tempArg !== 'object' || tempArg === null || !hasBuiltInToString(tempArg)) {
                tempStr = String(tempArg);
              } else {
                tempStr = inspect(tempArg, { ...inspectOptions, compact: 3, colors: false, depth: 0 });
              }
              break;
            }
            case 106: // 'j'
              tempStr = tryStringify(args[++a]);
              break;
            case 100: { // 'd'
              const tempNum = args[++a];
              if (typeof tempNum === 'bigint') tempStr = formatBigIntNoColor(tempNum, inspectOptions);
              else if (typeof tempNum === 'symbol') tempStr = 'NaN';
              else tempStr = formatNumberNoColor(Number(tempNum), inspectOptions);
              break;
            }
            case 79: // 'O'
              tempStr = inspect(args[++a], inspectOptions);
              break;
            case 111: // 'o'
              tempStr = inspect(args[++a], { ...inspectOptions, showHidden: true, showProxy: true, depth: 4 });
              break;
            case 105: { // 'i'
              const tempInteger = args[++a];
              if (typeof tempInteger === 'bigint') tempStr = formatBigIntNoColor(tempInteger, inspectOptions);
              else if (typeof tempInteger === 'symbol') tempStr = 'NaN';
              else tempStr = formatNumberNoColor(Number.parseInt(tempInteger), inspectOptions);
              break;
            }
            case 102: { // 'f'
              const tempFloat = args[++a];
              if (typeof tempFloat === 'symbol') tempStr = 'NaN';
              else tempStr = formatNumberNoColor(Number.parseFloat(tempFloat), inspectOptions);
              break;
            }
            case 99: // 'c'
              a += 1;
              tempStr = '';
              break;
            case 37: // '%'
              str += first.slice(lastPos, i);
              lastPos = i + 1;
              continue;
            default:
              continue;
          }
          if (lastPos !== i - 1) str += first.slice(lastPos, i - 1);
          str += tempStr;
          lastPos = i + 1;
        } else if (nextChar === 37) {
          str += first.slice(lastPos, i);
          lastPos = i + 1;
        }
      }
    }
    if (lastPos !== 0) {
      a++;
      join = ' ';
      if (lastPos < first.length) str += first.slice(lastPos);
    }
  }

  while (a < args.length) {
    const value = args[a];
    str += join;
    str += typeof value !== 'string' ? inspect(value, inspectOptions) : value;
    join = ' ';
    a++;
  }
  return str;
}

// ---------------------------------------------------------------------------
// styleText()
// ---------------------------------------------------------------------------

const kEscape = '\u001b[';
const kEscapeEnd = 'm';
const kHexCloseSeq = `${kEscape}39${kEscapeEnd}`;

let styleCache;

function codesToStyle(codes) {
  const openNum = codes[0];
  return {
    __proto__: null,
    openSeq: kEscape + openNum + kEscapeEnd,
    closeSeq: kEscape + codes[1] + kEscapeEnd,
    keepClose: openNum === 2 || openNum === 1,
  };
}

function getStyleCache() {
  if (styleCache === undefined) {
    styleCache = { __proto__: null };
    const colors = inspect.colors;
    for (const key of Object.getOwnPropertyNames(colors)) {
      const codes = colors[key];
      if (codes) styleCache[key] = codesToStyle(codes);
    }
  }
  return styleCache;
}

function replaceCloseCode(str, closeSeq, openSeq, keepClose) {
  const closeLen = closeSeq.length;
  let index = str.indexOf(closeSeq);
  if (index === -1) return str;
  let result = '';
  let lastIndex = 0;
  const replacement = keepClose ? closeSeq + openSeq : openSeq;
  do {
    const afterClose = index + closeLen;
    if (afterClose < str.length) {
      result += str.slice(lastIndex, index) + replacement;
      lastIndex = afterClose;
    } else {
      break;
    }
    index = str.indexOf(closeSeq, lastIndex);
  } while (index !== -1);
  return result + str.slice(lastIndex);
}

function hexValue(c) {
  if (isDigitCode(c)) return c - 48;
  if (c >= 97 && c <= 102) return c - 87;
  if (c >= 65 && c <= 70) return c - 55;
  return -1;
}

// /^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/ — returns the 24-bit open sequence.
function hexOpenSequence(hex) {
  if (hex[0] !== '#' || (hex.length !== 4 && hex.length !== 7)) return undefined;
  const digits = [];
  for (let i = 1; i < hex.length; i++) {
    const v = hexValue(hex.charCodeAt(i));
    if (v === -1) return undefined;
    digits.push(v);
  }
  let r;
  let g;
  let b;
  if (digits.length === 3) {
    r = digits[0] * 17;
    g = digits[1] * 17;
    b = digits[2] * 17;
  } else {
    r = digits[0] * 16 + digits[1];
    g = digits[2] * 16 + digits[3];
    b = digits[4] * 16 + digits[5];
  }
  return `${kEscape}38;2;${r};${g};${b}${kEscapeEnd}`;
}

function isStreamLike(stream) {
  if (stream === null || typeof stream !== 'object') return false;
  if (stream._readableState || stream._writableState) return true;
  if (typeof stream.on === 'function' && (typeof stream.write === 'function' || typeof stream.pipe === 'function')) {
    return true;
  }
  return typeof stream.getReader === 'function' || typeof stream.getWriter === 'function';
}

function shouldColorize(stream) {
  const process = getProcess();
  const force = process && process.env ? process.env.FORCE_COLOR : undefined;
  if (force !== undefined) {
    return force === '' || force === '1' || force === 'true' || force === '2' || force === '3';
  }
  return !!(stream?.isTTY && (typeof stream.getColorDepth === 'function' ? stream.getColorDepth() > 2 : true));
}

function styleText(format, text, options) {
  const validateStream = options?.validateStream ?? true;

  if (!validateStream && typeof format === 'string' && typeof text === 'string') {
    if (format === 'none') return text;
    const style = getStyleCache()[format];
    if (style !== undefined) {
      return style.openSeq + replaceCloseCode(text, style.closeSeq, style.openSeq, style.keepClose) + style.closeSeq;
    }
    if (format[0] === '#') {
      const openSeq = hexOpenSequence(format);
      if (openSeq !== undefined) {
        return openSeq + replaceCloseCode(text, kHexCloseSeq, openSeq, false) + kHexCloseSeq;
      }
    }
  }

  validateString(text, 'text');
  if (options !== undefined) validateObject(options, 'options');
  validateBoolean(validateStream, 'options.validateStream');

  let skipColorize;
  if (validateStream) {
    const stream = options?.stream ?? getProcess()?.stdout;
    if (!isStreamLike(stream)) {
      throw ERR_INVALID_ARG_TYPE('stream', ['ReadableStream', 'WritableStream', 'Stream'], stream);
    }
    skipColorize = !shouldColorize(stream);
  }

  const formatArray = Array.isArray(format) ? format : [format];
  const colors = inspect.colors;
  let openCodes = '';
  let closeCodes = '';
  let processedText = text;

  for (const key of formatArray) {
    if (key === 'none') continue;
    if (typeof key === 'string' && key[0] === '#') {
      const hexOpenSeq = hexOpenSequence(key);
      if (hexOpenSeq === undefined) {
        throw ERR_INVALID_ARG_VALUE('format', key, 'must be a valid hex color (#RGB or #RRGGBB)');
      }
      if (skipColorize) continue;
      openCodes += hexOpenSeq;
      closeCodes = kHexCloseSeq + closeCodes;
      processedText = replaceCloseCode(processedText, kHexCloseSeq, hexOpenSeq, false);
      continue;
    }
    const codes = colors[key];
    if (!codes) validateOneOf(key, 'format', Object.getOwnPropertyNames(inspect.colors));
    const { openSeq, closeSeq, keepClose } = codesToStyle(codes);
    openCodes += openSeq;
    closeCodes = closeSeq + closeCodes;
    processedText = replaceCloseCode(processedText, closeSeq, openSeq, keepClose);
  }

  if (skipColorize) return text;
  return `${openCodes}${processedText}${closeCodes}`;
}

// ---------------------------------------------------------------------------
// promisify / callbackify / inherits / deprecate
// ---------------------------------------------------------------------------

const kCustomPromisifiedSymbol = Symbol.for('nodejs.util.promisify.custom');
const kCustomPromisifyArgsSymbol = Symbol.for('nodejs.util.promisify.customArgs');

function nullPrototypeDescriptors(fn) {
  const descriptors = Object.getOwnPropertyDescriptors(fn);
  const values = Object.values(descriptors);
  for (let i = 0; i < values.length; i++) Object.setPrototypeOf(values[i], null);
  return descriptors;
}

function promisify(original) {
  validateFunction(original, 'original');

  if (original[kCustomPromisifiedSymbol]) {
    const fn = original[kCustomPromisifiedSymbol];
    validateFunction(fn, 'util.promisify.custom');
    return Object.defineProperty(fn, kCustomPromisifiedSymbol, {
      __proto__: null,
      value: fn, enumerable: false, writable: false, configurable: true,
    });
  }

  // Names for the values of a multi-value callback, e.g. ['bytesRead', 'buffer'].
  const argumentNames = original[kCustomPromisifyArgsSymbol];

  function fn(...args) {
    return new Promise((resolve, reject) => {
      args.push((err, ...values) => {
        if (err) return reject(err);
        if (argumentNames !== undefined && values.length > 1) {
          const obj = {};
          for (let i = 0; i < argumentNames.length; i++) obj[argumentNames[i]] = values[i];
          resolve(obj);
        } else {
          resolve(values[0]);
        }
      });
      if (types.isPromise(Reflect.apply(original, this, args))) {
        getProcess()?.emitWarning?.('Calling promisify on a function that returns a Promise is likely a mistake.',
          'DeprecationWarning', 'DEP0174');
      }
    });
  }

  Object.setPrototypeOf(fn, Object.getPrototypeOf(original));
  Object.defineProperty(fn, kCustomPromisifiedSymbol, {
    __proto__: null,
    value: fn, enumerable: false, writable: false, configurable: true,
  });
  return Object.defineProperties(fn, nullPrototypeDescriptors(original));
}

promisify.custom = kCustomPromisifiedSymbol;

function falsyValueRejection(reason) {
  const err = makeNodeError(Error, 'ERR_FALSY_VALUE_REJECTION', 'Promise was rejected with falsy value');
  err.reason = reason;
  return err;
}

function callbackifyOnRejected(reason, cb) {
  if (!reason) reason = falsyValueRejection(reason);
  return cb(reason);
}

function callbackify(original) {
  validateFunction(original, 'original');

  function callbackified(...args) {
    const maybeCb = args.pop();
    validateFunction(maybeCb, 'last argument');
    const cb = maybeCb.bind(this);
    const process = getProcess();
    Reflect.apply(original, this, args).then(
      (ret) => process.nextTick(cb, null, ret),
      (rej) => process.nextTick(callbackifyOnRejected, rej, cb));
  }

  const descriptors = Object.getOwnPropertyDescriptors(original);
  if (typeof descriptors.length.value === 'number') descriptors.length.value++;
  if (typeof descriptors.name.value === 'string') descriptors.name.value += 'Callbackified';
  const values = Object.values(descriptors);
  for (let i = 0; i < values.length; i++) Object.setPrototypeOf(values[i], null);
  Object.defineProperties(callbackified, descriptors);
  return callbackified;
}

function inherits(ctor, superCtor) {
  if (ctor === undefined || ctor === null) throw ERR_INVALID_ARG_TYPE('ctor', 'Function', ctor);
  if (superCtor === undefined || superCtor === null) {
    throw ERR_INVALID_ARG_TYPE('superCtor', 'Function', superCtor);
  }
  if (superCtor.prototype === undefined) {
    throw ERR_INVALID_ARG_TYPE('superCtor.prototype', 'Object', superCtor.prototype);
  }
  Object.defineProperty(ctor, 'super_', {
    __proto__: null,
    value: superCtor,
    writable: true,
    configurable: true,
  });
  Object.setPrototypeOf(ctor.prototype, superCtor.prototype);
}

// Deprecation codes that already warned (each warns once per process).
const codesWarned = new Set();

function internalDeprecate(fn, msg, code, modifyPrototype = true) {
  if (code !== undefined) validateString(code, 'code');
  let warned = false;

  function deprecated(...args) {
    const process = getProcess();
    if (!warned && process && !process.noDeprecation) {
      warned = true;
      if (code !== undefined) {
        if (!codesWarned.has(code)) {
          codesWarned.add(code);
          process.emitWarning(msg, 'DeprecationWarning', code, deprecated);
        }
      } else {
        process.emitWarning(msg, 'DeprecationWarning', deprecated);
      }
    }
    if (new.target) return Reflect.construct(fn, args, new.target);
    return Reflect.apply(fn, this, args);
  }

  if (modifyPrototype) {
    Object.setPrototypeOf(deprecated, fn);
    if (fn.prototype) deprecated.prototype = fn.prototype;
    Object.defineProperty(deprecated, 'length', {
      __proto__: null,
      ...Object.getOwnPropertyDescriptor(fn, 'length'),
    });
  }
  return deprecated;
}

function deprecate(fn, msg, code, { modifyPrototype } = {}) {
  return internalDeprecate(fn, msg, code, modifyPrototype);
}

// ---------------------------------------------------------------------------
// debuglog
// ---------------------------------------------------------------------------

let debugPatterns;
const debugImpls = { __proto__: null };

// `NODE_DEBUG` is a comma separated list of section names; `*` matches any
// run of characters. Matching is case-insensitive.
function globMatch(pattern, str) {
  let p = 0;
  let s = 0;
  let star = -1;
  let mark = 0;
  while (s < str.length) {
    if (p < pattern.length && pattern[p] === '*') {
      star = p++;
      mark = s;
    } else if (p < pattern.length && pattern[p] === str[s]) {
      p++;
      s++;
    } else if (star !== -1) {
      p = star + 1;
      s = ++mark;
    } else {
      return false;
    }
  }
  while (p < pattern.length && pattern[p] === '*') p++;
  return p === pattern.length;
}

function testEnabled(set) {
  if (debugPatterns === undefined) {
    const process = getProcess();
    const env = process && process.env ? process.env.NODE_DEBUG : undefined;
    debugPatterns = env ? String(env).toUpperCase().split(',') : [];
  }
  for (let i = 0; i < debugPatterns.length; i++) {
    if (globMatch(debugPatterns[i], set)) return true;
  }
  return false;
}

const noop = () => {};

function debuglogImpl(enabled, set) {
  if (debugImpls[set] === undefined) {
    if (enabled) {
      const process = getProcess();
      const pid = process ? process.pid : 0;
      if (set === 'HTTP' || set === 'HTTP2') {
        process?.emitWarning?.('Setting the NODE_DEBUG environment variable ' +
          `to '${set.toLowerCase()}' can expose sensitive ` +
          'data (such as passwords, tokens and authentication headers) ' +
          'in the resulting log.');
      }
      debugImpls[set] = function debug(...args) {
        const stderr = getProcess()?.stderr;
        const colors = shouldColorize(stderr);
        const msg = formatWithOptions({ colors }, ...args);
        const coloredPID = inspect(pid, { colors });
        if (stderr && typeof stderr.write === 'function') {
          stderr.write(format('%s %s: %s\n', set, coloredPID, msg));
        }
      };
    } else {
      debugImpls[set] = noop;
    }
  }
  return debugImpls[set];
}

function debuglog(set, cb) {
  let enabled;
  function init() {
    set = set.toUpperCase();
    enabled = testEnabled(set);
  }
  let debug = (...args) => {
    init();
    debug = debuglogImpl(enabled, set);
    if (typeof cb === 'function') {
      Object.defineProperty(debug, 'enabled', {
        __proto__: null,
        get() {
          return enabled;
        },
        configurable: true,
        enumerable: true,
      });
      cb(debug);
    }
    Reflect.apply(debug, undefined, args);
  };
  let test = () => {
    init();
    test = () => enabled;
    return enabled;
  };
  const logger = (...args) => Reflect.apply(debug, undefined, args);
  Object.defineProperty(logger, 'enabled', {
    __proto__: null,
    get() {
      return test();
    },
    configurable: true,
    enumerable: true,
  });
  return logger;
}

// ---------------------------------------------------------------------------
// isDeepStrictEqual (lib/internal/util/comparisons.js, strict mode)
// ---------------------------------------------------------------------------

const kNoIterator = 0;
const kIsArray = 1;
const kIsSet = 2;
const kIsMap = 3;

let wellKnownConstructors;
function getWellKnownConstructors() {
  if (wellKnownConstructors === undefined) {
    wellKnownConstructors = new Set([
      Array, ArrayBuffer, BigInt, BigInt64Array, BigUint64Array, Boolean,
      DataView, Date, Error, Float32Array, Float64Array, Function, Int16Array,
      Int32Array, Int8Array, Map, Number, Object, Promise, RegExp, Set, String,
      Symbol, Uint16Array, Uint32Array, Uint8Array, Uint8ClampedArray, WeakMap,
      WeakSet,
    ]);
    if (typeof globalThis.Float16Array === 'function') wellKnownConstructors.add(globalThis.Float16Array);
    if (typeof globalThis.Buffer === 'function') wellKnownConstructors.add(globalThis.Buffer);
  }
  return wellKnownConstructors;
}

function bytesOf(view) {
  return new Uint8Array(view.buffer, view.byteOffset, view.byteLength);
}

function equalBytes(a, b) {
  const len = a.length;
  if (len !== b.length) return false;
  for (let i = 0; i < len; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

function isEqualBoxedPrimitive(val1, val2, t1) {
  if (t1 !== typeOf(val2)) return false;
  switch (t1) {
    case 29: return Object.is(Number.prototype.valueOf.call(val1), Number.prototype.valueOf.call(val2));
    case 30: return String.prototype.valueOf.call(val1) === String.prototype.valueOf.call(val2);
    case 28: return Boolean.prototype.valueOf.call(val1) === Boolean.prototype.valueOf.call(val2);
    case 32: return BigInt.prototype.valueOf.call(val1) === BigInt.prototype.valueOf.call(val2);
    case 31: return Symbol.prototype.valueOf.call(val1) === Symbol.prototype.valueOf.call(val2);
    default: return false;
  }
}

function isURLLike(self) {
  return Boolean(self?.href && self.protocol && self.auth === undefined && self.path === undefined);
}

function isEnumerableOrIdentical(val1, val2, prop, memos) {
  return hasEnumerable(val2, prop) || innerDeepEqual(val1[prop], val2[prop], memos);
}

function innerDeepEqual(val1, val2, memos) {
  if (val1 === val2) return val1 !== 0 || Object.is(val1, val2);
  if (typeof val1 === 'number') {
    // eslint-disable-next-line no-self-compare
    return val1 !== val1 && val2 !== val2;
  }
  if (typeof val2 !== 'object' || typeof val1 !== 'object' || val1 === null || val2 === null) return false;
  return objectComparisonStart(val1, val2, memos);
}

function hasUnequalTag(val1, val2) {
  return val1[Symbol.toStringTag] !== val2[Symbol.toStringTag];
}

function slowHasUnequalTag(val1Tag, val1, val2) {
  if (val1[Symbol.toStringTag] !== undefined && val2[Symbol.toStringTag] !== undefined) {
    return val1[Symbol.toStringTag] !== val2[Symbol.toStringTag];
  }
  return val1Tag !== objectToString(val2);
}

function objectComparisonStart(val1, val2, memos) {
  if (!deepEqualSkipPrototype) {
    if (getWellKnownConstructors().has(val1.constructor) ||
        (val1.constructor !== undefined && !hasOwn(val1, 'constructor'))) {
      if (val1.constructor !== val2.constructor) return false;
    } else if (Object.getPrototypeOf(val1) !== Object.getPrototypeOf(val2)) {
      return false;
    }
  }

  if (Array.isArray(val1)) {
    if (!Array.isArray(val2) || val1.length !== val2.length || hasUnequalTag(val1, val2)) return false;
    const keys2 = getOwnNonIndexProperties(val2, false);
    if (keys2.length !== getOwnNonIndexProperties(val1, false).length) return false;
    return keyCheck(val1, val2, memos, kIsArray, keys2);
  }

  let val1Tag;
  if (val1[Symbol.toStringTag] === undefined && (val1Tag = objectToString(val1)) === '[object Object]') {
    if (slowHasUnequalTag(val1Tag, val1, val2)) return false;
    return keyCheck(val1, val2, memos, kNoIterator);
  }
  const t1 = typeOf(val1);
  const t2 = typeOf(val2);
  if (t1 === 20) {
    if (t2 !== 20 || setSize(val1) !== setSize(val2) || hasUnequalTag(val1, val2)) return false;
    return keyCheck(val1, val2, memos, kIsSet);
  } else if (t1 === 19) {
    if (t2 !== 19 || mapSize(val1) !== mapSize(val2) || hasUnequalTag(val1, val2)) return false;
    return keyCheck(val1, val2, memos, kIsMap);
  } else if (t1 >= 3 && t1 <= 15) {
    if (t1 !== t2 || !equalBytes(bytesOf(val1), bytesOf(val2))) return false;
    const keys2 = getOwnNonIndexProperties(val2, false);
    if (keys2.length !== getOwnNonIndexProperties(val1, false).length) return false;
    return keyCheck(val1, val2, memos, kNoIterator, keys2);
  } else if (t1 === 16) {
    if (t2 !== 16 || hasUnequalTag(val1, val2)) return false;
    const time1 = Date.prototype.getTime.call(val1);
    const time2 = Date.prototype.getTime.call(val2);
    // eslint-disable-next-line no-self-compare
    if (time1 !== time2 && (time1 === time1 || time2 === time2)) return false;
  } else if (t1 === 17) {
    if (t2 !== 17 || val1.source !== val2.source || val1.flags !== val2.flags ||
        val1.lastIndex !== val2.lastIndex || hasUnequalTag(val1, val2)) {
      return false;
    }
  } else if (t1 === 1 || t1 === 2) {
    if ((t2 !== 1 && t2 !== 2) || hasUnequalTag(val1, val2)) return false;
    if (!equalBytes(new Uint8Array(val1), new Uint8Array(val2))) return false;
  } else if (slowHasUnequalTag(val1Tag ?? objectToString(val1), val1, val2) ||
             Array.isArray(val2) ||
             (t2 >= 1 && t2 <= 20 && t2 !== 18)) {
    return false;
  } else if (t1 === 24 || val1 instanceof Error) {
    if (!(t2 === 24 || val2 instanceof Error) ||
        !isEnumerableOrIdentical(val1, val2, 'message', memos) ||
        !isEnumerableOrIdentical(val1, val2, 'name', memos) ||
        !isEnumerableOrIdentical(val1, val2, 'cause', memos) ||
        !isEnumerableOrIdentical(val1, val2, 'errors', memos)) {
      return false;
    }
    if (hasOwn(val2, 'cause') !== hasOwn(val1, 'cause')) return false;
  } else if (t1 >= 28 && t1 <= 32) {
    if (!isEqualBoxedPrimitive(val1, val2, t1)) return false;
  } else if (isURLLike(val1)) {
    if (!isURLLike(val2) || val1.href !== val2.href) return false;
  } else if ((t2 >= 28 && t2 <= 32) || t2 === 24 || val2 instanceof Error ||
             t1 === 21 || t1 === 22 || t1 === 18) {
    return false;
  }

  return keyCheck(val1, val2, memos, kNoIterator);
}

function keyCheck(val1, val2, memos, iterationType, keys2) {
  const isArrayLikeObject = keys2 !== undefined;
  if (keys2 === undefined) keys2 = Object.keys(val2);
  let keys1;
  if (!isArrayLikeObject) {
    if (keys2.length !== (keys1 = Object.keys(val1)).length) return false;
    for (const key of Object.getOwnPropertySymbols(val1)) {
      if (hasEnumerable(val1, key)) keys1.push(key);
    }
    for (const key of Object.getOwnPropertySymbols(val2)) {
      if (hasEnumerable(val2, key)) keys2.push(key);
    }
    if (keys1.length !== keys2.length) return false;
  }
  if (keys2.length === 0 &&
      (iterationType === kNoIterator ||
       (iterationType === kIsArray && val2.length === 0) ||
       val2.size === 0)) {
    return true;
  }
  return handleCycles(val1, val2, keys1, keys2, memos, iterationType);
}

// The first pair is remembered without allocating; a Set is only created
// once nesting goes two object pairs deep.
function handleCycles(val1, val2, keys1, keys2, memos, iterationType) {
  if (memos === undefined) {
    memos = { set: undefined, a: val1, b: val2, c: undefined, d: undefined, deep: false };
    return objEquiv(val1, val2, keys1, keys2, memos, iterationType);
  }
  if (memos.set === undefined) {
    if (memos.deep === false) {
      if (memos.a === val1) return memos.b === val2;
      if (memos.b === val2) return false;
      memos.c = val1;
      memos.d = val2;
      memos.deep = true;
      const result = objEquiv(val1, val2, keys1, keys2, memos, iterationType);
      memos.deep = false;
      if (memos.set !== undefined) {
        memos.set.delete(memos.c);
        memos.set.delete(memos.d);
      }
      return result;
    }
    memos.set = new Set();
    memos.set.add(memos.a);
    memos.set.add(memos.b);
    memos.set.add(memos.c);
    memos.set.add(memos.d);
  }
  const { set } = memos;
  const originalSize = set.size;
  set.add(val1);
  set.add(val2);
  if (originalSize !== set.size - 2) return originalSize === set.size;
  const areEq = objEquiv(val1, val2, keys1, keys2, memos, iterationType);
  set.delete(val1);
  set.delete(val2);
  return areEq;
}

function arrayHasEqualElement(array, val1, memo, start, end) {
  for (let i = end - 1; i >= start; i--) {
    if (objectComparisonStart(val1, array[i], memo)) {
      array[i] = array[end];
      return true;
    }
  }
  return false;
}

function setObjectEquiv(array, a, b, memo) {
  let direction = 1;
  let start = 0;
  let end = array.length - 1;
  const extraChecks = array.length !== a.size;
  for (const val1 of a) {
    if (typeof val1 !== 'object' || val1 === null) {
      if (b.has(val1)) continue;
      return false;
    } else if (extraChecks && b.has(val1)) {
      continue;
    }
    let innerStart = start;
    if (direction === 1) {
      if (objectComparisonStart(val1, array[start], memo)) {
        start += 1;
        continue;
      }
      if (start === end) return false;
      direction = -1;
      innerStart += 1;
    }
    if (!objectComparisonStart(val1, array[end], memo)) {
      direction = 1;
      if (!arrayHasEqualElement(array, val1, memo, innerStart, end)) return false;
    }
    end -= 1;
  }
  return true;
}

function compareSmallSets(a, b, val, iteratorB, memo) {
  const iteratorA = a.values();
  const firstA = iteratorA.next().value;
  if (innerDeepEqual(firstA, val, memo)) {
    if (b.size === 1) return true;
    const secondA = iteratorA.next().value;
    return b.has(secondA) || innerDeepEqual(secondA, iteratorB.next().value, memo);
  }
  return a.size !== 1 && innerDeepEqual(iteratorA.next().value, val, memo) && (
    b.size === 1 || b.has(firstA) || innerDeepEqual(firstA, iteratorB.next().value, memo));
}

function setEquiv(a, b, memo) {
  let array;
  const iteratorB = b.values();
  for (const val of iteratorB) {
    if (!a.has(val)) {
      if (typeof val !== 'object' || val === null) return false;
      if (array === undefined) {
        if (a.size < 3) return compareSmallSets(a, b, val, iteratorB, memo);
        array = [];
      }
      array.push(val);
    }
  }
  if (array === undefined) return true;
  return setObjectEquiv(array, a, b, memo);
}

function arrayHasEqualMapElement(array, key1, item1, b, memo, start, end) {
  for (let i = end - 1; i >= start; i--) {
    const key2 = array[i];
    if (objectComparisonStart(key1, key2, memo) && innerDeepEqual(item1, b.get(key2), memo)) {
      array[i] = array[end];
      return true;
    }
  }
  return false;
}

function mapObjectEquiv(array, a, b, memo) {
  let direction = 1;
  let start = 0;
  let end = array.length - 1;
  for (const { 0: key1, 1: item1 } of a) {
    if (typeof key1 !== 'object' || key1 === null) {
      if (b.has(key1)) continue;
      return false;
    }
    let innerStart = start;
    if (direction === 1) {
      const key2 = array[start];
      if (objectComparisonStart(key1, key2, memo) && innerDeepEqual(item1, b.get(key2), memo)) {
        start += 1;
        continue;
      }
      if (start === end) return false;
      direction = -1;
      innerStart += 1;
    }
    const key2 = array[end];
    if (!objectComparisonStart(key1, key2, memo) || !innerDeepEqual(item1, b.get(key2), memo)) {
      direction = 1;
      if (!arrayHasEqualMapElement(array, key1, item1, b, memo, innerStart, end)) return false;
    }
    end -= 1;
  }
  return true;
}

function mapEquiv(a, b, memo) {
  let array;
  for (const { 0: key2, 1: item2 } of b) {
    if (typeof key2 === 'object' && key2 !== null) {
      if (array === undefined) {
        if (a.size === 1) {
          const { 0: key1, 1: item1 } = a.entries().next().value;
          return innerDeepEqual(key1, key2, memo) && innerDeepEqual(item1, item2, memo);
        }
        array = [];
      }
      array.push(key2);
    } else {
      const item1 = a.get(key2);
      if ((item1 === undefined && !a.has(key2)) || !innerDeepEqual(item1, item2, memo)) return false;
    }
  }
  if (array === undefined) return true;
  return mapObjectEquiv(array, a, b, memo);
}

function sparseArrayEquiv(a, b, memos, i) {
  const keysA = Object.keys(a);
  const keysB = Object.keys(b);
  if (keysA.length !== keysB.length) return false;
  for (; i < keysB.length; i++) {
    const key = keysB[i];
    if ((a[key] === undefined && !hasOwn(a, key)) || !innerDeepEqual(a[key], b[key], memos)) return false;
  }
  return true;
}

function objEquiv(a, b, keys1, keys2, memos, iterationType) {
  if (keys2.length > 0) {
    let i = 0;
    if (keys1 !== undefined) {
      for (; i < keys2.length; i++) {
        const key = keys2[i];
        if (keys1[i] !== key) break;
        if (!innerDeepEqual(a[key], b[key], memos)) return false;
      }
    }
    for (; i < keys2.length; i++) {
      const key = keys2[i];
      const descriptor = Object.getOwnPropertyDescriptor(a, key);
      if (descriptor === undefined || descriptor.enumerable !== true) return false;
      const value = descriptor.writable !== undefined ? descriptor.value : a[key];
      if (!innerDeepEqual(value, b[key], memos)) return false;
    }
  }
  if (iterationType === kIsArray) {
    for (let i = 0; i < a.length; i++) {
      if (b[i] === undefined) {
        if (!hasOwn(b, i)) return sparseArrayEquiv(a, b, memos, i);
        if (a[i] !== undefined || !hasOwn(a, i)) return false;
      } else if (a[i] === undefined || !innerDeepEqual(a[i], b[i], memos)) {
        return false;
      }
    }
  } else if (iterationType === kIsSet) {
    if (!setEquiv(a, b, memos)) return false;
  } else if (iterationType === kIsMap) {
    if (!mapEquiv(a, b, memos)) return false;
  }
  return true;
}

let deepEqualSkipPrototype = false;

function isDeepStrictEqual(val1, val2, skipPrototype) {
  const saved = deepEqualSkipPrototype;
  deepEqualSkipPrototype = skipPrototype === true;
  try {
    return innerDeepEqual(val1, val2, undefined);
  } finally {
    deepEqualSkipPrototype = saved;
  }
}

// ---------------------------------------------------------------------------
// parseArgs (lib/internal/util/parse_args)
// ---------------------------------------------------------------------------

function objectGetOwn(obj, prop) {
  if (hasOwn(obj, prop)) return obj[prop];
  return undefined;
}

function optionsGetOwn(options, longOption, prop) {
  if (hasOwn(options, longOption)) return objectGetOwn(options[longOption], prop);
  return undefined;
}

const isOptionValue = (value) => value != null;
const isOptionLikeValue = (value) => value != null && value.length > 1 && value[0] === '-';
const isLoneShortOption = (arg) => arg.length === 2 && arg[0] === '-' && arg[1] !== '-';
const isLoneLongOption = (arg) => arg.length > 2 && arg.startsWith('--') && !arg.includes('=', 3);
const isLongOptionAndValue = (arg) => arg.length > 2 && arg.startsWith('--') && arg.includes('=', 3);

function findLongOptionForShort(shortOption, options) {
  validateObject(options, 'options');
  const entries = Object.entries(options);
  for (let i = 0; i < entries.length; i++) {
    if (objectGetOwn(entries[i][1], 'short') === shortOption) return entries[i][0];
  }
  return shortOption;
}

function isShortOptionGroup(arg, options) {
  if (arg.length <= 2 || arg[0] !== '-' || arg[1] === '-') return false;
  const longOption = findLongOptionForShort(arg[1], options);
  return optionsGetOwn(options, longOption, 'type') !== 'string';
}

function isShortOptionAndValue(arg, options) {
  validateObject(options, 'options');
  if (arg.length <= 2 || arg[0] !== '-' || arg[1] === '-') return false;
  const longOption = findLongOptionForShort(arg[1], options);
  return optionsGetOwn(options, longOption, 'type') === 'string';
}

function parseArgsError(code, message) {
  return makeNodeError(TypeError, code, message);
}

function checkOptionLikeValue(token) {
  if (!token.inlineValue && isOptionLikeValue(token.value)) {
    const example = token.rawName.startsWith('--') ?
      `'${token.rawName}=-XYZ'` :
      `'--${token.name}=-XYZ' or '${token.rawName}-XYZ'`;
    const errorMessage = `Option '${token.rawName}' argument is ambiguous.
Did you forget to specify the option argument for '${token.rawName}'?
To specify an option argument starting with a dash use ${example}.`;
    throw parseArgsError('ERR_PARSE_ARGS_INVALID_OPTION_VALUE', errorMessage);
  }
}

function unknownOptionError(option, allowPositionals) {
  const suggestDashDash = allowPositionals ? '. To specify a positional ' +
    "argument starting with a '-', place it at the end of the command after " +
    `'--', as in '-- ${JSON.stringify(option)}` : '';
  return parseArgsError('ERR_PARSE_ARGS_UNKNOWN_OPTION', `Unknown option '${option}'${suggestDashDash}`);
}

function checkOptionUsage(config, token) {
  let tokenName = token.name;
  if (!hasOwn(config.options, tokenName)) {
    if (config.allowNegative && tokenName.startsWith('no-')) {
      tokenName = tokenName.slice(3);
      if (!hasOwn(config.options, tokenName) || optionsGetOwn(config.options, tokenName, 'type') !== 'boolean') {
        throw unknownOptionError(token.rawName, config.allowPositionals);
      }
    } else {
      throw unknownOptionError(token.rawName, config.allowPositionals);
    }
  }
  const short = optionsGetOwn(config.options, tokenName, 'short');
  const shortAndLong = `${short ? `-${short}, ` : ''}--${tokenName}`;
  const type = optionsGetOwn(config.options, tokenName, 'type');
  if (type === 'string' && typeof token.value !== 'string') {
    throw parseArgsError('ERR_PARSE_ARGS_INVALID_OPTION_VALUE', `Option '${shortAndLong} <value>' argument missing`);
  }
  if (type === 'boolean' && token.value != null) {
    throw parseArgsError('ERR_PARSE_ARGS_INVALID_OPTION_VALUE', `Option '${shortAndLong}' does not take an argument`);
  }
}

function storeOption(token, options, values, allowNegative) {
  let longOption = token.name;
  let optionValue = token.value;
  if (longOption === '__proto__') return;
  if (allowNegative && longOption.startsWith('no-') && optionValue === undefined) {
    longOption = longOption.slice(3);
    token.name = longOption;
    optionValue = false;
  }
  const newValue = optionValue ?? true;
  if (optionsGetOwn(options, longOption, 'multiple')) {
    if (values[longOption]) values[longOption].push(newValue);
    else values[longOption] = [newValue];
  } else {
    values[longOption] = newValue;
  }
}

function argsToTokens(args, options) {
  const tokens = [];
  let index = -1;
  let groupCount = 0;
  const remainingArgs = args.slice();
  while (remainingArgs.length > 0) {
    const arg = remainingArgs.shift();
    const nextArg = remainingArgs[0];
    if (groupCount > 0) groupCount--;
    else index++;

    if (arg === '--') {
      tokens.push({ kind: 'option-terminator', index });
      for (let i = 0; i < remainingArgs.length; i++) {
        tokens.push({ kind: 'positional', index: ++index, value: remainingArgs[i] });
      }
      break;
    }

    if (isLoneShortOption(arg)) {
      const shortOption = arg[1];
      const longOption = findLongOptionForShort(shortOption, options);
      let value;
      let inlineValue;
      if (optionsGetOwn(options, longOption, 'type') === 'string' && isOptionValue(nextArg)) {
        value = remainingArgs.shift();
        inlineValue = false;
      }
      tokens.push({ kind: 'option', name: longOption, rawName: arg, index, value, inlineValue });
      if (value != null) ++index;
      continue;
    }

    if (isShortOptionGroup(arg, options)) {
      const expanded = [];
      for (let i = 1; i < arg.length; i++) {
        const shortOption = arg[i];
        const longOption = findLongOptionForShort(shortOption, options);
        if (optionsGetOwn(options, longOption, 'type') !== 'string' || i === arg.length - 1) {
          expanded.push(`-${shortOption}`);
        } else {
          expanded.push(`-${arg.slice(i)}`);
          break;
        }
      }
      remainingArgs.unshift(...expanded);
      groupCount = expanded.length;
      continue;
    }

    if (isShortOptionAndValue(arg, options)) {
      const shortOption = arg[1];
      const longOption = findLongOptionForShort(shortOption, options);
      tokens.push({ kind: 'option', name: longOption, rawName: `-${shortOption}`,
                    index, value: arg.slice(2), inlineValue: true });
      continue;
    }

    if (isLoneLongOption(arg)) {
      const longOption = arg.slice(2);
      let value;
      let inlineValue;
      if (optionsGetOwn(options, longOption, 'type') === 'string' && isOptionValue(nextArg)) {
        value = remainingArgs.shift();
        inlineValue = false;
      }
      tokens.push({ kind: 'option', name: longOption, rawName: arg, index, value, inlineValue });
      if (value != null) ++index;
      continue;
    }

    if (isLongOptionAndValue(arg)) {
      const equalIndex = arg.indexOf('=');
      const longOption = arg.slice(2, equalIndex);
      tokens.push({ kind: 'option', name: longOption, rawName: `--${longOption}`,
                    index, value: arg.slice(equalIndex + 1), inlineValue: true });
      continue;
    }

    tokens.push({ kind: 'positional', index, value: arg });
  }
  return tokens;
}

function validateStringArray(value, name) {
  validateArray(value, name);
  for (let i = 0; i < value.length; ++i) validateString(value[i], `${name}[${i}]`);
}

function validateBooleanArray(value, name) {
  validateArray(value, name);
  for (let i = 0; i < value.length; ++i) validateBoolean(value[i], `${name}[${i}]`);
}

const kEmptyObject = Object.freeze({ __proto__: null });

function getMainArgs() {
  const process = getProcess();
  const argv = process && Array.isArray(process.argv) ? process.argv : [];
  return argv.slice(2);
}

function parseArgs(config = kEmptyObject) {
  const args = objectGetOwn(config, 'args') ?? getMainArgs();
  const strict = objectGetOwn(config, 'strict') ?? true;
  const allowPositionals = objectGetOwn(config, 'allowPositionals') ?? !strict;
  const returnTokens = objectGetOwn(config, 'tokens') ?? false;
  const allowNegative = objectGetOwn(config, 'allowNegative') ?? false;
  const options = objectGetOwn(config, 'options') ?? { __proto__: null };
  const parseConfig = { args, strict, options, allowPositionals, allowNegative };

  validateArray(args, 'args');
  validateBoolean(strict, 'strict');
  validateBoolean(allowPositionals, 'allowPositionals');
  validateBoolean(returnTokens, 'tokens');
  validateBoolean(allowNegative, 'allowNegative');
  validateObject(options, 'options');
  for (const { 0: longOption, 1: optionConfig } of Object.entries(options)) {
    validateObject(optionConfig, `options.${longOption}`);
    const optionType = objectGetOwn(optionConfig, 'type');
    if (optionType !== 'string' && optionType !== 'boolean') {
      throw ERR_INVALID_ARG_TYPE(`options.${longOption}.type`, "('string|boolean')", optionType);
    }
    if (hasOwn(optionConfig, 'short')) {
      const shortOption = optionConfig.short;
      validateString(shortOption, `options.${longOption}.short`);
      if (shortOption.length !== 1) {
        throw ERR_INVALID_ARG_VALUE(`options.${longOption}.short`, shortOption, 'must be a single character');
      }
    }
    const multipleOption = objectGetOwn(optionConfig, 'multiple');
    if (hasOwn(optionConfig, 'multiple')) validateBoolean(multipleOption, `options.${longOption}.multiple`);
    const defaultValue = objectGetOwn(optionConfig, 'default');
    if (defaultValue !== undefined) {
      const name = `options.${longOption}.default`;
      if (optionType === 'string') {
        if (multipleOption) validateStringArray(defaultValue, name);
        else validateString(defaultValue, name);
      } else if (multipleOption) {
        validateBooleanArray(defaultValue, name);
      } else {
        validateBoolean(defaultValue, name);
      }
    }
  }

  const tokens = argsToTokens(args, options);
  const result = { values: { __proto__: null }, positionals: [] };
  if (returnTokens) result.tokens = tokens;
  for (const token of tokens) {
    if (token.kind === 'option') {
      if (strict) {
        checkOptionUsage(parseConfig, token);
        checkOptionLikeValue(token);
      }
      storeOption(token, options, result.values, parseConfig.allowNegative);
    } else if (token.kind === 'positional') {
      if (!allowPositionals) {
        throw parseArgsError('ERR_PARSE_ARGS_UNEXPECTED_POSITIONAL',
          `Unexpected argument '${token.value}'. This command does not take positional arguments`);
      }
      result.positionals.push(token.value);
    }
  }

  for (const { 0: longOption, 1: optionConfig } of Object.entries(options)) {
    if (objectGetOwn(optionConfig, 'default') !== undefined && result.values[longOption] === undefined &&
        longOption !== '__proto__') {
      result.values[longOption] = objectGetOwn(optionConfig, 'default');
    }
  }
  return result;
}

// ---------------------------------------------------------------------------
// System errors (libuv errno table on Linux)
// ---------------------------------------------------------------------------

const kErrnoTable =
  '7 E2BIG argument list too long|13 EACCES permission denied|98 EADDRINUSE address already in use|' +
  '99 EADDRNOTAVAIL address not available|97 EAFNOSUPPORT address family not supported|' +
  '11 EAGAIN resource temporarily unavailable|3000 EAI_ADDRFAMILY address family not supported|' +
  '3001 EAI_AGAIN temporary failure|3002 EAI_BADFLAGS bad ai_flags value|' +
  '3013 EAI_BADHINTS invalid value for hints|3003 EAI_CANCELED request canceled|' +
  '3004 EAI_FAIL permanent failure|3005 EAI_FAMILY ai_family not supported|3006 EAI_MEMORY out of memory|' +
  '3007 EAI_NODATA no address|3008 EAI_NONAME unknown node or service|' +
  '3009 EAI_OVERFLOW argument buffer overflow|3014 EAI_PROTOCOL resolved protocol is unknown|' +
  '3010 EAI_SERVICE service not available for socket type|3011 EAI_SOCKTYPE socket type not supported|' +
  '114 EALREADY connection already in progress|9 EBADF bad file descriptor|16 EBUSY resource busy or locked|' +
  '125 ECANCELED operation canceled|4080 ECHARSET invalid Unicode character|' +
  '103 ECONNABORTED software caused connection abort|111 ECONNREFUSED connection refused|' +
  '104 ECONNRESET connection reset by peer|89 EDESTADDRREQ destination address required|' +
  '17 EEXIST file already exists|14 EFAULT bad address in system call argument|27 EFBIG file too large|' +
  '113 EHOSTUNREACH host is unreachable|4 EINTR interrupted system call|22 EINVAL invalid argument|' +
  '5 EIO i/o error|106 EISCONN socket is already connected|21 EISDIR illegal operation on a directory|' +
  '40 ELOOP too many symbolic links encountered|24 EMFILE too many open files|90 EMSGSIZE message too long|' +
  '36 ENAMETOOLONG name too long|100 ENETDOWN network is down|101 ENETUNREACH network is unreachable|' +
  '23 ENFILE file table overflow|105 ENOBUFS no buffer space available|19 ENODEV no such device|' +
  '2 ENOENT no such file or directory|12 ENOMEM not enough memory|64 ENONET machine is not on the network|' +
  '92 ENOPROTOOPT protocol not available|28 ENOSPC no space left on device|38 ENOSYS function not implemented|' +
  '107 ENOTCONN socket is not connected|20 ENOTDIR not a directory|39 ENOTEMPTY directory not empty|' +
  '88 ENOTSOCK socket operation on non-socket|95 ENOTSUP operation not supported on socket|' +
  '75 EOVERFLOW value too large for defined data type|1 EPERM operation not permitted|32 EPIPE broken pipe|' +
  '71 EPROTO protocol error|93 EPROTONOSUPPORT protocol not supported|' +
  '91 EPROTOTYPE protocol wrong type for socket|34 ERANGE result too large|30 EROFS read-only file system|' +
  '108 ESHUTDOWN cannot send after transport endpoint shutdown|29 ESPIPE invalid seek|3 ESRCH no such process|' +
  '110 ETIMEDOUT connection timed out|26 ETXTBSY text file is busy|18 EXDEV cross-device link not permitted|' +
  '4094 UNKNOWN unknown error|4095 EOF end of file|6 ENXIO no such device or address|31 EMLINK too many links|' +
  '112 EHOSTDOWN host is down|121 EREMOTEIO remote I/O error|25 ENOTTY inappropriate ioctl for device|' +
  '134 EFTYPE inappropriate file type or format|84 EILSEQ illegal byte sequence|' +
  '94 ESOCKTNOSUPPORT socket type not supported|61 ENODATA no data available|' +
  '49 EUNATCH protocol driver not attached|8 ENOEXEC exec format error';

let errnoMap;
function getErrnoMap() {
  if (errnoMap === undefined) {
    errnoMap = new Map();
    for (const entry of kErrnoTable.split('|')) {
      const first = entry.indexOf(' ');
      const second = entry.indexOf(' ', first + 1);
      errnoMap.set(-Number(entry.slice(0, first)), [entry.slice(first + 1, second), entry.slice(second + 1)]);
    }
  }
  return errnoMap;
}

function getSystemErrorMap() {
  return new Map(getErrnoMap());
}

function validateErrno(err) {
  validateNumber(err, 'err');
  if (err >= 0 || !Number.isSafeInteger(err)) throw ERR_OUT_OF_RANGE('err', 'a negative integer', err);
}

function getSystemErrorName(err) {
  validateErrno(err);
  const entry = getErrnoMap().get(err);
  return entry === undefined ? `Unknown system error ${err}` : entry[0];
}

function getSystemErrorMessage(err) {
  validateErrno(err);
  const entry = getErrnoMap().get(err);
  return entry === undefined ? `Unknown system error ${err}` : entry[1];
}

// ---------------------------------------------------------------------------
// Miscellaneous
// ---------------------------------------------------------------------------

function toUSVString(input) {
  const str = `${input}`;
  if (typeof String.prototype.toWellFormed === 'function') return str.toWellFormed();
  let result = '';
  let last = 0;
  for (let i = 0; i < str.length; i++) {
    const c = str.charCodeAt(i);
    if (c < 0xd800 || c > 0xdfff) continue;
    if (c <= 0xdbff && i + 1 < str.length) {
      const next = str.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        i++;
        continue;
      }
    }
    result += `${str.slice(last, i)}�`;
    last = i + 1;
  }
  return last === 0 ? str : result + str.slice(last);
}

function aborted(signal, resource) {
  if (signal === undefined || signal === null || typeof signal !== 'object' || !('aborted' in signal)) {
    return Promise.reject(ERR_INVALID_ARG_TYPE('signal', 'AbortSignal', signal));
  }
  try {
    validateObject(resource, 'resource', true, true);
  } catch (err) {
    return Promise.reject(err);
  }
  if (signal.aborted) return Promise.resolve();
  return new Promise((resolve) => {
    signal.addEventListener('abort', () => resolve(), { once: true });
  });
}

function markPromiseAsHandled(promise) {
  if (!types.isPromise(promise)) throw ERR_INVALID_ARG_TYPE('promise', 'Promise', promise);
  Promise.prototype.then.call(promise, undefined, noop);
}

function _extendImpl(target, source) {
  if (source === null || typeof source !== 'object') return target;
  const keys = Object.keys(source);
  let i = keys.length;
  while (i--) target[keys[i]] = source[keys[i]];
  return target;
}

const _extend = internalDeprecate(_extendImpl,
  'The `util._extend` API is deprecated. Please use Object.assign() instead.', 'DEP0060');

// Legacy type checks (removed from Node 23+, still imported by old packages).
const isArray = internalDeprecate(Array.isArray,
  'The `util.isArray` API is deprecated. Please use `Array.isArray()` instead.', 'DEP0044');
const isBoolean = (arg) => typeof arg === 'boolean';
const isBuffer = (arg) => {
  const Buffer = globalThis.Buffer;
  return typeof Buffer === 'function' && typeof Buffer.isBuffer === 'function' ? Buffer.isBuffer(arg) : false;
};
const isDate = (arg) => types.isDate(arg);
const isError = (arg) => types.isNativeError(arg) || objectToString(arg) === '[object Error]' || arg instanceof Error;
const isFunction = (arg) => typeof arg === 'function';
const isNull = (arg) => arg === null;
const isNullOrUndefined = (arg) => arg === null || arg === undefined;
const isNumber = (arg) => typeof arg === 'number';
const isObject = (arg) => arg !== null && typeof arg === 'object';
const isPrimitive = (arg) => arg === null || (typeof arg !== 'object' && typeof arg !== 'function');
const isRegExp = (arg) => types.isRegExp(arg);
const isString = (arg) => typeof arg === 'string';
const isSymbol = (arg) => typeof arg === 'symbol';
const isUndefined = (arg) => arg === undefined;

const TextEncoder = globalThis.TextEncoder;
const TextDecoder = globalThis.TextDecoder;

// ---------------------------------------------------------------------------
// WHATWG MIMEType & MIMEParams (zero RegExp).

function isHttpTokenCode(c) {
  if ((c >= 0x30 && c <= 0x39) || (c >= 0x41 && c <= 0x5a) || (c >= 0x61 && c <= 0x7a)) return true;
  switch (c) {
    case 0x21: case 0x23: case 0x24: case 0x25: case 0x26: case 0x27: case 0x2a:
    case 0x2b: case 0x2d: case 0x2e: case 0x5e: case 0x5f: case 0x60: case 0x7c: case 0x7e:
      return true;
    default:
      return false;
  }
}

function isHttpTokenStr(s) {
  if (s.length === 0) return false;
  for (let i = 0; i < s.length; i++) {
    if (!isHttpTokenCode(s.charCodeAt(i))) return false;
  }
  return true;
}

function isHttpQuotedStringTokenStr(s) {
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c !== 0x09 && !(c >= 0x20 && c <= 0x7e) && !(c >= 0x80 && c <= 0xff)) return false;
  }
  return true;
}

function isHttpWs(c) {
  return c === 0x09 || c === 0x0a || c === 0x0d || c === 0x20;
}

function trimHttpWs(s) {
  let start = 0;
  let end = s.length;
  while (start < end && isHttpWs(s.charCodeAt(start))) start++;
  while (end > start && isHttpWs(s.charCodeAt(end - 1))) end--;
  return s.slice(start, end);
}

function quoteMimeValue(v) {
  if (v.length > 0 && isHttpTokenStr(v)) return v;
  let out = '"';
  for (let i = 0; i < v.length; i++) {
    const ch = v[i];
    if (ch === '"' || ch === '\\') out += '\\';
    out += ch;
  }
  return out + '"';
}

const kMimeMap = Symbol('kMimeMap');

class MIMEParams {
  constructor() {
    this[kMimeMap] = new Map();
  }
  delete(name) {
    this[kMimeMap].delete(String(name));
  }
  get(name) {
    const v = this[kMimeMap].get(String(name));
    return v === undefined ? null : v;
  }
  has(name) {
    return this[kMimeMap].has(String(name));
  }
  set(name, value) {
    const n = String(name);
    const v = String(value);
    if (!isHttpTokenStr(n)) {
      throw makeNodeError(TypeError, 'ERR_INVALID_MIME_SYNTAX', `The MIME parameter name "${n}" is invalid`);
    }
    if (!isHttpQuotedStringTokenStr(v)) {
      throw makeNodeError(TypeError, 'ERR_INVALID_MIME_SYNTAX', `The MIME parameter value "${v}" is invalid`);
    }
    this[kMimeMap].set(n, v);
  }
  entries() { return this[kMimeMap].entries(); }
  keys() { return this[kMimeMap].keys(); }
  values() { return this[kMimeMap].values(); }
  [Symbol.iterator]() { return this[kMimeMap].entries(); }
  toString() {
    let out = '';
    for (const [k, v] of this[kMimeMap]) {
      if (out.length > 0) out += ';';
      out += k + '=' + quoteMimeValue(v);
    }
    return out;
  }
}

class MIMEType {
  constructor(input) {
    const str = trimHttpWs(String(input));
    const slash = str.indexOf('/');
    if (slash <= 0) {
      throw makeNodeError(TypeError, 'ERR_INVALID_MIME_SYNTAX', `The MIME type "${input}" is invalid`);
    }
    const rawType = str.slice(0, slash);
    if (!isHttpTokenStr(rawType)) {
      throw makeNodeError(TypeError, 'ERR_INVALID_MIME_SYNTAX', `The MIME type "${input}" is invalid`);
    }
    let semi = str.indexOf(';', slash + 1);
    const rawSub = trimHttpWs(semi === -1 ? str.slice(slash + 1) : str.slice(slash + 1, semi));
    if (!isHttpTokenStr(rawSub)) {
      throw makeNodeError(TypeError, 'ERR_INVALID_MIME_SYNTAX', `The MIME type "${input}" is invalid`);
    }
    this._type = rawType.toLowerCase();
    this._subtype = rawSub.toLowerCase();
    this._params = new MIMEParams();
    let pos = semi === -1 ? str.length : semi + 1;
    while (pos < str.length) {
      while (pos < str.length && isHttpWs(str.charCodeAt(pos))) pos++;
      const nameStart = pos;
      while (pos < str.length && str.charCodeAt(pos) !== 0x3b && str.charCodeAt(pos) !== 0x3d) pos++;
      const pName = str.slice(nameStart, pos).toLowerCase();
      if (pos >= str.length) break;
      if (str.charCodeAt(pos) === 0x3b) { pos++; continue; }
      pos++; // skip '='
      let pVal = '';
      if (pos < str.length && str.charCodeAt(pos) === 0x22) {
        pos++; // skip '"'
        while (pos < str.length) {
          const ch = str.charCodeAt(pos);
          if (ch === 0x22) { pos++; break; }
          if (ch === 0x5c && pos + 1 < str.length) {
            pVal += str[pos + 1];
            pos += 2;
          } else {
            pVal += str[pos];
            pos++;
          }
        }
        while (pos < str.length && str.charCodeAt(pos) !== 0x3b) pos++;
        if (pos < str.length) pos++;
      } else {
        const valStart = pos;
        while (pos < str.length && str.charCodeAt(pos) !== 0x3b) pos++;
        pVal = trimHttpWs(str.slice(valStart, pos));
        if (pos < str.length) pos++;
      }
      if (
        pName.length > 0 &&
        isHttpTokenStr(pName) &&
        isHttpQuotedStringTokenStr(pVal) &&
        !this._params[kMimeMap].has(pName)
      ) {
        this._params[kMimeMap].set(pName, pVal);
      }
    }
  }
  get type() { return this._type; }
  set type(v) {
    const s = String(v);
    if (!isHttpTokenStr(s)) throw makeNodeError(TypeError, 'ERR_INVALID_MIME_SYNTAX', `Invalid MIME type "${s}"`);
    this._type = s.toLowerCase();
  }
  get subtype() { return this._subtype; }
  set subtype(v) {
    const s = String(v);
    if (!isHttpTokenStr(s)) throw makeNodeError(TypeError, 'ERR_INVALID_MIME_SYNTAX', `Invalid MIME subtype "${s}"`);
    this._subtype = s.toLowerCase();
  }
  get essence() { return `${this._type}/${this._subtype}`; }
  get params() { return this._params; }
  toString() {
    const p = this._params.toString();
    return p.length > 0 ? `${this.essence};${p}` : this.essence;
  }
  toJSON() { return this.toString(); }
}

// ---------------------------------------------------------------------------
// util.parseEnv — Node.js .env parser (matches Node 24 Dotenv::ParseContent).
// Zero RegExp literals.
function parseEnv(content) {
  validateString(content, 'content');
  const result = Object.create(null);
  const s = content.replaceAll('\r\n', '\n').replaceAll('\r', '\n');
  const len = s.length;
  let pos = 0;

  while (pos < len) {
    // Skip leading whitespace and blank lines.
    while (pos < len) {
      const c = s.charCodeAt(pos);
      if (c === 32 || c === 9 || c === 10) pos++;
      else break;
    }
    if (pos >= len) break;

    let nl = s.indexOf('\n', pos);
    if (nl === -1) nl = len;

    // Comment line.
    if (s.charCodeAt(pos) === 35 /* '#' */) {
      pos = nl + 1;
      continue;
    }

    const eq = s.indexOf('=', pos);
    if (eq === -1 || eq > nl) {
      pos = nl + 1;
      continue;
    }

    let key = s.slice(pos, eq).trim();
    if (key.startsWith('export ')) {
      key = key.slice(7).trim();
    }
    pos = eq + 1;

    if (key.length === 0) {
      pos = nl + 1;
      continue;
    }

    // Skip horizontal whitespace after '='.
    while (pos < nl) {
      const c = s.charCodeAt(pos);
      if (c === 32 || c === 9) pos++;
      else break;
    }

    const q = pos < nl ? s[pos] : '';
    if (q === '"' || q === "'" || q === '`') {
      const endQuote = s.indexOf(q, pos + 1);
      if (endQuote !== -1) {
        let val = s.slice(pos + 1, endQuote);
        if (q === '"') val = val.replaceAll('\\n', '\n');
        result[key] = val;
        const nextNl = s.indexOf('\n', endQuote + 1);
        pos = nextNl === -1 ? len : nextNl + 1;
        continue;
      }
      // Unterminated quote falls through to single-line unquoted parsing.
    }

    let end = nl;
    const hash = s.indexOf('#', pos);
    if (hash !== -1 && hash < end) end = hash;
    result[key] = s.slice(pos, end).trim();
    pos = nl + 1;
  }

  return result;
}

if (core !== null) core.inspect = inspect;

const SIGNAL_NUMBERS = Object.assign(Object.create(null), {
  SIGHUP: 1, SIGINT: 2, SIGQUIT: 3, SIGILL: 4, SIGTRAP: 5, SIGABRT: 6,
  SIGBUS: 7, SIGFPE: 8, SIGKILL: 9, SIGUSR1: 10, SIGSEGV: 11, SIGUSR2: 12,
  SIGPIPE: 13, SIGALRM: 14, SIGTERM: 15, SIGCHLD: 17, SIGCONT: 18, SIGSTOP: 19,
  SIGTSTP: 20, SIGTTIN: 21, SIGTTOU: 22, SIGURG: 23, SIGXCPU: 24, SIGXFSZ: 25,
  SIGVTALRM: 26, SIGPROF: 27, SIGWINCH: 28, SIGIO: 29, SIGSYS: 31,
});

function convertProcessSignalToExitCode(signal) {
  if (typeof signal === 'number') return 128 + signal;
  if (typeof signal === 'string' && signal in SIGNAL_NUMBERS) return 128 + SIGNAL_NUMBERS[signal];
  throw makeNodeError(TypeError, 'ERR_UNKNOWN_SIGNAL', `Unknown signal: ${signal}`);
}

function getCallSites(frameCountOrOptions, maybeOptions) {
  let limit = 10;
  if (typeof frameCountOrOptions === 'number') {
    limit = frameCountOrOptions;
  } else if (maybeOptions && typeof maybeOptions === 'object' && typeof maybeOptions.frameCount === 'number') {
    limit = maybeOptions.frameCount;
  }
  const prevPrepare = Error.prepareStackTrace;
  const holder = {};
  let sites = [];
  try {
    Error.prepareStackTrace = (_err, callSites) => callSites;
    if (typeof Error.captureStackTrace === 'function') {
      Error.captureStackTrace(holder, getCallSites);
      const raw = holder.stack;
      if (Array.isArray(raw)) {
        const count = Math.min(limit, raw.length);
        for (let i = 0; i < count; i++) {
          const s = raw[i];
          sites.push({
            functionName: (typeof s.getFunctionName === 'function' ? s.getFunctionName() : '') || '',
            scriptName: (typeof s.getFileName === 'function' ? s.getFileName() : '') || '',
            scriptId: '',
            lineNumber: typeof s.getLineNumber === 'function' ? (s.getLineNumber() || 0) : 0,
            columnNumber: typeof s.getColumnNumber === 'function' ? (s.getColumnNumber() || 0) : 0,
          });
        }
      }
    }
  } finally {
    Error.prepareStackTrace = prevPrepare;
  }
  return sites;
}

function transferableAbortController() {
  return new AbortController();
}

function transferableAbortSignal(signal) {
  if (!signal || typeof signal !== 'object' || !('aborted' in signal)) {
    throw ERR_INVALID_ARG_TYPE('signal', 'AbortSignal', signal);
  }
  return signal;
}

function setTraceSigInt() {}

const util = {
  _extend,
  aborted,
  callbackify,
  convertProcessSignalToExitCode,
  debug: debuglog,
  debuglog,
  deprecate,
  format,
  formatWithOptions,
  getCallSites,
  getSystemErrorMap,
  getSystemErrorMessage,
  getSystemErrorName,
  inherits,
  inspect,
  isArray,
  isBoolean,
  isBuffer,
  isDate,
  isDeepStrictEqual,
  isError,
  isFunction,
  isNull,
  isNullOrUndefined,
  isNumber,
  isObject,
  isPrimitive,
  isRegExp,
  isString,
  isSymbol,
  isUndefined,
  markPromiseAsHandled,
  MIMEParams,
  MIMEType,
  parseArgs,
  parseEnv,
  promisify,
  setTraceSigInt,
  stripVTControlCharacters,
  styleText,
  TextDecoder,
  TextEncoder,
  toUSVString,
  transferableAbortController,
  transferableAbortSignal,
  types,
};

export default util;
export {
  _extend,
  aborted,
  callbackify,
  convertProcessSignalToExitCode,
  debuglog,
  debuglog as debug,
  deprecate,
  format,
  formatWithOptions,
  getCallSites,
  getSystemErrorMap,
  getSystemErrorMessage,
  getSystemErrorName,
  inherits,
  inspect,
  isArray,
  isBoolean,
  isBuffer,
  isDate,
  isDeepStrictEqual,
  isError,
  isFunction,
  isNull,
  isNullOrUndefined,
  isNumber,
  isObject,
  isPrimitive,
  isRegExp,
  isString,
  isSymbol,
  isUndefined,
  markPromiseAsHandled,
  MIMEParams,
  MIMEType,
  parseArgs,
  parseEnv,
  promisify,
  setTraceSigInt,
  stripVTControlCharacters,
  styleText,
  TextDecoder,
  TextEncoder,
  toUSVString,
  transferableAbortController,
  transferableAbortSignal,
  types,
};
