// Typed-array element reads and writes through the fixed-length fast paths
// (src/linear_buffers.rs element_paths) and their fallbacks: every kind on
// byte, wide and linear storage, conversions, out-of-range indices,
// detached and resizable buffers.
var out = [];
function run(buf) {
  var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array];
  for (var k = 0; k < kinds.length; k++) {
    var K = kinds[k];
    var a = buf ? new K(buf, 8, 6) : new K(6);
    var vals = [1, -1, 255.7, 256, -129, 3.5, 1e10, NaN, -0, Infinity];
    for (var j = 0; j < vals.length; j++) { a[j % 6] = vals[j]; out.push(a[j % 6]); }
    out.push(a[6], a[-1], a[1.5], a['2'], a.length);
    var s = 0; for (var i = 0; i < 6; i++) s += a[i] | 0; out.push(s);
  }
}
run(null); run(new ArrayBuffer(64)); run(new ArrayBuffer(1 << 19));
var big = new Int32Array(new ArrayBuffer(1 << 20)); for (var i = 0; i < 1000; i++) big[i] = i * 7; var t = 0; for (i = 0; i < 1000; i++) t = (t + big[i]) | 0; out.push(t);
var u16 = new Uint16Array(new ArrayBuffer(1 << 20)); u16[3] = 70000; u16[4] = -1; out.push(u16[3], u16[4]);
var i16 = new Int16Array(u16.buffer); out.push(i16[4], i16[3]);
var f16 = typeof Float16Array === 'function' ? new Float16Array(4) : null; if (f16) { f16[1] = 1.5; out.push(f16[1]); }
var small = new ArrayBuffer(16), view = new Uint8Array(small); view[1] = 9;
var moved = small.transfer(); out.push(view[1], view.length, new Uint8Array(moved)[1]);
var large = new ArrayBuffer(1 << 19), linear = new Int32Array(large); linear[2] = 77;
var moved2 = large.transfer(); out.push(linear[2], new Int32Array(moved2)[2]);
var growing = new ArrayBuffer(8, { maxByteLength: 64 }), tracking = new Uint8Array(growing), fixed = new Uint8Array(growing, 0, 4);
growing.resize(32); tracking[20] = 5; fixed[3] = 6; out.push(tracking[20], fixed[3], tracking.length);
growing.resize(2); out.push(fixed[3], tracking[1], tracking.length);
(typeof print === 'function' ? print : console.log)(out.map(function (v) { return Object.is(v, -0) ? '-0' : String(v); }).join(','));
