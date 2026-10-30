// Element reads that feed arithmetic are unboxed by the numeric-locals pass
// (src/element_reads.rs). Whatever the receiver holds, the result and the
// order of observable conversions must match an ordinary read.
function same(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
var log = [];
function tracked(name, value) { return { valueOf: function() { log.push(name); return value; } }; }

function mul(a, b, i, j) { return a[i] * b[j]; }
function add(a, b, i, j) { return a[i] + b[j]; }
function sub(a, i) { return a[i] - 1; }
function scaled(a, i) { let k = i; return a[k] * 0.5 + a[k + 1]; }
function less(a, b, i) { return a[i] < b[i]; }
function equal(a, b, i) { return a[i] === b[i]; }
function loose(a, i) { return a[i] == null; }
function sum(a) { let s = 0; for (let i = 0; i < a.length; i++) s = s + a[i] * 1; return s; }
function keyed(a, k) { return a[k] * 2; }

var f = new Float64Array([1.5, NaN, -0, 4]);
same(mul(f, f, 0, 3), 6, 'Float64 product');
same(mul(f, f, 1, 0), NaN, 'NaN element');
same(mul(f, f, 2, 3), -0, 'negative zero element');
same(mul(f, f, 0, 9), NaN, 'out of range is undefined');
same(add(f, f, 0, 9), NaN, 'undefined + Number');
same(add(f, ['x'], 9, 0), 'undefinedx', 'undefined + String');
same(add(['x'], f, 0, 9), 'xundefined', 'String + undefined');
same(add([], [], 0, 0), NaN, 'holes');
same(sub(f, 3), 3, 'subtraction');
same(scaled(f, 2), 4, 'expression with a computed index');
same(less(f, f, 1), false, 'NaN comparison');
same(less(['a'], ['b'], 0), true, 'string comparison');
same(equal(f, f, 1), false, 'NaN equality');
same(equal([undefined], f, 0), false, 'undefined vs Number');
same(equal([undefined], [], 0), true, 'undefined vs hole');
same(loose([], 0), true, 'hole == null');
same(loose([0], 0), false, '0 == null');
same(sum(new Int32Array([1, -2, 3])), 2, 'Int32 loop');
same(sum(new Uint8ClampedArray([255, 1])), 256, 'clamped loop');
same(sum([1, 2, 3.5]), 6.5, 'Array loop');
same(keyed(f, '3'), 8, 'string key');
same(keyed(f, 3), 8, 'Number key');
same(keyed({ x: 4 }, 'x'), 8, 'object property');
same(add(new BigInt64Array([5n]), [2n], 0, 0), 7n, 'BigInt element');
var threw = null;
try { mul(new BigInt64Array([1n]), f, 0, 0); } catch (error) { threw = error.constructor; }
same(threw, TypeError, 'BigInt times Number throws');
threw = null;
try { mul(undefined, f, 0, 0); } catch (error) { threw = error.constructor; }
same(threw, TypeError, 'nullish receiver throws');

// Conversions happen after both reads, left to right.
log = [];
same(mul([tracked('a', 3)], [tracked('b', 4)], 0, 0), 12, 'valueOf product');
same(log.join(), 'a,b', 'conversion order');
log = [];
same(add([tracked('c', 1)], f, 0, 3), 5, 'valueOf sum');
same(log.join(), 'c', 'one conversion');

// Getters and Proxies run exactly once per read.
var reads = 0;
var getter = [];
Object.defineProperty(getter, 0, { get: function() { reads++; return 10; } });
same(mul(getter, f, 0, 0), 15, 'getter element');
same(reads, 1, 'getter runs once');
var proxyReads = [];
var proxy = new Proxy([2], { get: function(target, key) { proxyReads.push(String(key)); return target[key]; } });
same(mul(proxy, proxy, 0, 0), 4, 'Proxy elements');
same(proxyReads.join(), '0,0', 'Proxy traps once per read');
var typedProxy = new Proxy(new Float32Array([0.5]), {});
same(mul(typedProxy, f, 0, 0), 0.75, 'Proxy over a typed array');

// A typed array whose prototype chain has numeric-looking properties.
Object.prototype[7] = 100;
same(mul(f, f, 7, 0), NaN, 'out-of-range typed index ignores the prototype');
same(mul([], f, 7, 0), 150, 'Array hole reads the prototype');
delete Object.prototype[7];

// Number stores: typed arrays convert without a box, other receivers keep
// their ordinary [[Set]].
function store(target, i, x) { const v = x * 2; target[i] = v; return target; }
function storeKey(target, k, x) { const v = x + 1; target[k] = v; return target; }
function chained(target, i, x) { let y; const v = x * 3; y = target[i] = v; return y; }
same(store(new Float32Array(2), 1, 0.05)[1], Math.fround(0.1), 'Float32 store');
same(store(new Uint8Array(1), 0, 200)[0], 144, 'Uint8 store wraps');
same(store(new Uint8ClampedArray(1), 0, 200)[0], 255, 'clamped store');
same(store([0, 0], 1, 4)[1], 8, 'Array store');
same(store([], 3, 1).length, 4, 'Array growth');
same(store({}, 2, 1)[2], 2, 'object store');
same(storeKey(new Int16Array(2), '1', 4)[1], 5, 'string key store');
same(storeKey({}, 'k', 4).k, 5, 'named store');
same(chained(new Int8Array(1), 0, 100), 300, 'assignment value is the Number');
same(chained([0], 0, 2), 6, 'Array assignment value');
var setterValue = null;
var withSetter = {};
Object.defineProperty(withSetter, 1, { set: function(v) { setterValue = v; } });
store(withSetter, 1, 21);
same(setterValue, 42, 'setter receives the Number');
threw = null;
try { store(new BigInt64Array(1), 0, 1); } catch (error) { threw = error.constructor; }
same(threw, TypeError, 'BigInt array rejects a Number');
threw = null;
try { (function() { 'use strict'; store(Object.freeze([1]), 0, 1); })(); } catch (error) { threw = error.constructor; }
same(threw, null, 'sloppy callee ignores a frozen element');
function strictStore(target, i, x) { 'use strict'; const v = x * 2; target[i] = v; }
threw = null;
try { strictStore(Object.freeze([1]), 0, 1); } catch (error) { threw = error.constructor; }
same(threw, TypeError, 'strict store to a frozen element throws');
threw = null;
try { store(undefined, 0, 1); } catch (error) { threw = error.constructor; }
same(threw, TypeError, 'store to undefined throws');
