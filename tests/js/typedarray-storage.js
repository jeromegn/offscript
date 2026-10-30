// Buffers allocated by Float64Array, Float32Array, Int32Array and friends
// keep their elements in wide storage until another view width or a
// DataView needs bytes (docs/typedarray-storage.md). Every operation must
// see one little-endian byte representation either way.
function check(value, label) { if (!value) throw new Error(label); }
function same(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function bytesOf(view) { return Array.from(new Uint8Array(view.buffer, view.byteOffset, view.byteLength)).join(','); }

// Aliasing between views of the same width stays on wide storage.
var f64 = new Float64Array([1.5, -2.25, 3]);
var i64 = new BigInt64Array(f64.buffer);
same(i64[0], 4609434218613702656n, 'Float64 bits through BigInt64');
i64[1] = -1n;
check(Number.isNaN(f64[1]), 'BigInt64 store aliases Float64');
var u64 = new BigUint64Array(f64.buffer, 8, 2);
same(u64[0], 18446744073709551615n, 'BigUint64 offset view');
f64[2] = -0;
same(u64[1], 9223372036854775808n, 'negative zero bits');
var f32 = new Float32Array([1, 0.1, -3.5, NaN]);
var i32 = new Int32Array(f32.buffer);
var u32 = new Uint32Array(f32.buffer, 4);
same(i32[0], 1065353216, 'Float32 bits through Int32');
same(u32[1], 3227516928, 'Uint32 offset view');
i32[3] = -1;
same(u32[2], 4294967295, 'Int32 store seen by Uint32');
check(Number.isNaN(f32[3]), 'Int32 store aliases Float32');

// A view of another width converts the buffer to bytes once; both views
// keep seeing each other's stores afterwards.
var wide = new Float64Array([1, 2, 3, 4]);
var narrow = new Uint8Array(wide.buffer);
same(narrow[7], 63, 'Float64 1 high byte');
narrow[15] = 0xc0;
same(wide[1], -2, 'byte store seen by Float64');
wide[2] = 0.5;
same(narrow[23], 63, 'Float64 store seen by bytes');
same(narrow[22], 224, 'Float64 0.5 second byte');
same(bytesOf(wide.subarray(3)), '0,0,0,0,0,0,16,64', 'subarray bytes');

var quads = new Int32Array([1, -2, 3]);
var halves = new Int16Array(quads.buffer);
same(halves[3], -1, 'Int32 -2 high half');
halves[4] = 7;
same(quads[2], 7, 'Int16 store seen by Int32');
var dv = new DataView(new Float32Array([1.5, -1]).buffer);
same(dv.getFloat32(0, true), 1.5, 'DataView reads wide storage');
same(dv.getUint32(4, true), 3212836864, 'DataView integer read');
dv.setFloat32(4, 2.5, true);
same(new Float32Array(dv.buffer)[1], 2.5, 'DataView store seen by Float32');

// NaN payloads are preserved through every representation.
var payload = new Uint32Array([0x7ff4567, 0x7ff12345]);
var nanBits = new Float64Array(1);
new Uint32Array(nanBits.buffer).set(payload);
var copy = new Float64Array(2);
copy[0] = nanBits[0];
copy.set(nanBits, 1);
var copyWords = new Uint32Array(copy.buffer);
check(Number.isNaN(copy[0]) && Number.isNaN(copy[1]), 'NaN copies');
same(copyWords[2], 0x7ff4567, 'set preserves NaN payload low word');
same(copyWords[3], 0x7ff12345, 'set preserves NaN payload high word');

// Same-type bulk operations on wide storage.
var a = new Float64Array([1, 2, 3, 4, 5, 6]);
a.copyWithin(1, 3);
same(a.join(), '1,4,5,6,5,6', 'copyWithin forward');
a.copyWithin(2, 0, 3);
same(a.join(), '1,4,1,4,5,6', 'copyWithin overlapping');
a.fill(-0.5, 4);
same(a.join(), '1,4,1,4,-0.5,-0.5', 'fill');
a.reverse();
same(a.join(), '-0.5,-0.5,4,1,4,1', 'reverse');
same(a.slice(1, 4).join(), '-0.5,4,1', 'slice');
same(a.toReversed().join(), '1,4,1,4,-0.5,-0.5', 'toReversed');
same(a.with(0, 9).join(), '9,-0.5,4,1,4,1', 'with');
same(a.toSorted().join(), '-0.5,-0.5,1,1,4,4', 'toSorted');
same(a.indexOf(4), 2, 'indexOf');
same(a.lastIndexOf(4), 4, 'lastIndexOf');
check(a.includes(-0.5) && !a.includes(7), 'includes');
same(Array.from(a.entries()).join(';'), '0,-0.5;1,-0.5;2,4;3,1;4,4;5,1', 'entries');
var sum = 0;
for (var value of a) sum += value;
same(sum, 9, 'iteration');
same(new Float64Array(a.subarray(2, 4)).join(), '4,1', 'copy constructor from subarray');
same(new Float32Array(a).join(), '-0.5,-0.5,4,1,4,1', 'conversion constructor');
var i = new Int32Array([5, -6, 7]);
same(new Float64Array(i).join(), '5,-6,7', 'Int32 to Float64');
same(Array.from(new Uint8Array(new Int32Array([258, -1]))).join(), '2,255', 'Int32 to Uint8 modulo');
var target = new Float32Array(5);
target.set(new Float64Array([0.1, 1e40, -0]), 1);
same(target.join(), '0,0.10000000149011612,Infinity,0,0', 'Float64 to Float32 set');
check(Object.is(target[3], -0), 'negative zero through set');
var shared = new Float32Array([1, 2, 3, 4]);
shared.set(new Int32Array(shared.buffer, 0, 2), 2);
same(shared.join(), '1,2,1065353216,1073741824', 'overlapping set of another type reads the snapshot');

// Typed-array set from another type over one converted buffer.
var mixed = new Float64Array([1, 2, 3, 4]);
var mixedBytes = new Uint8Array(mixed.buffer, 6, 2);
mixed.set(mixedBytes, 1);
same(mixed.join(), '1,240,63,4', 'converted shared buffer set');

// ArrayBuffer operations.
var source = new Float64Array([1.25, 2.5]);
var sliced = source.buffer.slice(8);
same(new Float64Array(sliced)[0], 2.5, 'ArrayBuffer slice of wide storage');
same(source.buffer.byteLength, 16, 'byteLength of wide storage');
source[0] = 7;
same(new Float64Array(sliced).length, 1, 'slice is independent');
var moved = source.buffer.transfer();
same(source.length, 0, 'transfer detaches the source');
same(source[0], undefined, 'detached read');
same(new Float64Array(moved)[0], 7, 'transfer moves wide storage');
var grown = new Float64Array(moved.transfer(24));
same(grown.join(), '7,2.5,0', 'transfer to a new length');
var resizable = new Float32Array(new Float32Array([1, 2]).buffer.transfer());
same(resizable.join(), '1,2', 'transfer keeps contents');
check(ArrayBuffer.isView(f64) && !moved.resizable, 'buffer properties');

// Out-of-range and non-integer keys on wide storage.
var w = new Int32Array(3);
w[3] = 1; w[-1] = 2; w[1.5] = 3; w['2'] = 4;
same(w.join(), '0,0,4', 'invalid integer indices do nothing');
same(w[3], undefined, 'out of range read');
w[0] = 4294967297; w[1] = -2147483649; w[2] = 3.9;
same(w.join(), '1,2147483647,3', 'Int32 conversions');
var u = new Uint32Array([-1, 4294967296, 2.5]);
same(u.join(), '4294967295,0,2', 'Uint32 conversions');
var c = new Uint8ClampedArray([1.5, 2.5, -1, 300, NaN]);
same(c.join(), '2,2,0,255,0', 'clamped conversions');
var g = new Float32Array([16777217, 1e-46, 3.4028236e38]);
same(g.join(), '16777216,0,Infinity', 'Float32 rounding');
