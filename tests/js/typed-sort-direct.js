// Typed-array default sort over each kind's own storage: counting sort for
// 8-bit kinds, radix sorts for 16- and 32-bit kinds, on views at offsets,
// in place and through toSorted, against node.
function seq(n, f) { var out = []; for (var i = 0; i < n; i++) out.push(f(i)); return out; }
function show(label, a) { console.log(label + ': ' + Array.from(a, function (x) { return Object.is(x, -0) ? '-0' : String(x); }).join(',')); }
var mixed = seq(70, function (i) { return ((i * 7919) % 513) - 256; });
var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array];
kinds.forEach(function (K) {
  var a = new K(mixed);
  show(K.name + ' sort', a.slice().sort());
  show(K.name + ' toSorted', a.toSorted());
  var buffer = new ArrayBuffer(K.BYTES_PER_ELEMENT * 40);
  var view = new K(buffer, K.BYTES_PER_ELEMENT * 4, 20);
  view.set(mixed.slice(0, 20));
  view.sort();
  show(K.name + ' offset view', new K(buffer));
});
var wide = [2147483647, -2147483648, 0, -1, 1, 65536, -65536, 16777216, -16777217, 255, 256, -255];
show('Int32 extremes', new Int32Array(wide).sort());
show('Uint32 extremes', new Uint32Array(wide).sort());
show('Int16 extremes', new Int16Array([32767, -32768, 0, -1, 1, 256, -256, 255]).sort());
show('Uint16 extremes', new Uint16Array([65535, 0, 1, 256, 255, 32768, 32767]).sort());
show('Float32 specials', new Float32Array([NaN, -0, 0, Infinity, -Infinity, 1.5, -1.5, 3.4e38, -3.4e38, 1e-45, -1e-45, NaN, 0.1]).sort());
show('Float32 toSorted', new Float32Array([3, -0, NaN, 0, -3]).toSorted());
show('single and empty', [Array.from(new Int8Array([5]).sort()), Array.from(new Uint16Array(0).sort())].join('|').split(''));
var big = new Int16Array(5000); for (var i = 0; i < big.length; i++) big[i] = (i * 2654435761) >> 7;
var sorted = big.slice().sort(), ok = true;
for (var j = 1; j < sorted.length; j++) if (sorted[j - 1] > sorted[j]) ok = false;
console.log('large Int16 ordered: ' + ok + ' first ' + sorted[0] + ' last ' + sorted[sorted.length - 1]);
show('Float64 specials', new Float64Array([NaN, -0, 0, Infinity, -Infinity, 1.5, -1.5, 1.7976931348623157e308, -5e-324, 5e-324, -NaN, 0.1]).sort());
show('Float64 mixed', new Float64Array(mixed.map(function (x) { return x / 7; })).toSorted());
var bigs = mixed.map(function (x) { return BigInt(x) * 12345678901n; });
show('BigInt64', new BigInt64Array(bigs).sort());
show('BigUint64', new BigUint64Array(bigs).sort());
var fb = new ArrayBuffer(8 * 12); var fv = new Float64Array(fb, 16, 8); fv.set([3, -1, NaN, 2, -0, 0, 9, -9]); fv.sort(); show('Float64 offset view', new Float64Array(fb));
var s8 = new Int8Array(100); s8[70] = -56; s8[90] = -56;
var u8 = new Uint8Array(100); u8[33] = 200; u8[66] = 200;
console.log('byte search: ' + [s8.indexOf(-56), s8.indexOf(-56, 71), s8.includes(200), u8.indexOf(200), u8.indexOf(200, 34), u8.includes(-56 & 255), u8.indexOf(0, 99), u8.indexOf(0, 100), new Uint8ClampedArray([1, 2, 255]).indexOf(255), u8.subarray(40).indexOf(200)].join());
var arrays = [[3, 1, 2], ['b', 'a', 'c'], [3, , 1], [{ k: 2 }, { k: 1 }], [1, undefined, -1]];
console.log('toSorted: ' + JSON.stringify(arrays.map(function (a) { return a.toSorted(a[0] && a[0].k ? function (p, q) { return p.k - q.k; } : undefined); })));
console.log('toSorted errors: ' + [(function () { try { [1].toSorted(1); } catch (e) { return e.constructor.name; } })(), Array.prototype.toSorted.call({ length: 2, 0: 'b', 1: 'a' }).join()]);
