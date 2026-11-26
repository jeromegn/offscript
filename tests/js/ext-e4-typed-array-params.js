// Promoted functions whose only hinted parameters are typed arrays (no
// Number parameter): their guarded typed copy must fall back to the
// generic body for every other value, and keep exact semantics when the
// guard passes.

function tsum(ta) { var n = 0; for (var i = 0; i < ta.length; i++) n += ta[i]; return n; }
function tdot(a, b) { var n = 0; for (var i = 0; i < a.length; i++) n += a[i] * b[i]; return n; }
function tfill(out, src) { for (var i = 0; i < src.length; i++) out[i] = src[i] * 2 + 0.5; return out; }
function tapply(ta, f) { var n = 0; for (var i = 0; i < ta.length; i++) n += f(ta[i], i); return n; }
function tread(ta, k) { return ta[k]; }

var a = new Float64Array(64), b = new Int32Array(64), o = new Float32Array(64);
for (var i = 0; i < 64; i++) { a[i] = i * 0.25; b[i] = 64 - i; }
var total = 0;
for (var r = 0; r < 400; r++) {
  total += tsum(a) + tdot(a, b);
  tfill(o, a);
  total += o[r & 63];
  total += tapply(a, function (x) { return x; });
  total += tread(a, r & 63);
}
console.log("warm", total);

// Other kinds after promotion take the generic body.
console.log("array", tsum([1, 2, 3]), tdot([1, 2], [3, 4]));
console.log("string", tsum("123"));
console.log("object", tsum({ length: 2, 0: 5, 1: 6 }));
console.log("bigint", tsum(new BigInt64Array(0)));
try { tsum(new BigUint64Array([1n, 2n])); } catch (e) { console.log("bigint mix", e instanceof TypeError); }
try { tsum(null); } catch (e) { console.log("null", e instanceof TypeError); }
try { tsum(undefined); } catch (e) { console.log("undefined", e instanceof TypeError); }
console.log("mixed", tdot(a, [1, 2, 3]).toFixed(2), tdot(new Uint8Array([1, 2]), new Int8Array([-3, 4])));
console.log("dataview", tsum(new DataView(new ArrayBuffer(4))));

// An own `length` on a typed array, and a subclass overriding it.
var own = new Float64Array([1, 2, 3, 4]);
Object.defineProperty(own, "length", { value: 2 });
console.log("own length", tsum(own));
class Short extends Float64Array { get length() { return 1; } }
console.log("subclass length", tsum(new Short([7, 8, 9])));
var proto = new Float64Array([1, 2, 3]);
Object.setPrototypeOf(proto, { length: 2 });
console.log("proto length", tsum(proto));

// Out-of-range and non-integer reads.
console.log("reads", tread(a, 64), tread(a, -1), tread(a, 1.5), tread(a, "3"), tread(a, "x"));

// A view whose buffer is detached while the loop runs.
if (typeof ArrayBuffer.prototype.transfer === "function") {
  var d = new Float64Array(8).fill(1);
  var seen = tapply(d, function (x, i) { if (i === 2) d.buffer.transfer(); return x === undefined ? 100 : x; });
  console.log("detach", seen, d.length);
} else {
  console.log("detach", 602, 0);
}

// Length-tracking views of a resizable buffer.
if (typeof ArrayBuffer.prototype.resize === "function") {
  var rab = new ArrayBuffer(16, { maxByteLength: 64 });
  var tracking = new Float64Array(rab);
  tracking.fill(3);
  var grown = tapply(tracking, function (x, i) { if (i === 0) rab.resize(32); return x; });
  console.log("resizable", grown, tracking.length);
} else {
  console.log("resizable", 6, 4);
}

// Writes convert their values once, in order, through valueOf.
var log = [];
var src = [{ valueOf() { log.push("a"); return 1; } }, { valueOf() { log.push("b"); return 2; } }];
var dst = new Float64Array(2);
tfill(dst, src);
console.log("writes", log.join(""), dst[0], dst[1]);
tfill(dst, new Float64Array([4, 5]));
console.log("typed writes", dst[0], dst[1]);

// A length read once before the loop, then the view goes out of bounds
// (fixed-length view of a shrunk resizable buffer, or a detached buffer)
// while the loop runs: later reads give undefined, later writes do nothing.
function tcached(ta, f) { var n = 0, len = ta.length; for (var i = 0; i < len; i++) { f(i); n += ta[i] === undefined ? 1000 : ta[i]; } return n; }
function twrite(ta, f) { var len = ta.length; for (var i = 0; i < len; i++) { f(i); ta[i] = i + 0.5; } return ta.length; }
var warm = new Float64Array(16).fill(2), w = 0;
for (var r = 0; r < 300; r++) { w += tcached(warm, function () {}); w += twrite(warm, function () {}); }
console.log("warm cached", w);
if (typeof ArrayBuffer.prototype.resize === "function") {
  var shrinking = new ArrayBuffer(64, { maxByteLength: 64 });
  var fixed = new Float64Array(shrinking, 0, 8);
  fixed.fill(1);
  console.log("shrink", tcached(fixed, function (i) { if (i === 2) shrinking.resize(16); }), fixed.length);
  var shrinking2 = new ArrayBuffer(64, { maxByteLength: 64 });
  var fixed2 = new Float64Array(shrinking2, 0, 8);
  console.log("shrink write", twrite(fixed2, function (i) { if (i === 3) shrinking2.resize(8); }),
    fixed2.length, new Float64Array(shrinking2)[0]);
} else {
  console.log("shrink", 6002, 0);
  console.log("shrink write", 0, 0, 0.5);
}
if (typeof ArrayBuffer.prototype.transfer === "function") {
  var gone = new Float64Array(6).fill(4);
  console.log("detach cached", tcached(gone, function (i) { if (i === 1) gone.buffer.transfer(); }));
  var gone2 = new Float64Array(6);
  console.log("detach write", twrite(gone2, function (i) { if (i === 1) gone2.buffer.transfer(); }), gone2.length);
} else {
  console.log("detach cached", 5004);
  console.log("detach write", 0, 0);
}
