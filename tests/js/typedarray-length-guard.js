// A typed array's `length` read takes a fast path while the read would
// reach %TypedArray%.prototype's intrinsic getter. Every way of changing
// that, and the views whose length is not fixed, read as the spec says,
// in loops (compiled length sites and comparisons) and in single reads.
var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array,
  Float16Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array];
function count(v) { var n = 0; for (var i = 0; i < v.length; i++) n++; return n; }
function read(v) { return v.length; }
function lengths(views) { return views.map(function (v) { return String(read(v)) + '/' + count(v); }).join(' '); }
var views = kinds.map(function (K, k) { return new K(k + 3); });
for (var pass = 0; pass < 3; pass++) console.log('plain', lengths(views));

// An own `length` on one instance.
var own = new Uint8Array(4);
Object.defineProperty(own, 'length', { value: 2, configurable: true });
console.log('own', read(own), count(own), read(views[1]), Object.getOwnPropertyNames(own).join());
delete own.length;
console.log('own deleted', read(own), count(own));

// A getter on one kind's prototype, then removed.
Object.defineProperty(Int16Array.prototype, 'length', { get: function () { return 1; }, configurable: true });
console.log('kind getter', lengths(views));
delete Int16Array.prototype.length;
console.log('kind deleted', lengths(views));
Int32Array.prototype.length = 9;
console.log('kind data', read(views[5]), count(views[5]), read(views[6]));
delete Int32Array.prototype.length;

// Other prototypes.
var moved = new Float64Array(6);
Object.setPrototypeOf(moved, Object.create(Float32Array.prototype));
console.log('chain', read(moved), count(moved));
Object.setPrototypeOf(moved, { length: 2 });
console.log('plain proto', read(moved), count(moved));
Object.setPrototypeOf(moved, null);
console.log('null proto', read(moved), count(moved));
Object.setPrototypeOf(moved, Float64Array.prototype);
console.log('restored', read(moved), count(moved));

// Subclasses.
class Plain extends Uint8Array {}
class Shorter extends Uint8Array { get length() { return 1; } }
console.log('subclass', read(new Plain(5)), count(new Plain(5)), read(new Shorter(5)), count(new Shorter(5)));

// Detached, length-tracking and out-of-bounds views.
var buffer = new ArrayBuffer(16), kept = new Int32Array(buffer, 4);
console.log('attached', read(kept), count(kept));
buffer.transfer();
console.log('detached', read(kept), count(kept));
var resizable = new ArrayBuffer(8, { maxByteLength: 64 });
var tracking = new Uint16Array(resizable), fixed = new Uint16Array(resizable, 2, 2), offset = new Uint8Array(resizable, 4);
for (var size of [8, 32, 6, 2, 0, 64]) {
  resizable.resize(size);
  console.log('resize', size, read(tracking), count(tracking), read(fixed), count(fixed), read(offset), count(offset));
}
var grow = new SharedArrayBuffer(4, { maxByteLength: 16 }), shared = new Uint8Array(grow);
grow.grow(12);
console.log('shared', read(shared), count(shared), read(new Uint32Array(grow, 4, 1)));

// DataViews and other properties.
var dv = new DataView(new ArrayBuffer(8));
console.log('dataview', read(dv), dv.byteLength, views[3].byteLength, views[3].byteOffset);

// Finally %TypedArray%.prototype itself: a new getter, the original again
// (the fast path stays off; reads are still right), a data property, and
// no `length` at all. Lines are printed once the original is back: a host's
// console may use typed arrays itself.
var TypedArrayPrototype = Object.getPrototypeOf(Uint8Array.prototype);
var original = Object.getOwnPropertyDescriptor(TypedArrayPrototype, 'length'), lines = [];
Object.defineProperty(TypedArrayPrototype, 'length', { get: function () { return 2; }, configurable: true });
lines.push('replaced ' + lengths(views));
Object.defineProperty(TypedArrayPrototype, 'length', original);
lines.push('original ' + lengths(views));
Object.defineProperty(TypedArrayPrototype, 'length', { value: 3, configurable: true, writable: true });
lines.push('data ' + lengths(views));
delete TypedArrayPrototype.length;
lines.push('deleted ' + views.map(read).join(' ') + ' ' + count(views[0]));
Object.defineProperty(TypedArrayPrototype, 'length', original);
lines.push('back ' + lengths(views));
lines.forEach(function (line) { console.log(line); });
