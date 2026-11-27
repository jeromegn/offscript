// Unit-local typed-array element reads and stores (src/element_reads.rs,
// src/native_ops.rs) and unboxed pair stores (src/numeric_locals.rs). Every
// case runs in a loop that reads a length, in a function called often enough
// to tier up, so the unit's loop helpers and their fallbacks both run.
function show(label, value) { print(label + ': ' + value); }
function same(a, b) { return Object.is(a, b) || (a !== a && b !== b); }
function list(a) {
  var out = [];
  for (var i = 0; i < a.length; i++) out.push(Object.is(a[i], -0) ? '-0' : String(a[i]));
  return out.join(',');
}
var ROUNDS = 40;

// Stores of computed values (a pair local through the assignment's
// temporary), reads into locals, comparisons against elements.
function relax(cost, prev, add) {
  var changed = 0;
  for (var i = 1; i < cost.length; i++) {
    var c = cost[i - 1];
    var total = c + add[i];
    if (prev[i] === undefined || total < cost[i]) {
      cost[i] = total;
      prev[i] = i - 1;
      changed++;
    }
  }
  return changed;
}
var kinds = [Float32Array, Float64Array, Int32Array, Uint32Array, Int8Array, Uint8Array, Uint8ClampedArray, Int16Array];
for (var k = 0; k < kinds.length; k++) {
  var Kind = kinds[k];
  var changed = 0, cost, prev, add;
  for (var r = 0; r < ROUNDS; r++) {
    cost = new Kind(12); prev = new Array(12); add = new Kind(12);
    for (var i = 0; i < 12; i++) { cost[i] = 100 - i * 0.7; add[i] = i * 1.35 - 3; }
    changed += relax(cost, prev, add) + relax(cost, prev, add);
  }
  show(Kind.name + ' relax', changed + ' ' + list(cost) + ' prev ' + prev.join(','));
}

// Float32 rounding on every store path: unboxed Numbers, pairs, boxed values.
function roundTrip(a, values) {
  var exact = 0;
  for (var i = 0; i < a.length; i++) {
    var v = values[i % values.length];
    var sum = v + 0;
    a[i] = sum;
    if (same(a[i], Math.fround(v))) exact++;
  }
  return exact;
}
var floats = [0.1, 1 / 3, 1e-46, 3.4028235677973366e38, 3.5e38, -0, NaN, Infinity, -Infinity, 16777217, 0.30000000000000004, -1.5e-39];
var f32 = new Float32Array(floats.length * 3), f64 = new Float64Array(floats.length * 3);
var exact32 = 0, exact64 = 0;
for (var r = 0; r < ROUNDS; r++) { exact32 += roundTrip(f32, floats); exact64 += roundTrip(f64, floats.map(Math.fround)); }
show('float32 rounding', exact32 + '/' + ROUNDS * f32.length + ' ' + list(f32.subarray(0, floats.length)));
show('float64 of float32 values', exact64 + '/' + ROUNDS * f64.length);
for (var r = 0; r < ROUNDS; r++) for (var i = 0; i < f64.length; i++) f64[i] = floats[i % floats.length] * 1;
show('float64 exact', list(f64.subarray(0, floats.length)));

// Integer conversions of stored Numbers, including NaN, infinities, -0,
// values at and above 2^31, 2^32 and 2^63.
var specials = [NaN, Infinity, -Infinity, -0, 0.9, -0.9, 1.5, 2.5, -1.5, 255.5, 256, 300, -1, -129, 127.9, 128,
  2147483647, 2147483648, 4294967295, 4294967296, 4294967301, -2147483649, 9007199254740993, 9.3e18, -9.3e18, 1e300];
function convert(a) {
  for (var i = 0; i < a.length; i++) a[i] = specials[i] + 0;
  return a;
}
var intKinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array];
for (var k = 0; k < intKinds.length; k++) {
  var a;
  for (var r = 0; r < ROUNDS; r++) a = convert(new intKinds[k](specials.length));
  show(intKinds[k].name + ' conversions', list(a));
}

// Out-of-bounds, negative, fractional and non-canonical indices: reads are
// undefined, writes are ignored and create no property.
function edges(a) {
  var seen = '';
  var keys = [-1, a.length, a.length + 5, 1.5, -0, 2147483648, 4294967296, -2147483649, NaN, Infinity];
  for (var i = 0; i < keys.length; i++) {
    var key = keys[i] + 0;
    a[key] = 7;
    var v = a[key];
    seen += (v === undefined ? 'u' : v) + (a[key] + 1 > 0 ? '+' : '.') + ' ';
  }
  return seen + Object.keys(a).length;
}
for (var k = 0; k < kinds.length; k++) {
  var out;
  for (var r = 0; r < ROUNDS; r++) out = edges(new kinds[k](3));
  show(kinds[k].name + ' edges', out);
}
var plainEdges;
for (var r = 0; r < ROUNDS; r++) plainEdges = edges([1, 2, 3]);
show('Array edges', plainEdges);

// Views at a byte offset: subarrays of wide storage, views of an
// ArrayBuffer, and a large (linear) buffer.
function offsets(view, base) {
  var sum = 0;
  for (var i = 0; i < view.length; i++) { view[i] = base[i] * 2 + 0.5; sum += view[i]; }
  return sum;
}
var wide = new Float32Array(10), wide64 = new Float64Array(10), wide32 = new Int32Array(10);
var bytes = new ArrayBuffer(64);
var large = new Float32Array(70000), large64 = new Float64Array(40000), large8 = new Uint8Array(300000);
var base = [1.25, 2.5, 3.75, 5, 6.25, 7.5, 8.75, 10];
var views = [wide.subarray(3), wide64.subarray(2, 7), wide32.subarray(4), new Float32Array(bytes, 8, 6),
  new Float64Array(bytes, 16, 4), new Int32Array(bytes, 4, 5), new Uint8Array(bytes, 3, 9),
  large.subarray(69995), large64.subarray(39996), large8.subarray(299994), new Int16Array(bytes, 2, 6)];
var totals = [];
for (var v = 0; v < views.length; v++) {
  var t = 0;
  for (var r = 0; r < ROUNDS; r++) t = offsets(views[v], base);
  totals.push(t);
}
show('offset views', totals.join(' '));
show('wide parents', list(wide) + ' | ' + list(wide64) + ' | ' + list(wide32));
show('byte buffer', list(new Uint8Array(bytes)));
show('large tails', list(large.subarray(69994)) + ' | ' + list(large64.subarray(39995)) + ' | ' + list(large8.subarray(299993)));

// A view of another element width over a typed array's own buffer: its
// first access converts the buffer's storage, so the loop's first reads see
// storage of the other width (wide words, or bytes for a wider view).
function widths(narrow, wide) {
  var sum = 0, copy = [];
  for (var i = 0; i < narrow.length; i++) { var v = narrow[i]; copy.push(v); sum += narrow[i]; }
  for (var i = 0; i < wide.length; i++) sum += wide[i];
  return sum + ' ' + copy.join(',');
}
var widthOut = [];
var widthKinds = [[Uint8Array, Float64Array], [Int8Array, Float32Array], [Uint8ClampedArray, Int32Array],
  [Int16Array, Uint32Array], [Float32Array, Float64Array], [Int32Array, Float64Array], [Float64Array, Uint8Array]];
for (var k = 0; k < widthKinds.length; k++) {
  var out = '';
  for (var r = 0; r < ROUNDS; r++) {
    var wideView = new widthKinds[k][1](widthKinds[k][1] === Uint8Array ? 16 : 4);
    for (var i = 0; i < wideView.length; i++) wideView[i] = i * 37.25 - 3;
    var narrow = new widthKinds[k][0](wideView.buffer);
    out = widths(narrow, wideView);
    for (var i = 0; i < narrow.length; i++) narrow[i] = i + 0.5;
    out += ' ' + list(wideView);
  }
  widthOut.push(out);
}
show('mixed widths', widthOut.join(' | '));

// Detached buffers: every view reads undefined and ignores writes.
function sweep(a) {
  var s = 0, misses = 0;
  for (var i = 0; i < 4 && i <= a.length; i++) {
    a[i] = i + 0.5;
    var v = a[i];
    if (v === undefined) misses++; else s += v;
  }
  return s + '/' + misses + '/' + a.length;
}
var detachedOut = [];
var detachKinds = [Float32Array, Float64Array, Int32Array, Uint8Array];
for (var k = 0; k < detachKinds.length; k++) {
  var view = new detachKinds[k](4), before = '', after = '';
  for (var r = 0; r < ROUNDS; r++) before = sweep(view);
  var moved = view.buffer.transfer();
  for (var r = 0; r < ROUNDS; r++) after = sweep(view);
  detachedOut.push(before + ' ' + after + ' ' + new detachKinds[k](moved)[1]);
}
show('detached', detachedOut.join(' | '));

// A fixed view of a resizable buffer that shrinks below it is out of bounds.
var rab = new ArrayBuffer(8, { maxByteLength: 16 });
var fixed = new Uint8Array(rab, 0, 8), tracking = new Uint8Array(rab);
var shrunk = '';
for (var r = 0; r < ROUNDS; r++) sweep(fixed);
rab.resize(4);
for (var r = 0; r < ROUNDS; r++) shrunk = sweep(fixed) + ' ' + sweep(tracking);
show('resized', shrunk + ' ' + fixed.length + ' ' + tracking.length);

// BigInt kinds reject Number stores; DataViews have no indexed elements.
function bigStore(a) {
  var errors = 0;
  for (var i = 0; i < a.length; i++) { try { a[i] = i + 0.5; } catch (e) { errors += e instanceof TypeError ? 1 : 100; } }
  return errors + ' ' + typeof a[0];
}
var bigOut = '';
for (var r = 0; r < ROUNDS; r++) bigOut = bigStore(new BigInt64Array(3)) + ' ' + bigStore(new BigUint64Array(2));
show('bigint', bigOut);
var dv = new DataView(new ArrayBuffer(8));
for (var r = 0; r < ROUNDS; r++) { for (var i = 0; i < 2; i++) dv[i] = i + 0.5; }
show('dataview', dv[1] + ' ' + dv.getUint8(1) + ' ' + Object.keys(dv).join(','));

// Holey and boxed-cell Arrays (the DP's previousNode): stores of Numbers
// into cells, reads of holes, strings and objects through the same sites.
function cells(a) {
  var holes = 0, sum = 0;
  for (var i = 0; i < a.length; i++) {
    if (a[i] === undefined) { holes++; a[i] = i * 0.5; }
    else if (typeof a[i] === 'number') { a[i] = a[i] + 1.25; sum += a[i]; }
  }
  return holes + ' ' + sum;
}
var cellOut = [];
for (var r = 0; r < ROUNDS; r++) {
  var holey = new Array(6), mixed = [1, 'x', , {}, 2.5, , null];
  cellOut[0] = cells(holey) + ' ' + cells(holey);
  cellOut[1] = cells(mixed) + ' ' + cells(mixed) + ' ' + mixed.map(String).join(',');
}
show('cells', cellOut.join(' | '));

// Pair values that are not Numbers reach every store unchanged.
function pairs(a, prefix) {
  for (var i = 0; i < a.length; i++) {
    var v = i < 2 ? prefix + i : i * 1.5;
    v = v + 1;
    a[i] = v;
  }
  return list(a);
}
var pairOut = '';
for (var r = 0; r < ROUNDS; r++) pairOut = pairs(new Array(4), 'p') + ' | ' + pairs(new Float64Array(4), 'p') + ' | ' + pairs([0, 0, 0, 0], 1);
show('pair values', pairOut);
var chained = new Float32Array(3), chainedPlain = [0, 0, 0], results = [];
for (var r = 0; r < ROUNDS; r++) {
  for (var i = 0; i < chained.length; i++) {
    var x = i + 0.1;
    results[i] = chainedPlain[i] = chained[i] = x + 0.2;
  }
}
show('chained', list(chained) + ' | ' + chainedPlain.join(',') + ' | ' + results.join(','));

// A typed array's own named property and the prototype never take
// numeric keys; Array.prototype accessors take an Array's holes.
var proto = new Float32Array(2);
proto.foo = 3;
Object.prototype[5] = 'proto';
var protoOut = '';
for (var r = 0; r < ROUNDS; r++) {
  for (var i = 0; i < proto.length + 4; i++) { var v = proto[i]; protoOut = i + ':' + v; }
}
show('typed prototype', protoOut + ' ' + proto.foo + ' ' + ('5' in proto));
delete Object.prototype[5];
var log = '';
Object.defineProperty(Array.prototype, 2, {
  get: function () { return 41; },
  set: function (v) { log += v + ';'; },
  configurable: true,
});
var accessorOut = '';
for (var r = 0; r < 3; r++) {
  var h = new Array(4);
  for (var i = 0; i < h.length; i++) { var before = h[i]; h[i] = i + 0.25; accessorOut = before + ' ' + h[i]; }
  accessorOut += ' ' + h.hasOwnProperty(2) + ' ' + list(h);
}
delete Array.prototype[2];
show('array accessors', accessorOut + ' ' + log);
