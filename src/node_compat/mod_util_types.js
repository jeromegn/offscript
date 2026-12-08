// node:util/types — brand checks for built-in objects.
//
// Every predicate maps a value to one integer brand tag. Under offscript the
// tag comes from `__es.node_type_of` (one host call that reads the object's
// internal slots, so Proxies are reported as Proxies and never trigger traps).
// Without that hook (e.g. when this file runs under Node for differential
// testing) a pure-JS fallback derives the tag from builtin brand checks.
//
// Tags: 0 other, 1 ArrayBuffer, 2 SharedArrayBuffer, 3 DataView,
// 4..15 typed arrays (Int8 .. BigUint64), 16 Date, 17 RegExp, 18 Promise,
// 19 Map, 20 Set, 21 WeakMap, 22 WeakSet, 23 Proxy, 24 NativeError,
// 25 Arguments, 26 Generator, 27 AsyncGenerator, 28 Boolean, 29 Number,
// 30 String, 31 Symbol, 32 BigInt (boxed), 33 MapIterator, 34 SetIterator,
// 35 AsyncFunction, 36 GeneratorFunction, 37 AsyncGeneratorFunction,
// 38 module namespace (a runtime Proxy that is not a Proxy to util.types).

const objectToString = (value) => Object.prototype.toString.call(value);

function brandCheck(fn, value) {
  try {
    fn.call(value);
    return true;
  } catch {
    return false;
  }
}

const getterOf = (proto, name) => Object.getOwnPropertyDescriptor(proto, name).get;

let fallbackState;

function fallbackInit() {
  const TypedArrayPrototype = Object.getPrototypeOf(Uint8Array.prototype);
  const typedArrayTags = {
    __proto__: null,
    Int8Array: 4, Uint8Array: 5, Uint8ClampedArray: 6, Int16Array: 7, Uint16Array: 8,
    Int32Array: 9, Uint32Array: 10, Float16Array: 11, Float32Array: 12, Float64Array: 13,
    BigInt64Array: 14, BigUint64Array: 15,
  };
  const mapIteratorProto = Object.getPrototypeOf(new Map()[Symbol.iterator]());
  const setIteratorProto = Object.getPrototypeOf(new Set()[Symbol.iterator]());
  const SAB = typeof SharedArrayBuffer === 'function' ? SharedArrayBuffer : undefined;
  // Ordered builtin brand checks. Each intrinsic throws on foreign receivers.
  const checks = [
    [1, getterOf(ArrayBuffer.prototype, 'byteLength')],
    [16, Date.prototype.getTime],
    [17, getterOf(RegExp.prototype, 'source'), (v) => v !== RegExp.prototype],
    [19, getterOf(Map.prototype, 'size')],
    [20, getterOf(Set.prototype, 'size')],
    [21, function() { WeakMap.prototype.has.call(this, {}); }],
    [22, function() { WeakSet.prototype.has.call(this, {}); }],
    [28, Boolean.prototype.valueOf],
    [29, Number.prototype.valueOf],
    [30, String.prototype.valueOf],
    [31, Symbol.prototype.valueOf],
    [32, BigInt.prototype.valueOf],
  ];
  if (SAB !== undefined) checks.push([2, getterOf(SAB.prototype, 'byteLength')]);
  return {
    typedArrayTag: getterOf(TypedArrayPrototype, Symbol.toStringTag),
    typedArrayTags,
    checks,
    byTag: {
      __proto__: null,
      '[object ArrayBuffer]': 1,
      '[object SharedArrayBuffer]': 2,
      '[object Date]': 16,
      '[object RegExp]': 17,
      '[object Map]': 19,
      '[object Set]': 20,
      '[object WeakMap]': 21,
      '[object WeakSet]': 22,
      '[object Boolean]': 28,
      '[object Number]': 29,
      '[object String]': 30,
      '[object Symbol]': 31,
      '[object BigInt]': 32,
    },
    mapIteratorNext: mapIteratorProto.next,
    setIteratorNext: setIteratorProto.next,
  };
}

function fallbackCheck(state, tag, value) {
  const checks = state.checks;
  for (let i = 0; i < checks.length; i++) {
    const entry = checks[i];
    if (entry[0] !== tag) continue;
    return brandCheck(entry[1], value) && (entry[2] === undefined || entry[2](value));
  }
  return false;
}

// Pure-JS approximation of `__es.node_type_of` (cannot see through Proxies).
function fallbackTypeOf(value) {
  const state = fallbackState ??= fallbackInit();
  if (typeof value === 'function') {
    switch (objectToString(value)) {
      case '[object AsyncFunction]': return 35;
      case '[object GeneratorFunction]': return 36;
      case '[object AsyncGeneratorFunction]': return 37;
      default: return 0;
    }
  }
  if (ArrayBuffer.isView(value)) {
    const name = state.typedArrayTag.call(value);
    return name === undefined ? 3 : (state.typedArrayTags[name] ?? 0);
  }
  const tagString = objectToString(value);
  const known = state.byTag[tagString];
  if (known !== undefined && fallbackCheck(state, known, value)) return known;
  switch (tagString) {
    case '[object Object]':
      break;
    case '[object Error]':
      if (typeof Error.isError !== 'function' || Error.isError(value)) return 24;
      return 0;
    case '[object Arguments]':
      return 25;
    case '[object Generator]':
      return 26;
    case '[object AsyncGenerator]':
      return 27;
    case '[object Promise]':
      return value instanceof Promise ? 18 : 0;
    case '[object Map Iterator]':
      return 33;
    case '[object Set Iterator]':
      return 34;
  }
  if (typeof Error.isError === 'function' && Error.isError(value)) return 24;
  if (value instanceof Promise) return 18;
  // Objects whose @@toStringTag hides their brand: try every brand check.
  const checks = state.checks;
  for (let i = 0; i < checks.length; i++) {
    const entry = checks[i];
    if (brandCheck(entry[1], value) && (entry[2] === undefined || entry[2](value))) return entry[0];
  }
  return 0;
}

const hostTypeOf = typeof __es !== 'undefined' && __es !== null &&
  typeof __es.node_type_of === 'function' ? __es.node_type_of : null;
const typeOfObject = hostTypeOf !== null ? hostTypeOf : fallbackTypeOf;

function typeOf(value) {
  if (value === null || (typeof value !== 'object' && typeof value !== 'function')) return 0;
  return typeOfObject(value);
}

export const isArrayBuffer = (value) => typeOf(value) === 1;
export const isSharedArrayBuffer = (value) => typeOf(value) === 2;
export function isAnyArrayBuffer(value) {
  const t = typeOf(value);
  return t === 1 || t === 2;
}
export const isDataView = (value) => typeOf(value) === 3;
export function isArrayBufferView(value) {
  const t = typeOf(value);
  return t >= 3 && t <= 15;
}
export function isTypedArray(value) {
  const t = typeOf(value);
  return t >= 4 && t <= 15;
}
export const isInt8Array = (value) => typeOf(value) === 4;
export const isUint8Array = (value) => typeOf(value) === 5;
export const isUint8ClampedArray = (value) => typeOf(value) === 6;
export const isInt16Array = (value) => typeOf(value) === 7;
export const isUint16Array = (value) => typeOf(value) === 8;
export const isInt32Array = (value) => typeOf(value) === 9;
export const isUint32Array = (value) => typeOf(value) === 10;
export const isFloat16Array = (value) => typeOf(value) === 11;
export const isFloat32Array = (value) => typeOf(value) === 12;
export const isFloat64Array = (value) => typeOf(value) === 13;
export const isBigInt64Array = (value) => typeOf(value) === 14;
export const isBigUint64Array = (value) => typeOf(value) === 15;
export const isDate = (value) => typeOf(value) === 16;
export const isRegExp = (value) => typeOf(value) === 17;
export const isPromise = (value) => typeOf(value) === 18;
export const isMap = (value) => typeOf(value) === 19;
export const isSet = (value) => typeOf(value) === 20;
export const isWeakMap = (value) => typeOf(value) === 21;
export const isWeakSet = (value) => typeOf(value) === 22;
export const isProxy = (value) => typeOf(value) === 23;
export const isNativeError = (value) => typeOf(value) === 24;
export const isArgumentsObject = (value) => typeOf(value) === 25;
export const isGeneratorObject = (value) => {
  const t = typeOf(value);
  return t === 26 || t === 27;
};
export const isBooleanObject = (value) => typeOf(value) === 28;
export const isNumberObject = (value) => typeOf(value) === 29;
export const isStringObject = (value) => typeOf(value) === 30;
export const isSymbolObject = (value) => typeOf(value) === 31;
export const isBigIntObject = (value) => typeOf(value) === 32;
export function isBoxedPrimitive(value) {
  const t = typeOf(value);
  return t >= 28 && t <= 32;
}
export const isMapIterator = (value) => typeOf(value) === 33;
export const isSetIterator = (value) => typeOf(value) === 34;
export function isAsyncFunction(value) {
  const t = typeOf(value);
  return t === 35 || t === 37;
}
export function isGeneratorFunction(value) {
  const t = typeOf(value);
  return t === 36 || t === 37;
}
// CryptoKey.prototype.type checks the internal slots: it throws for a
// Proxy (live or revoked, running no trap) and for an object that merely
// inherits from CryptoKey.prototype.
const cryptoKeyType = typeof globalThis.CryptoKey === 'function'
  ? Object.getOwnPropertyDescriptor(globalThis.CryptoKey.prototype, 'type')?.get : undefined;
export function isCryptoKey(value) {
  if (cryptoKeyType === undefined || value === null || typeof value !== 'object') return false;
  return brandCheck(cryptoKeyType, value);
}
// node:crypto registers its KeyObjects here (none exist before it loads).
const nodeCore = typeof __es !== 'undefined' && __es !== null ? __es.node_core : null;
export function isKeyObject(value) {
  const keyObjects = nodeCore ? nodeCore.keyObjects : undefined;
  return keyObjects !== undefined && keyObjects.has(value);
}
export const isExternal = () => false;
export function isModuleNamespaceObject(value) {
  if (value === null || typeof value !== 'object') return false;
  if (hostTypeOf !== null) return hostTypeOf(value) === 38;
  return fallbackTypeOf(value) === 0 && Object.getPrototypeOf(value) === null &&
    value[Symbol.toStringTag] === 'Module';
}

const types = {
  isAnyArrayBuffer,
  isArrayBuffer,
  isArgumentsObject,
  isArrayBufferView,
  isAsyncFunction,
  isBigInt64Array,
  isBigIntObject,
  isBigUint64Array,
  isBooleanObject,
  isBoxedPrimitive,
  isCryptoKey,
  isDataView,
  isDate,
  isExternal,
  isFloat16Array,
  isFloat32Array,
  isFloat64Array,
  isGeneratorFunction,
  isGeneratorObject,
  isInt16Array,
  isInt32Array,
  isInt8Array,
  isKeyObject,
  isMap,
  isMapIterator,
  isModuleNamespaceObject,
  isNativeError,
  isNumberObject,
  isPromise,
  isProxy,
  isRegExp,
  isSet,
  isSetIterator,
  isSharedArrayBuffer,
  isStringObject,
  isSymbolObject,
  isTypedArray,
  isUint16Array,
  isUint32Array,
  isUint8Array,
  isUint8ClampedArray,
  isWeakMap,
  isWeakSet,
};

export default types;
