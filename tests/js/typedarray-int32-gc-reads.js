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
  buffer.resize(2 * C.BYTES_PER_ELEMENT);
  equal(indexed(fixed, 0), 0, 'out of bounds fixed');
  equal(indexed(tracking, 0), 0, 'empty tracking');
  buffer.resize((values.length + 4) * C.BYTES_PER_ELEMENT);
  equal(indexed(fixed, 1), 0, 'regrown fixed');
  equal(indexed(tracking, 1), 0, 'regrown tracking');
  if (typeof buffer.transfer === 'function') {
    buffer.transfer();
    equal(indexed(fixed, 0), 0, 'detached');
  }
}
check(new Float64Array([NaN, Infinity, -Infinity, 1.9, -1.9, 4294967297]), [0,0,0,1,-1,1], 'float fallback');
var big = new BigInt64Array(1);
var threw = false;
try { indexed(big, 0); } catch (e) { threw = e instanceof TypeError; }
equal(threw, true, 'BigInt mix');
print('typedarray-int32-gc-reads ok');
