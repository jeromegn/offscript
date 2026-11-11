// Multi-byte views of byte storage (a small `new ArrayBuffer` read through
// another kind): first and last elements of an offset view, out of range and
// inexact indices, reads that feed arithmetic, stores with every conversion;
// fixed-length views over a resizable buffer that shrinks and grows again;
// views of a transferred (detached) buffer. Then DataViews over a large
// (linear) buffer in both byte orders.
var kinds = [Int16Array, Uint16Array, Float16Array, Int32Array, Uint32Array, Float32Array, Float64Array];
function readAt(v, j) { return v[j]; }
function arithmeticAt(v, j) { return v[j] * 2 + 1; }
function writeAt(v, j, x) { v[j] = x; }
function show(x) { return Object.is(x, -0) ? '-0' : String(x); }
var values = [-1.5, 300.7, 1e10, -0, NaN, 65504.6, 2.5, -129, 4294967297.5, 1 / 3, -32769, 70000];
kinds.forEach(function (K) {
  var buffer = new ArrayBuffer(128), bytes = new Uint8Array(buffer);
  for (var i = 0; i < 128; i++) bytes[i] = (i * 53 + 7) & 255;
  var v = new K(buffer, 16, 6), last = v.length - 1, seen = [];
  for (var pass = 0; pass < 3; pass++) {
    seen.push(readAt(v, 0), readAt(v, last), readAt(v, last + 1), readAt(v, -1), readAt(v, 1.5), arithmeticAt(v, 1), arithmeticAt(v, 9));
    values.forEach(function (x) { writeAt(v, 0, x); writeAt(v, last, x); seen.push(readAt(v, 0), readAt(v, last)); });
    writeAt(v, last + 1, 1); writeAt(v, -1, 1); writeAt(v, 0.5, 1);
  }
  seen.push(Object.keys(v).length, Array.from(bytes.subarray(14, 18 + 6 * K.BYTES_PER_ELEMENT)).join(':'));
  console.log(K.name, seen.map(show).join(','));
  var resizable = new ArrayBuffer(64, { maxByteLength: 128 }), fixed = new K(resizable, 8, 4);
  writeAt(fixed, 3, 7);
  var before = readAt(fixed, 3);
  resizable.resize(16);
  writeAt(fixed, 0, 9);
  console.log(K.name, 'shrunk', before, readAt(fixed, 0), readAt(fixed, 3), fixed.length, arithmeticAt(fixed, 0));
  resizable.resize(64);
  writeAt(fixed, 1, 11);
  console.log(K.name, 'regrown', readAt(fixed, 0), readAt(fixed, 1), readAt(fixed, 3), fixed.length);
  var kept = new K(buffer, 0, 2);
  buffer.transfer();
  writeAt(kept, 0, 5);
  console.log(K.name, 'detached', readAt(kept, 0), kept.length, arithmeticAt(kept, 0), 0 in kept);
});
var big = new ArrayBuffer(1 << 20), view = new DataView(big, 1000, 4096), out = [];
for (var j = 0; j < 8; j++) {
  view.setUint32(j * 4, 0x01020304 * (j + 1)); view.setInt16(100 + j * 2, -3 - j, true);
  view.setFloat64(200 + j * 8, -j - 0.25); view.setFloat32(300 + j * 4, j / 3, true);
  view.setInt8(400 + j, -j); view.setUint16(500 + j * 2, 60000 + j); view.setInt32(600 + j * 4, -70000 * j);
  out.push(view.getUint32(j * 4), view.getUint32(j * 4, true), view.getInt16(100 + j * 2, true), view.getInt16(100 + j * 2),
    view.getUint16(100 + j * 2, true), view.getFloat64(200 + j * 8), view.getFloat64(200 + j * 8, true),
    view.getFloat32(300 + j * 4, true), view.getInt8(400 + j), view.getUint8(400 + j), view.getUint16(500 + j * 2),
    view.getInt32(600 + j * 4), view.getUint32(600 + j * 4, true));
}
console.log('linear dataview', out.join(','));
[4093, 4096, -1, 2.5].forEach(function (j) {
  try { console.log('get', j, view.getInt32(j)); } catch (e) { console.log('get', j, e.name); }
  try { view.setFloat64(j, 1); console.log('set', j); } catch (e) { console.log('set', j, e.name); }
});
console.log('bytes', Array.from(new Uint8Array(big, 1000, 16)).join(':'));
big.transfer();
try { view.getUint32(0); } catch (e) { console.log('detached get', e.name); }
try { view.setUint32(0, 1); } catch (e) { console.log('detached set', e.name); }
