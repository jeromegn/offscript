// Array copies: with, toSpliced, flat and Array.from of collections, on
// numeric, mixed and holey arrays, with odd arguments and patched prototypes.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value, function (k, v) { return v === undefined ? 'U' : typeof v === 'number' && Object.is(v, -0) ? '-0' : v; })); }
function err(f) { try { f(); return 'no error'; } catch (e) { return e.constructor.name; } }
var a = [1, 2, 3, 4, 5, 6, 7, 8];
var m = [1, 'b', { c: 3 }, null, undefined, 6];
var h = [1, , 3, , 5];
show('with', [a.with(1, 9), a.with(-1, 'x'), a.with(0.7, -0), m.with(2, 7), h.with(0, 0), a.with(undefined, 1), a.with(NaN, 2), a]);
show('with range', [err(function () { a.with(8, 1); }), err(function () { a.with(-9, 1); }), err(function () { a.with(Infinity, 1); })]);
show('with coercion', a.with({ valueOf: function () { return 2; } }, 'v'));
show('with lengths', [Array.prototype.with.length, Array.prototype.toSpliced.length, Array.prototype.flat.length, Array.prototype.with.name, Array.prototype.toSpliced.name, Array.prototype.flat.name]);
show('toSpliced', [a.toSpliced(2, 1, 9), a.toSpliced(), a.toSpliced(3), a.toSpliced(-2, 1), a.toSpliced(1, 100, 'a', 'b'), a.toSpliced(0, -5, 0), a.toSpliced(undefined, undefined, 7), a.toSpliced(NaN, NaN), a.toSpliced(Infinity, 1, 'end'), a.toSpliced(2, 0, 1.5, 2.5)]);
show('toSpliced mixed and holes', [m.toSpliced(1, 2), h.toSpliced(1, 1), h.toSpliced(0, 0, 'x'), [].toSpliced(0, 0, 1, 2)]);
show('toSpliced coercion', a.toSpliced('2', '3', 'z'));
show('flat', [[[1, 2], [3, 4], [5, [6]]].flat(), [1, [2, [3, [4, [5]]]]].flat(Infinity), [1, [2, [3]]].flat(0), [1, [2, [3]]].flat(-1), [1, [2, [3]]].flat(2), [1, [2, [3]]].flat(1.9), [1, [2, [3]]].flat(NaN), [1, , [2, , 3]].flat(), [[]].flat(), ['ab', [['c']]].flat(undefined)]);
show('flat array-likes stay', [[{ length: 1, 0: 'x' }], 'str'].flat());
show('flat depth coercion', [1, [2, [3]]].flat('2'));
var proxied = new Proxy([7, [8]], {});
show('flat proxy element', [1, proxied].flat(2));
var protoHole = [1, , 3];
Array.prototype[1] = 'P';
show('inherited holes', [protoHole.with(0, 0), protoHole.toSpliced(0, 0), [protoHole].flat()]);
delete Array.prototype[1];
var big = []; for (var i = 0; i < 100; i++) big.push(i % 3 ? i : [i, [i]]);
show('flat big', big.flat().length);
var st = new Set([1, 2, 'three', { four: 4 }]);
show('from set', [Array.from(st), Array.from(new Set()), Array.from(new Map([[1, 'a'], [2, 'b']])), Array.from(new Set([1.5, 2.5])).map(function (x) { return x * 2; })]);
var grown = Array.from(new Set([1, 2, 3])); grown.push(4.5); grown[10] = 'ten';
show('from set result is ordinary', [grown.length, grown[3], grown[10]]);
show('generic receivers', [Array.prototype.with.call({ length: 2, 0: 'a', 1: 'b' }, 1, 'z'), Array.prototype.toSpliced.call({ length: 3, 0: 1, 2: 3 }, 1, 1), Array.prototype.flat.call({ length: 2, 0: [1], 1: 2 })]);
var species = [1, [2]]; species.constructor = function () {}; species.constructor[Symbol.species] = function () { return { length: 0 }; };
show('flat species', Array.isArray(species.flat()));
show('with range message', (function () { try { [1].with(5, 0); } catch (e) { return e instanceof RangeError; } })());
var churn = new Set([1, 2, 3, 4, 5, 6]); churn.delete(2); churn.delete(5); churn.add(7);
var started = churn.values(); started.next();
var mm = new Map([['a', 1], ['b', 2], ['c', 3]]); mm.delete('b'); mm.set('d', 4);
var mid = mm.keys(); mid.next();
show('collections after deletes', [Array.from(churn), [...churn], Array.from(started), started.next(), [...mm.values()], [...mm.keys()], [...mm], Array.from(mid), [...mm.entries()].length]);
var grow = new Set(); for (var g = 0; g < 50; g++) grow.add(g); for (var g = 0; g < 50; g += 3) grow.delete(g);
show('rehashed set', [...grow].join());
