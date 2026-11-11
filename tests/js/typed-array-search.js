// indexOf, lastIndexOf and includes on every integer typed array kind:
// values in and out of each kind's range, fractions, -0, NaN, fromIndex.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array];
var probes = [0, -0, 1, -1, 127, 128, 255, 256, -129, 65535, -32769, 2147483647, 4294967295, -2147483648, 0.5, NaN, 1e10, -Infinity];
kinds.forEach(function (K) {
  var a = new K([0, 1, -1, 127, 128, 255, 256, -129, 65535, -32769, 2147483647, 4294967295, 1, 0.5]);
  show(K.name + ' indexOf', probes.map(function (p) { return a.indexOf(p); }));
  show(K.name + ' lastIndexOf', probes.map(function (p) { return a.lastIndexOf(p); }));
  show(K.name + ' includes', probes.map(function (p) { return a.includes(p); }));
  show(K.name + ' fromIndex', [a.indexOf(1, 2), a.indexOf(1, -3), a.lastIndexOf(1, 5), a.lastIndexOf(1, -20), a.indexOf(1, 100), a.includes(0, 1)]);
  var view = new K(a.buffer, K.BYTES_PER_ELEMENT * 2, 4);
  show(K.name + ' offset view', [view.indexOf(view[1]), view.lastIndexOf(view[0]), view.includes(1)]);
});
var big = new BigInt64Array([1n, -1n, 5n]);
show('bigint', [big.indexOf(-1n), big.includes(5n), big.indexOf(1)]);
