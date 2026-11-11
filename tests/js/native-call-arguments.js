// Native built-ins read their arguments as scalars: argument counts, extra
// arguments, missing ones and generic fallbacks; and the Array species
// protector's invalidation paths.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function err(f) { try { return f(); } catch (e) { return e.constructor.name; } }
var a = [1, 2, 3, 4, 5];
show('slice counts', [a.slice(), a.slice(1), a.slice(1, 3), a.slice(1, 3, 9, 9, 9, 9)]);
show('callbacks with extra args', [a.map(function (x) { return x * this.k; }, { k: 2 }, 7, 8, 9), a.filter(function (x) { return x > 2; }), a.some(function (x) { return x > 4; }, null, 1, 2, 3, 4)]);
show('reduce counts', [a.reduce(function (p, x) { return p + x; }), a.reduce(function (p, x) { return p + x; }, 10), a.reduce(function (p, x) { return p + x; }, 10, 1, 2, 3), err(function () { return [].reduce(function () {}); })]);
var like = { length: 3, 0: 'x', 1: 'y', 2: 'z' };
show('generic receivers', [Array.prototype.slice.call(like, 1), Array.prototype.map.call(like, function (v, i) { return v + i; }), Array.prototype.reduce.call(like, function (p, v) { return p + v; }, '>', 0, 0, 0), Array.prototype.fill.call({ length: 2 }, 7, 0, 1, 9, 9), Array.prototype.reverse.call(like)]);
show('fill and with', [[1, 2, 3, 4].fill(0, 1), [1, 2, 3, 4].fill(0, 1, 2, 3, 4), [1, 2, 3].with(0, 9, 8, 7, 6)]);
show('Array.from', [Array.from([1, 2]), Array.from([1, 2], function (x) { return x * this.m; }, { m: 3 }), Array.from({ length: 2 }, function (_, i) { return i; }, null, 1, 2)]);
var dv = new DataView(new ArrayBuffer(8));
dv.setInt32(0, 258); dv.setInt16(4, -2, true, 1, 2);
show('DataView', [dv.getInt32(0), dv.getInt16(4, true), dv.getInt16(4), dv.getUint8(0, 1, 2, 3, 4), err(function () { return dv.getInt8(); }), err(function () { return dv.getInt32(6); })]);
var ta = new Int8Array([5, 6, 7, 6]);
show('typed search', [ta.indexOf(6), ta.indexOf(6, 2), ta.lastIndexOf(6), ta.lastIndexOf(6, 2), ta.includes(7, -1), ta.includes(), ta.every(function (x) { return x > this.min; }, { min: 4 }), ta.reduce(function (p, x) { return p + x; }), ta.reduceRight(function (p, x) { return p + x; }, 1)]);
show('string predicates', ['abcdef'.includes('cd'), 'abcdef'.includes('cd', 3), 'abcdef'.startsWith('b', 1, 9, 9), 'abcdef'.endsWith('c', 3), 'ab'.padStart(5), 'ab'.padStart(5, 'xy', 1, 2), 'ab'.padEnd(4, '-')]);
var m = new Map([[1, 'a']]), st = new Set([1]);
show('collections', [m.has(1), m.has(), m.has(1, 2, 3, 4, 5), st.has(1), st.delete(1, 2), m.delete(2), (function () { var seen = []; m.forEach(function (v, k) { seen.push(this.p + k + v); }, { p: '>' }, 1, 2, 3); return seen; })()]);
show('errors', [new Error('m').message, new Error('m', { cause: 1 }).cause, new TypeError('t', { cause: 'c' }, 1, 2, 3).cause, 'cause' in new RangeError('r', {}), new Error().message, Error('x', 5).message]);
class MyArray extends Array {}
var mine = MyArray.from([1, 2, 3]);
show('subclass species', [mine.slice(1) instanceof MyArray, mine.map(function (x) { return x; }) instanceof MyArray, [1, 2].slice(1) instanceof MyArray]);
var own = [1, 2, 3]; own.constructor = MyArray;
show('own constructor', own.slice(1) instanceof MyArray);
var savedSpecies = Object.getOwnPropertyDescriptor(Array, Symbol.species);
Object.defineProperty(Array, Symbol.species, { get: function () { return MyArray; }, configurable: true });
show('patched species getter', [[1, 2].slice(1) instanceof MyArray, [1, 2].map(function (x) { return x; }) instanceof MyArray, [[1], 2].flat() instanceof MyArray]);
Object.defineProperty(Array, Symbol.species, savedSpecies);
show('restored species', [[1, 2].slice(1) instanceof MyArray, [1, 2].slice(1) instanceof Array]);
var savedConstructor = Array.prototype.constructor;
Array.prototype.constructor = MyArray;
show('patched prototype constructor', [[1, 2].slice(1) instanceof MyArray, [1, 2].filter(Boolean) instanceof MyArray]);
Array.prototype.constructor = savedConstructor;
show('restored constructor', [[1, 2].slice(1) instanceof MyArray, [1, 2].slice(1).length]);
delete Array.prototype.constructor;
show('deleted constructor', err(function () { return [1, 2].slice(1).constructor === Object; }));
Array.prototype.constructor = savedConstructor;
show('final', [[3, 2, 1].slice(0, 2), [3, 2, 1].map(function (x) { return -x; })]);
var buffer = new ArrayBuffer(16);
show('typed constructors', [Array.from(new Int8Array(3)), Array.from(new Uint16Array([1, 2, 3])), new Int32Array(buffer, 4).length, new Int32Array(buffer, 4, 2).length, new Int32Array(buffer, 4, undefined).length, new Float64Array(buffer, 8, 1, 9, 9).length, err(function () { return new Int32Array(buffer, 3); }), err(function () { return Int8Array(2); })]);
var sab = typeof SharedArrayBuffer === 'function' ? new SharedArrayBuffer(8) : null;
show('shared views', sab ? [new Int16Array(sab, 2).length, new Int16Array(sab, 2, 1).length] : 'none');
var target = {};
show('defineProperty', [Object.defineProperty(target, 'x', { value: 1, enumerable: true }) === target, target.x, Reflect.defineProperty(target, 'y', { get: function () { return 2; } }), target.y, err(function () { return Object.defineProperty(target, 'z'); }), err(function () { return Object.defineProperty(1, 'z', {}); }), Object.defineProperty(target, 'w', { value: 3 }, 1, 2, 3).w]);
function* naturals() { var n = 0; while (true) yield n++; }
show('iterator take/drop', [Array.from(naturals().take(3)), Array.from(naturals().drop(2).take(2)), err(function () { return naturals().take(-1); }), err(function () { return naturals().take(NaN); })]);
