// Map/Set size, Symbol.prototype reads, DataView and typed-array method reads,
// BigInt typed search and the Set methods' keys iteration, with patched
// intrinsics, against node.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value, function (k, v) { return typeof v === 'bigint' ? v + 'n' : v; })); }
function err(f) { try { return f(); } catch (e) { return e.constructor.name; } }
var m = new Map([[1, 1], [2, 2]]), st = new Set([1, 2, 3]);
show('sizes', [m.size, st.size, (m.set(3, 3), m.size), (st.delete(1), st.size), err(function () { return Object.getOwnPropertyDescriptor(Map.prototype, 'size').get.call(st); })]);
var sub = new Map(); Object.defineProperty(sub, 'size', { value: 42 });
show('own size', [sub.size, err(function () { return Object.create(m).size; })]);
var sym = Symbol('p'), anon = Symbol();
show('symbol reads', [sym.description, anon.description, Symbol.iterator.description, sym.toString(), typeof sym.valueOf, sym.missing]);
Object.defineProperty(Symbol.prototype, 'extra', { get: function () { return typeof this; }, configurable: true });
show('symbol getter receiver', sym.extra);
var dv = new DataView(new ArrayBuffer(16));
dv.setFloat64(0, 1.5); dv.setInt32(8, -7, true);
show('DataView', [dv.getFloat64(0), dv.getInt32(8, true), err(function () { dv.setFloat64(-1, 0); }), err(function () { dv.setFloat64(9, 0); }), (dv.setUint8(1.9, 255), dv.getUint8(1)), dv.byteLength]);
var ta = new Int16Array([5, 6, 7]);
show('typed method reads', [ta.indexOf(6), ta.at(-1), ta.join('-'), ta.Infinity, ta.NaN, ta['1.5'], ta['-0'], typeof ta.subarray]);
Int16Array.prototype.indexOf = function () { return 'patched'; };
show('patched kind prototype', ta.indexOf(6));
delete Int16Array.prototype.indexOf;
ta.indexOf = function () { return 'own'; };
show('own method', ta.indexOf(6));
var plain = new Int16Array([1, 2]);
show('after', [plain.indexOf(2), new Uint8Array([3, 4]).indexOf(4)]);
var big = new BigInt64Array([1n, -2n, 9223372036854775807n, 0n, -2n]);
var ubig = new BigUint64Array([1n, 18446744073709551615n, 0n]);
show('BigInt search', [big.indexOf(-2n), big.lastIndexOf(-2n), big.includes(9223372036854775807n), big.indexOf(9223372036854775808n), big.indexOf(1), big.indexOf(-2n, 2), big.lastIndexOf(-2n, -2), ubig.indexOf(18446744073709551615n), ubig.indexOf(-1n), ubig.includes(0n), big.indexOf(0n, -1)]);
var a = new Set([1, 2, 3, 4]), b = new Set([3, 4, 5, 6]);
show('set methods', [Array.from(a.union(b)), Array.from(a.intersection(b)), Array.from(a.difference(b)), Array.from(a.symmetricDifference(b)), a.isSubsetOf(b), new Set([3]).isSubsetOf(b), a.isSupersetOf(new Set([1])), a.isDisjointFrom(new Set([9]))]);
var like = { size: 2, has: function (v) { return v === 1; }, keys: function () { var i = 0; return { next: function () { i++; return i <= 2 ? { value: i * 10, done: false } : { done: true }; } }; } };
show('set-like', [Array.from(a.union(like)), Array.from(a.intersection(like)), Array.from(a.difference(like))]);
var mapKeys = { size: 1, has: function () { return false; }, keys: function () { var it = new Map([[7, 'v']]).keys(); it.next = Object.getPrototypeOf(new Set().values()).next; return it; } };
show('foreign next', err(function () { return Array.from(a.union(mapKeys)); }));
var proto = Object.getPrototypeOf(new Set().values()), savedNext = proto.next, calls = 0;
proto.next = function () { calls++; return savedNext.call(this); };
show('patched set iterator next', [Array.from(a.union(b)), calls > 0]);
proto.next = savedNext;
show('restored', Array.from(a.union(b)));
