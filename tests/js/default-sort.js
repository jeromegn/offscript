// Default sort orders: typed arrays numerically (-0 before +0, NaN last),
// Arrays by string conversion (numbers, booleans, null, BigInts, strings,
// undefined last, holes removed to the end).
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function z(a) { return Array.from(a, function (x) { return Object.is(x, -0) ? '-0' : String(x); }); }
[Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array].forEach(function (K) {
  var a = new K([5, -3, 0, -0, 200, 1.5, NaN, -Infinity, 127, -128, 3, 3]);
  show(K.name + ' sort', z(a.slice().sort()));
  show(K.name + ' toSorted', [z(a.toSorted()), z(a)]);
});
var big = []; for (var i = 0; i < 40; i++) big.push((i * 37) % 23 - 11);
show('Int32 40', Array.from(new Int32Array(big).sort()));
show('numbers', [10, 9, 1, 100, -1, 2.5, -0, 0].sort().map(String));
show('mixed primitives', [true, 'b', null, 3, undefined, 'a', 10n, false, , 2].sort().map(String));
show('strings', ['b', 'a', 'B', 'é', 'aa'].sort());
show('toSorted', [[3, 1, 2].toSorted(), ['c', 'a'].toSorted()]);
show('objects', [{ toString: function () { return 'z'; } }, 'a', { toString: function () { return 'b'; } }].sort().map(String));
var calls = []; var o = { toString: function () { calls.push('o'); return 'm'; } };
show('object toString order', [[o, 'x', 1].sort().map(String), calls.length > 0]);
var stable = [{ k: 1, v: 'a' }, { k: 1, v: 'b' }, { k: 0, v: 'c' }].sort(function (p, q) { return p.k - q.k; });
show('comparator stable', stable.map(function (e) { return e.v; }));
var ts = Object.prototype.toString;
show('toString tags', [ts.call({}), ts.call([]), ts.call(function () {}), ts.call(1), ts.call('s'), ts.call(/x/), ts.call(new Error('e')), ts.call(true), ts.call(new Date(0)), ts.call(null), ts.call(undefined), ts.call((function () { return arguments; })()), ts.call({ [Symbol.toStringTag]: 'Tagged' }), String({}) + '!', ({}) + 'x', [{}, {}].join() === '[object Object],[object Object]', ts.call({}) === '[object Object]', ts.call({}).length]);
show('typed toSorted copy', [Array.from(new Float64Array([3, -0, 0, NaN, -1]).toSorted(), String), new Float64Array([2, 1]).toSorted() instanceof Float64Array]);
var patched = Array.prototype.sort; Array.prototype.sort = function () { throw new Error('patched'); };
show('toSorted ignores patched sort', [3, 1, 2].toSorted());
Array.prototype.sort = patched;
show('toSorted holes', [3, , 1].toSorted());
var bigs = [5n, -3n, 0n, 9223372036854775807n, -9223372036854775808n, 1n, -1n, 42n, 7n, -100n];
show('BigInt64 sort', Array.from(new BigInt64Array(bigs).sort(), String));
show('BigUint64 sort', Array.from(new BigUint64Array(bigs).sort(), String));
show('BigInt64 toSorted subarray', Array.from(new BigInt64Array(bigs).subarray(2, 8).toSorted(), String));
var shared = new Int16Array(new ArrayBuffer(16), 4, 5); shared.set([9, -9, 0, 3, 3]);
show('offset view sort', Array.from(shared.sort()));
var mutated = [];
for (var m = 0; m < 6; m++) (function (k) { mutated.push({ toString: function () { if (k === 2) mutated.length = 3; return String.fromCharCode(102 - k); } }); })(m);
mutated.push(undefined);
show('toString shrinks array', [mutated.sort().map(function (e) { return e === undefined ? 'U' : String(e); }), mutated.length]);
show('symbol throws', (function () { try { [{}, Symbol('s')].sort(); return 'no'; } catch (e) { return e.constructor.name; } })());
var frozenLater = [{ toString: function () { Object.freeze(frozenLater); return 'b'; } }, 'a'];
show('frozen during sort', (function () { try { frozenLater.sort(); return 'no'; } catch (e) { return e.constructor.name; } })());
show('objects with holes', [{ toString: function () { return 'b'; } }, , 'a', undefined].sort().map(String));
