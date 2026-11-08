// Element reads and stores without view hints (the runtime's unhinted
// paths call fs_typedarray_get_f64_fast / _set_f64_fast directly):
// Float64Array over 8-byte storage and over SharedArrayBuffers, integer
// kinds over large (linear) buffers, the inline integer store conversion,
// and assignment expressions whose stored Number is also the result.
function views() {
  var out = [new Float64Array(8), new Int32Array(new ArrayBuffer(1 << 20)), new Uint8Array(16),
    new Int8Array(new ArrayBuffer(1 << 20)), new Uint16Array(new ArrayBuffer(1 << 20)),
    new Uint8ClampedArray(new ArrayBuffer(1 << 20)), new Float32Array(new ArrayBuffer(1 << 20)),
    new Uint32Array(new ArrayBuffer(1 << 20))];
  if (typeof SharedArrayBuffer === "function") {
    var sab = new SharedArrayBuffer(64);
    out.push(new Float64Array(sab), new Float64Array(sab, 8, 3), new Int32Array(sab));
  } else {
    out.push(new Float64Array(8), new Float64Array(new ArrayBuffer(64), 8, 3), new Int32Array(16));
  }
  return out;
}
var values = [1.5, -2.25, 2147483648, -2147483649, 4294967301, 2 ** 53, 1e19, -1e19, 2 ** 63,
  NaN, Infinity, -Infinity, -0, 0.5, -0.5, 255.5, 254.5, 1e-310, 65536 + 7];
var indices = [0, 1, 2, 2.5, -1, -0, 3, 7, 8, 100000, 262143, 262144, 1 << 30, 2 ** 31, NaN];
function put(a, i, v) { return a[i] = v; }
function sum(a, i) { return a[i] + 0.25; }
function get(a, i) { return a[i]; }
var vs = views(), lines = [];
for (var k = 0; k < vs.length; k++) {
  var a = vs[k], row = [a.constructor.name + "/" + a.length];
  for (var n = 0; n < indices.length; n++) {
    var i = indices[n], v = values[(n * 5 + k) % values.length];
    var r = put(a, i, v);
    row.push(String(r) + ":" + String(get(a, i)) + ":" + String(sum(a, i)));
  }
  lines.push(row.join(" "));
}
print(lines.join("\n"));
// Assignment results: one value both stored and used, on every receiver.
var plain = [1, 2, 3], obj = {}, setterLog = [];
var proxyLike = { set 0(v) { setterLog.push(v); } };
var f64 = new Float64Array(4), i32 = new Int32Array(new ArrayBuffer(1 << 20));
var chained = [], acc = 0;
for (var j = 0; j < 4; j++) {
  var x = j * 1.5 + 0.25;
  acc += (plain[j] = x * 2) + (obj[j] = x - 1) + (f64[j] = x / 2) + (i32[j] = x * 3e9);
  proxyLike[0] = x + 1;
  chained.push(f64[j + 1] = i32[j + 2] = x * 1000.75);
}
print([acc, plain.join(","), JSON.stringify(obj), Array.from(f64).join(","), i32[0], i32[1], i32[2], i32[5],
  setterLog.join(","), chained.join(",")].join(" | "));
// Store loop over a linear buffer, read back through arithmetic.
var heap = new Int32Array(new ArrayBuffer(1 << 20)), bytes = new Uint8Array(heap.buffer), h = 0;
for (var q = 0; q < 5000; q++) {
  heap[(q * 13) & 1023] = h + q * 2654435761;
  h = (h + heap[(q * 7) & 1023] + bytes[q & 4095]) | 0;
  bytes[(q & 255) + 8192] = h;
}
print(h + " " + bytes[8192] + " " + heap[0]);
