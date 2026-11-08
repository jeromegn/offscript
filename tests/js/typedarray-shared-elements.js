// Element reads and writes of SharedArrayBuffer views and of multi-byte
// views over small (byte-storage) ArrayBuffers, through the numeric element
// paths (reads feeding arithmetic, numeric indices in loops), plus division
// results kept as unboxed pairs.
function check(c, m) { if (!c) throw new Error(m); }
function same(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }

function sum(view, n) {
  var t = 0;
  for (var j = 0; j < n; j++) t += view[j] / 2;
  return t;
}
function fill(view, n, f) {
  for (var j = 0; j < n; j++) view[j] = f(j);
}
function dot(u, v, n) {
  let t = 0;
  for (let j = 0; j < n; j++) t += u[j] * v[j];
  return t;
}

// Float64Array views of one SharedArrayBuffer at offsets.
var sab = new SharedArrayBuffer(3 * 8 * 5);
var u = new Float64Array(sab, 0, 5);
var v = new Float64Array(sab, 40, 5);
var w = new Float64Array(sab, 80);
fill(u, 5, function (j) { return j + 0.5; });
fill(v, 5, function (j) { return -j; });
same(sum(u, 5), 6.25, 'shared f64 sum');
same(dot(u, v, 5), -35, 'shared f64 dot');
same(sum(u, 6), NaN, 'shared f64 out of range reads undefined');
same(u[5], undefined, 'shared f64 index past length');
same(u[-1], undefined, 'shared f64 negative index');
same(u[1.5], undefined, 'shared f64 fractional index');
u[5] = 9; same(v[0], -0, 'shared f64 write past length is ignored');
w[4] = 2.25; same(new Float64Array(sab)[14], 2.25, 'shared f64 aliasing');
same(new Uint8Array(sab, 0, 8)[7], 63, 'shared f64 bytes are little-endian');
same(sum(w, 5), 1.125, 'shared f64 untouched elements are zero');

// Every non-BigInt kind on shared memory: conversion, sign extension.
var raw = new SharedArrayBuffer(64);
var kinds = [
  [Int8Array, [200, -1, 127], [-56, -1, 127]],
  [Uint8Array, [-1, 256, 3.7], [255, 0, 3]],
  [Uint8ClampedArray, [300, -5, 2.5], [255, 0, 2]],
  [Int16Array, [40000, -2, 7], [-25536, -2, 7]],
  [Uint16Array, [-1, 65537, 9], [65535, 1, 9]],
  [Int32Array, [4294967295, -7, 2147483648], [-1, -7, -2147483648]],
  [Uint32Array, [-1, 5, 4294967296], [4294967295, 5, 0]],
  [Float32Array, [0.1, -0, 1e40], [Math.fround(0.1), -0, Infinity]],
  [Float64Array, [0.1, -0, NaN], [0.1, -0, NaN]],
];
for (var k = 0; k < kinds.length; k++) {
  var Kind = kinds[k][0];
  var view = new Kind(raw, 8, 3);
  fill(view, 3, function (j) { return kinds[k][1][j]; });
  for (var j = 0; j < 3; j++) {
    same(view[j], kinds[k][2][j], Kind.name + ' shared element ' + j);
    same(view[j] * 1, kinds[k][2][j], Kind.name + ' shared element ' + j + ' in arithmetic');
  }
  same(view[3], undefined, Kind.name + ' shared past length');
  view[3] = 1;
  same(new Kind(raw)[(8 / Kind.BYTES_PER_ELEMENT) + 3], 0, Kind.name + ' shared write past length ignored');
  new Uint8Array(raw).fill(0);
}

// A growable SharedArrayBuffer: a length-tracking view sees growth, a
// fixed-length one keeps its length.
if (typeof SharedArrayBuffer.prototype.grow === 'function') {
  var growable = new SharedArrayBuffer(16, { maxByteLength: 64 });
  var tracking = new Float64Array(growable);
  var fixed = new Float64Array(growable, 0, 2);
  var ints = new Int32Array(growable);
  same(tracking.length, 2, 'growable length before');
  same(sum(tracking, 3), NaN, 'growable read past the end');
  growable.grow(40);
  same(tracking.length, 5, 'growable length after');
  fill(tracking, 5, function (j) { return j * 4; });
  same(sum(tracking, 5), 20, 'growable tracking sum');
  same(sum(fixed, 2), 2, 'growable fixed-length sum');
  same(fixed[2], undefined, 'growable fixed-length past length');
  same(ints[9], 1076887552, 'growable int32 tracking view');
  same(ints[10], undefined, 'growable int32 past the end');
}

// Multi-byte views over a small ArrayBuffer (byte storage).
var small = new ArrayBuffer(48);
var f64 = new Float64Array(small, 8, 4);
var i16 = new Int16Array(small, 40);
var f32 = new Float32Array(small, 0, 2);
fill(f64, 4, function (j) { return j - 1.25; });
same(sum(f64, 4), 0.5, 'byte-storage f64 sum');
same(dot(f64, f64, 4), 5.25, 'byte-storage f64 dot');
same(f64[4], undefined, 'byte-storage f64 past length');
f64[4] = 1; same(i16[0], 0, 'byte-storage f64 write past length ignored');
fill(i16, 4, function (j) { return 32767 + j; });
same(i16[1] + i16[3], -32768 + -32766, 'byte-storage int16 wraps');
fill(f32, 2, function (j) { return 0.1 * (j + 1); });
same(f32[1], Math.fround(0.2), 'byte-storage f32');
same(new Uint8Array(small)[1], 204, 'byte-storage aliasing');

// A resizable ArrayBuffer: a fixed-length view goes out of bounds.
if (typeof ArrayBuffer.prototype.resize === 'function') {
  var resizable = new ArrayBuffer(32, { maxByteLength: 64 });
  var fixedView = new Float64Array(resizable, 8, 2);
  fill(fixedView, 2, function (j) { return j + 1; });
  same(sum(fixedView, 2), 1.5, 'resizable in bounds');
  resizable.resize(16);
  same(fixedView[0], undefined, 'resizable out of bounds read');
  fixedView[0] = 5;
  resizable.resize(32);
  same(fixedView[0], 1, 'resizable out of bounds write ignored');
}

// Division results as pairs: BigInt quotients and Strings stay exact.
function quotients(a, b, n) {
  var t = 0;
  for (var j = 0; j < n; j++) t += a[j] / b[j];
  return t;
}
same(quotients([1, 3], [2, 4], 2), 1.25, 'number quotients');
same(quotients(['6', 1], [3, '4'], 2), 2.25, 'string operands');
same(quotients([1, 'x'], [1, 1], 2), NaN, 'NaN quotient');
var big = new BigInt64Array(new SharedArrayBuffer(16));
big[0] = 7n; big[1] = -9n;
function bigQuotients(a, b) {
  var t = 0n;
  for (var j = 0; j < 2; j++) t += a[j] / b;
  return t;
}
same(bigQuotients(big, 2n), -1n, 'BigInt quotients');
var mixed = false;
try { quotients([1n], [1], 1); } catch (e) { mixed = e instanceof TypeError; }
check(mixed, 'mixed BigInt division throws TypeError');
var zero = false;
try { bigQuotients(big, 0n); } catch (e) { zero = e instanceof RangeError; }
check(zero, 'BigInt division by zero throws RangeError');
function divideThenConcat(a, b) { var q = a / b; return q + 'x'; }
same(divideThenConcat(1, 4), '0.25x', 'quotient feeds concatenation');
same(divideThenConcat(9n, 2n), '4x', 'BigInt quotient feeds concatenation');
print('ok');
