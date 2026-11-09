// Fused `element | 0` reads must keep the same low bits in GC and linear storage.
function equal(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
function indexed(a, k) { return a[+k] | 0; }
function keyed(a, k) { return a[k] | 0; }
function check(a, expected, label) {
  for (var i = 0; i < expected.length; i++) {
    equal(indexed(a, i), expected[i], label + ' index ' + i);
    equal(keyed(a, i), expected[i], label + ' key ' + i);
    equal(keyed(a, '' + i), expected[i], label + ' string ' + i);
  }
  equal(indexed(a, -0), expected[0], label + ' negative zero');
  var invalid = [-1, 0.5, NaN, Infinity, -Infinity, 2147483647, 2147483648, 4294967296, 1e30];
  for (var j = 0; j < invalid.length; j++) {
    equal(indexed(a, invalid[j]), 0, label + ' invalid ' + j);
    equal(keyed(a, invalid[j]), 0, label + ' invalid key ' + j);
  }
  equal(indexed(a, a.length), 0, label + ' length');
}
var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array];
var values = [0, -1, 127, 128, 255, 256, 32767, 32768, 65535, 65536, 2147483647, 2147483648, 4294967295];
var expected = [
 [0,-1,127,-128,-1,0,-1,0,-1,0,-1,0,-1],
 [0,255,127,128,255,0,255,0,255,0,255,0,255],
 [0,0,127,128,255,255,255,255,255,255,255,255,255],
 [0,-1,127,128,255,256,32767,-32768,-1,0,-1,0,-1],
 [0,65535,127,128,255,256,32767,32768,65535,0,65535,0,65535],
 [0,-1,127,128,255,256,32767,32768,65535,65536,2147483647,-2147483648,-1],
 [0,-1,127,128,255,256,32767,32768,65535,65536,2147483647,-2147483648,-1]
];
for (var kind = 0; kind < kinds.length; kind++) {
  var C = kinds[kind];
  for (var large = 0; large < 2; large++) {
    var a = new C(large ? 300000 : values.length + 4);
    var sub = a.subarray(2, 2 + values.length);
    for (var i = 0; i < values.length; i++) sub[i] = values[i];
    check(sub, expected[kind], 'kind ' + kind + ' large ' + large);
    // Force alternate backing representations without changing the view.
    new Uint8Array(a.buffer)[0] = 19;
    check(sub, expected[kind], 'reinterpreted ' + kind + ' large ' + large);
  }
  var buffer = new ArrayBuffer((values.length + 4) * C.BYTES_PER_ELEMENT, {maxByteLength: 256});
  var fixed = new C(buffer, 2 * C.BYTES_PER_ELEMENT, values.length);
  var tracking = new C(buffer, 2 * C.BYTES_PER_ELEMENT);
  for (var i = 0; i < values.length; i++) fixed[i] = values[i];
  check(fixed, expected[kind], 'resizable fixed ' + kind);
  buffer.resize(5 * C.BYTES_PER_ELEMENT);
  equal(indexed(fixed, 1), 0, 'partially out of bounds fixed');
  equal(fixed.length, 0, 'out of bounds fixed length');
  equal(tracking.length, 3, 'short tracking length');
  equal(indexed(tracking, 1), expected[kind][1], 'short tracking');
  buffer.resize(2 * C.BYTES_PER_ELEMENT);
  equal(indexed(fixed, 0), 0, 'out of bounds fixed');
  equal(indexed(tracking, 0), 0, 'empty tracking');
  equal(tracking.length, 0, 'empty tracking length');
  buffer.resize((values.length + 4) * C.BYTES_PER_ELEMENT);
  equal(indexed(fixed, 1), 0, 'regrown fixed');
  equal(indexed(tracking, 1), 0, 'regrown tracking');
  equal(fixed.length, values.length, 'regrown fixed length');
  equal(tracking.length, values.length + 2, 'regrown tracking length');
  if (typeof buffer.transfer === 'function') {
    buffer.transfer();
    equal(indexed(fixed, 0), 0, 'detached');
    equal(fixed.length, 0, 'detached fixed length');
    equal(tracking.length, 0, 'detached tracking length');
  }
}
// Cached ownership must preserve buffer identity, aliasing, and shared views.
function numberRead(a, k) { return +a[+k]; }
function numberStore(a, k, v) { a[+k] = +v; return +a[+k]; }
var buffers = [new ArrayBuffer(64)];
if (typeof SharedArrayBuffer === 'function') buffers.push(new SharedArrayBuffer(64));
for (var b = 0; b < buffers.length; b++) {
  var buffer = buffers[b];
  var words = new Uint32Array(buffer);
  var floats = new Float64Array(buffer);
  var data = new DataView(buffer);
  equal(words.buffer === buffer, true, 'word buffer identity');
  equal(data.buffer === buffer, true, 'DataView buffer identity');
  data.setUint32(16, 4294967295, true);
  equal(indexed(words, 4), -1, 'DataView write aliases integer read');
  equal(numberRead(words, 4), 4294967295, 'unsigned read aliases DataView');
  equal(numberStore(floats, 0, 1.25), 1.25, 'float store and read');
  equal(data.getFloat64(0, true), 1.25, 'float write aliases DataView');
}
if (typeof SharedArrayBuffer === 'function') {
  var growable = new SharedArrayBuffer(8, {maxByteLength: 16});
  var sharedTracking = new Uint8Array(growable);
  var sharedFixed = new Uint8Array(growable, 0, 4);
  equal(sharedTracking.length, 8, 'shared tracking length');
  equal(sharedFixed.length, 4, 'shared fixed length');
  if (typeof growable.grow === 'function') {
    growable.grow(16);
    equal(sharedTracking.length, 16, 'shared grown length');
    equal(sharedFixed.length, 4, 'shared fixed grown length');
  }
}
check(new Float64Array([NaN, Infinity, -Infinity, 1.9, -1.9, 4294967297]), [0,0,0,1,-1,1], 'float fallback');
var big = new BigInt64Array(1);
var threw = false;
try { indexed(big, 0); } catch (e) { threw = e instanceof TypeError; }
equal(threw, true, 'BigInt mix');
print('typedarray-int32-gc-reads ok');
