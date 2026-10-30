// Standard global properties keep their specified descriptors (ECMA-262
// 19.1-19.4, Annex B, and WebIDL for host operations). Built-ins installed by
// guest preludes are the risk: a prelude function declaration over a
// configurable property redefines it as enumerable and non-configurable
// (CreateGlobalFunctionBinding), as happened to Promise.
var builtin = {writable: true, enumerable: false, configurable: true};
var constant = {writable: false, enumerable: false, configurable: false};
var functions = [
  'isFinite', 'isNaN', 'parseFloat', 'parseInt', 'decodeURI', 'decodeURIComponent',
  'encodeURI', 'encodeURIComponent', 'escape', 'unescape'
];
var constructors = [
  'AggregateError', 'Array', 'ArrayBuffer', 'AsyncDisposableStack', 'BigInt',
  'BigInt64Array', 'BigUint64Array', 'Boolean', 'DataView', 'Date', 'DisposableStack',
  'Error', 'EvalError', 'FinalizationRegistry', 'Float32Array', 'Float64Array',
  'Function', 'Int8Array', 'Int16Array', 'Int32Array', 'Iterator', 'Map', 'Number',
  'Object', 'Promise', 'Proxy', 'RangeError', 'ReferenceError', 'RegExp', 'Set',
  'String', 'SuppressedError', 'Symbol', 'SyntaxError', 'TypeError', 'Uint8Array',
  'Uint8ClampedArray', 'Uint16Array', 'Uint32Array', 'URIError', 'WeakMap', 'WeakRef',
  'WeakSet'
];
var namespaces = ['JSON', 'Math', 'Reflect'];
// Not provided yet; checked only when present.
var pending = ['eval', 'Atomics', 'SharedArrayBuffer', 'Float16Array', 'Intl', 'Temporal'];
var failures = [];
function check(name, expected, kind, optional) {
  var d = Object.getOwnPropertyDescriptor(globalThis, name);
  if (d === undefined) {
    if (!optional) failures.push(name + ' is missing');
    return;
  }
  if (!('value' in d)) { failures.push(name + ' is an accessor'); return; }
  ['writable', 'enumerable', 'configurable'].forEach(function (key) {
    if (d[key] !== expected[key]) failures.push(name + ' ' + key + ' is ' + d[key]);
  });
  if (kind !== undefined && typeof d.value !== kind) failures.push(name + ' is a ' + typeof d.value);
}
functions.forEach(function (name) { check(name, builtin, 'function'); });
constructors.forEach(function (name) { check(name, builtin, 'function'); });
namespaces.forEach(function (name) { check(name, builtin, 'object'); });
pending.forEach(function (name) { check(name, builtin, undefined, true); });
check('globalThis', builtin, 'object');
['Infinity', 'NaN', 'undefined'].forEach(function (name) { check(name, constant); });
// WebIDL operations of the global scope are enumerable.
check('queueMicrotask', {writable: true, enumerable: true, configurable: true}, 'function');
if (failures.length) throw new Error('global descriptors: ' + failures.join('; '));
console.log('ok');
