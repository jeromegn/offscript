// Exercise the split element reader's Array/Object dispatch and general fallback.
function same(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual));
}
function twice(a, i) { return a[i] * 2; }
function plus(a, i) { return a[i] + 1; }
var dense = [1, 2.5, -0, NaN];
same(twice(dense, -0), 2, 'negative zero index');
same(twice(dense, 2), -0, 'negative zero value');
same(twice(dense, 3), NaN, 'NaN value');
var mixed = [true, undefined, null, '4', {valueOf: function() { return 5; }}];
for (var i = 0; i < mixed.length; i++) same(twice(mixed, i), [2, NaN, 0, 8, 10][i], 'mixed ' + i);
same(plus(mixed, 3), '41', 'string addition');
var reads = 0;
var sparse = [1, , 3];
var proto = Object.create(Array.prototype);
Object.defineProperty(proto, '1', {get: function() { reads++; return 7; }});
Object.setPrototypeOf(sparse, proto);
same(twice(sparse, 1), 14, 'prototype hole getter');
same(reads, 1, 'getter exactly once');
var keys = [-1, 0.5, NaN, Infinity, -Infinity, 2147483647, 2147483648,
  4294967295, 4294967296, -2147483648, -0.5, 1e300, -1e300];
var object = {};
for (var j = 0; j < keys.length; j++) {
  if (j < 5) dense[keys[j]] = j + 10;
  object[keys[j]] = j + 20;
  same(twice(dense, keys[j]), j < 5 ? (j + 10) * 2 : NaN, 'Array named numeric key ' + j);
  same(twice(object, keys[j]), (j + 20) * 2, 'Object numeric key ' + j);
}
var views = [new Uint8Array([9]), new Int32Array([-3]), new Float64Array([NaN])];
function put(a, i, n) { a[i] = n * 2; return a[0]; }
for (var k = 0; k < views.length; k++) {
  same(twice(views[k], 0), [18, -6, NaN][k], 'typed element ' + k);
  for (var n = 0; n < keys.length; n++) {
    same(twice(views[k], keys[n]), NaN, 'invalid typed index');
    same(put(views[k], keys[n], 4), [9, -3, NaN][k], 'invalid store leaves element zero');
  }
}
function big(a, i) { return a[i] + 1n; }
same(big(new BigInt64Array([3n]), 0), 4n, 'BigInt fallback');
function argument(a) { return twice(arguments, 0); }
same(argument(6), 12, 'arguments fallback');
same(twice('7', 0), 14, 'string fallback');
var data = new DataView(new ArrayBuffer(8));
data[0] = 11;
same(twice(data, 0), 22, 'DataView ordinary property');
// Large linear views use the same split representation for NaN and -0.
var largeFloat = new Float64Array(65536);
largeFloat[0] = NaN;
largeFloat[1] = -0;
same(twice(largeFloat, 0), NaN, 'large Float64 NaN');
same(twice(largeFloat, 1), -0, 'large Float64 negative zero');
var largeSingle = new Float32Array(131072);
largeSingle[0] = NaN;
same(twice(largeSingle, 0), NaN, 'large Float32 NaN');
var offsetView = new Int32Array(new ArrayBuffer(1 << 20), 16, 65536);
offsetView[0] = -7;
same(twice(offsetView, 0), -14, 'large offset view');
same(twice(offsetView, 65536), NaN, 'logical bounds within a larger buffer');
var moved = offsetView.buffer.transfer();
same(twice(offsetView, 0), NaN, 'detached linear view');
same(new Int32Array(moved)[4], -7, 'transfer preserves linear bytes');
