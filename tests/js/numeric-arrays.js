// Numeric Arrays keep Number elements unboxed (vendor/jawsm/src/wasm.rs,
// Array.numbers) until a value that is not a Number arrives.
function eq(actual, expected, message) {
  if (!Object.is(actual, expected)) throw new Error(message + ': ' + actual + ' !== ' + expected);
}
function same(actual, expected, message) { eq(JSON.stringify(actual), JSON.stringify(expected), message); }

// Holes, NaN, -0 and growth.
var a = new Array(4);
eq(a.length, 4, 'length'); eq(a[1], undefined, 'hole read'); eq(1 in a, false, 'hole absent');
a[1] = NaN; eq(1 in a, true, 'NaN present'); eq(Number.isNaN(a[1]), true, 'NaN read');
a[2] = -0; eq(a[2], -0, 'negative zero');
a[9] = 1.5; eq(a.length, 10, 'grow'); eq(5 in a, false, 'hole after growth');
eq(a.includes(NaN), true, 'includes NaN'); eq(a.indexOf(NaN), -1, 'indexOf NaN');
eq(a.includes(undefined), true, 'includes hole'); eq(a.indexOf(1.5), 9, 'indexOf');
eq(a.lastIndexOf(1.5), 9, 'lastIndexOf'); eq(a.includes(0), true, 'includes -0 as 0');
var nan = new Float64Array(1); var bits = new Uint32Array(nan.buffer);
bits[0] = 1; bits[1] = 0x7ff40000; // the hole's NaN payload
var b = [1, 2]; b[0] = nan[0]; eq(0 in b, true, 'NaN payload stays an element'); eq(Number.isNaN(b[0]), true, 'payload reads NaN');
var c = []; c[0] = nan[0]; eq(0 in c, true, 'numeric NaN payload is present'); eq(c.length, 1, 'numeric NaN length');
eq(c.indexOf(c[0]), -1, 'NaN not found');

// Conversion on the first non-Number value keeps every element.
var d = [];
for (var i = 0; i < 6; i++) d[i] = i * 2;
delete d[3];
d[1] = 'one';
same(d, [0, 'one', 4, null, 8, 10], 'converted');
eq(3 in d, false, 'hole survives conversion');
d[2] = undefined; eq(2 in d, true, 'undefined element'); eq(d[2], undefined, 'undefined read');
var e = new Array(3); e[1] = {}; eq(typeof e[1], 'object', 'object store'); eq(0 in e, false, 'hole kept');

// Native methods.
var f = [];
f.push(3, 1, 2); eq(f.push(4), 4, 'push length'); same(f, [3, 1, 2, 4], 'push');
eq(f.pop(), 4, 'pop'); eq(f.shift(), 3, 'shift'); eq(f.unshift(9, 8), 4, 'unshift');
same(f, [9, 8, 1, 2], 'unshift values');
same(f.splice(1, 2, 7), [8, 1], 'splice removed'); same(f, [9, 7, 2], 'splice');
same(f.slice(1), [7, 2], 'slice'); same(f.concat([5], 6, [[1]]), [9, 7, 2, 5, 6, [1]], 'concat');
same(f.concat([5], 6), [9, 7, 2, 5, 6], 'numeric concat');
same(f.map(function (x) { return x + 1; }), [10, 8, 3], 'map numbers');
same(f.map(String), ['9', '7', '2'], 'map strings');
same(f.map(function (x, i) { return i ? x : 'first'; }), ['first', 7, 2], 'map mixed');
same(f.filter(function (x) { return x > 2; }), [9, 7], 'filter');
eq(f.reduce(function (s, x) { return s + x; }), 18, 'reduce');
eq(f.join('-'), '9-7-2', 'join'); eq(String(f), '9,7,2', 'toString');
same(f.slice().reverse(), [2, 7, 9], 'reverse');
same(f.slice().sort(function (x, y) { return x - y; }), [2, 7, 9], 'sort comparator');
same([10, 9, 1].sort(), [1, 10, 9], 'default sort');
same(new Array(3).fill(0.5), [0.5, 0.5, 0.5], 'fill');
var g = new Array(3).fill(1); g.fill('x', 1); same(g, [1, 'x', 'x'], 'fill converts');
same(Array.from([1, 2, 3]), [1, 2, 3], 'from'); same(Array.of(1, 2), [1, 2], 'of');
same(Array.from({ length: 2 }, function (_, i) { return i * i; }), [0, 1], 'from map');
same([...f], [9, 7, 2], 'spread'); eq(Math.max.apply(null, f), 9, 'apply'); eq(Math.min(...f), 2, 'call spread');
var [h, ...rest] = f; eq(h, 9, 'destructure'); same(rest, [7, 2], 'rest');
var sum = 0; for (var v of f) sum += v; eq(sum, 18, 'for of');
var keys = []; for (var k in f) keys.push(k); same(keys, ['0', '1', '2'], 'for in');
same(Object.keys(new Array(3).fill(1, 1)), ['1', '2'], 'keys skip holes');
same(Array.from(f.entries()), [[0, 9], [1, 7], [2, 2]], 'entries');
same(JSON.parse(JSON.stringify([1.5, -0, NaN, 1e21, , 2])), [1.5, 0, null, 1e21, null, 2], 'JSON');
same(f.flatMap(function (x) { return [x, x]; }), [9, 9, 7, 7, 2, 2], 'flatMap');
eq(f.find(function (x) { return x < 8; }), 7, 'find'); eq(f.findIndex(function (x) { return x === 2; }), 2, 'findIndex');
eq(f.some(function (x) { return x === 7; }), true, 'some'); eq(f.every(function (x) { return x > 1; }), true, 'every');
same(f.toReversed(), [2, 7, 9], 'toReversed'); same(f.with(0, 1), [1, 7, 2], 'with');
eq(f.at(-1), 2, 'at');

// Length writes, freezing and descriptors.
var m = [1, 2, 3, 4, 5];
m.length = 2; same(m, [1, 2], 'truncate'); m.length = 4; eq(m[3], undefined, 'regrow hole'); eq(3 in m, false, 'regrow absent');
var frozen = [1, 2]; Object.freeze(frozen); frozen[0] = 5; frozen[2] = 3;
same(frozen, [1, 2], 'frozen'); eq(Object.isFrozen(frozen), true, 'isFrozen');
var sealed = [1, 2]; Object.seal(sealed); sealed[0] = 5; sealed[2] = 1; same(sealed, [5, 2], 'sealed');
var fixed = [1]; Object.preventExtensions(fixed); fixed[1] = 2; eq(fixed.length, 1, 'non-extensible');
var desc = Object.getOwnPropertyDescriptor([4], 0); eq(desc.value, 4, 'descriptor'); eq(desc.writable, true, 'writable');
var defined = [1, 2]; Object.defineProperty(defined, 0, { value: 3, writable: false }); defined[0] = 4; eq(defined[0], 3, 'defined');
var noLength = [1]; Object.defineProperty(noLength, 'length', { writable: false }); noLength[1] = 2; eq(noLength.length, 1, 'length readonly');
(function () { 'use strict'; var threw = false; try { frozen[0] = 1; } catch (error) { threw = error instanceof TypeError; } eq(threw, true, 'strict frozen'); })();

// Inherited indices and accessors see holes.
Array.prototype[1] = 'proto';
var p = new Array(2); eq(p[1], 'proto', 'inherited hole'); p[0] = 1; eq(p[1], 'proto', 'inherited after store');
delete Array.prototype[1];
var log = [];
Object.defineProperty(Array.prototype, 3, { set: function (value) { log.push(value); }, configurable: true });
var q = [1, 2]; q[3] = 7; eq(q.length, 2, 'setter intercepts'); same(log, [7], 'setter value');
delete Array.prototype[3];
var r = [1]; r[3] = 2; eq(r.length, 4, 'store after restore');

// Typed arrays and other consumers.
same(Array.from(new Float64Array([1.25, 2])), [1.25, 2], 'from typed');
same(Array.prototype.slice.call(new Int8Array([1, -1])), [1, -1], 'slice typed');
var t = new Float32Array([1, 2, 3]); var u = []; for (var j = 0; j < t.length; j++) u[j] = t[j];
eq(u.join(), '1,2,3', 'typed copy');
same(new Float64Array([5, 6]).map(function (x) { return x * 2; }), { 0: 10, 1: 12 }, 'typed map');
eq(new Set([1, 1, 2]).size, 2, 'set from numeric');
eq(Reflect.get([7], 0), 7, 'Reflect.get'); eq(Reflect.set([7], 0, 8), true, 'Reflect.set');
var w = [1, 2]; w.x = 1; w[1] = 'y'; same(w, [1, 'y'], 'named property');

// Unboxed element stores of computed Numbers.
var grid = new Array(64);
for (var y = 0; y < 8; y++) for (var x = 0; x < 8; x++) grid[x + y * 8] = x * 0.5 + y;
var total = 0;
for (var z = 0; z < grid.length; z++) total += grid[z] * 2;
eq(total, 2 * (8 * 14 + 8 * 28), 'grid');
grid[10] = grid[3] / 0; eq(grid[10], Infinity, 'computed infinity');
grid[11] = grid[3] * NaN; eq(Number.isNaN(grid[11]), true, 'computed NaN'); eq(11 in grid, true, 'computed NaN present');
print('numeric arrays ok');
