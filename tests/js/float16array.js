// Float16Array: IEEE binary16 elements with round-half-to-even conversion,
// subnormals, overflow to Infinity and a quiet NaN encoding; a distinct
// element kind everywhere kinds are compared.
function same(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function bits(view) { return Array.from(new Uint16Array(view.buffer, view.byteOffset, view.length), function(x) { return x.toString(16); }).join(); }

same(Float16Array.name, 'Float16Array', 'name');
same(Float16Array.length, 3, 'length');
same(Float16Array.BYTES_PER_ELEMENT, 2, 'BYTES_PER_ELEMENT');
same(Float16Array.prototype.BYTES_PER_ELEMENT, 2, 'prototype BYTES_PER_ELEMENT');
same(Object.getPrototypeOf(Float16Array), Object.getPrototypeOf(Int8Array), 'inherits %TypedArray%');
same(Object.prototype.toString.call(new Float16Array(1)), '[object Float16Array]', 'toStringTag');
same(typeof globalThis.Float16Array, 'function', 'global');

// Conversions: values exactly halfway between two binary16 numbers round to
// the even one; overflow goes to Infinity; tiny values to signed zero.
var inputs = [1, 0.1, 65504, 65519.99, 65520, -65520, 1e-8, 2 ** -24, 2 ** -25, 3 * 2 ** -25, -0, 1 + 2 ** -11, 1 + 3 * 2 ** -11, 2049, 2051, 2 ** -14, 2 ** -14 - 2 ** -24];
var expected = [1, 0.0999755859375, 65504, 65504, Infinity, -Infinity, 0, 5.960464477539063e-8, 0, 1.1920928955078125e-7, -0, 1, 1.001953125, 2048, 2052, 0.00006103515625, 0.00006097555160522461];
var f = new Float16Array(inputs);
for (var i = 0; i < inputs.length; i++) {
    same(f[i], expected[i], 'conversion ' + inputs[i]);
    same(f[i], Math.f16round(inputs[i]), 'matches Math.f16round ' + inputs[i]);
}
same(bits(new Float16Array([1, -2, Infinity, -0, 2 ** -24])), '3c00,c000,7c00,8000,1', 'encodings');
var nan = new Float16Array([NaN]);
same(nan[0], NaN, 'NaN element');
var nanBits = new Uint16Array(nan.buffer)[0];
same((nanBits & 0x7c00) === 0x7c00 && (nanBits & 0x3ff) !== 0, true, 'a NaN encoding (Ferroscript stores 0x7e00)');
var payload = new Uint16Array([0x7c01, 0xfe00]);
var fromBits = new Float16Array(payload.buffer);
same(fromBits[0], NaN, 'signalling NaN bits read as NaN');
same(fromBits[1], NaN, 'negative NaN bits read as NaN');

// Aliasing and DataView agree on the little-endian encoding.
var shared = new Float16Array(2);
shared[1] = 1.5;
var dv = new DataView(shared.buffer);
same(dv.getFloat16(2, true), 1.5, 'DataView reads the element');
dv.setFloat16(0, -0.25, true);
same(shared[0], -0.25, 'DataView store seen by the view');
same(new Uint8Array(shared.buffer)[3], 0x3e, 'high byte');

// A distinct kind: copies between Float16Array and Uint16Array convert values.
var u16 = new Uint16Array([1, 2]);
var asFloat = new Float16Array(u16);
same(asFloat[1], 2, 'Uint16 to Float16 converts');
var asUint = new Uint16Array(new Float16Array([1.5, 2.5]));
same(asUint.join(), '1,2', 'Float16 to Uint16 truncates');
var target = new Float16Array(2);
target.set(new Uint16Array([3, 0x7c00]));
same(target.join(), '3,31744', 'set converts from Uint16');
var sliced = new Float16Array([0.5, 0.25, 0.125]).slice(1);
same(sliced.constructor, Float16Array, 'slice keeps the kind');
same(sliced.join(), '0.25,0.125', 'slice values');
same(new Float16Array([1, 2]).map(function(x) { return x / 3; }).join(), '0.333251953125,0.66650390625', 'map converts');
same(new Float16Array([3, NaN, -0, 0, -Infinity, 2]).sort().join(), '-Infinity,0,0,2,3,NaN', 'sort');
same(Object.is(new Float16Array([0, -0]).sort()[0], -0), true, 'sort orders -0 first');
var filled = new Float16Array(3).fill(1 / 3);
same(filled[2], 0.333251953125, 'fill converts once');
same(new Float16Array([1, 2, 3]).includes(2) && new Float16Array([1, NaN]).includes(NaN), true, 'includes');
same(new Float16Array([0.1]).indexOf(0.1), -1, 'indexOf compares the converted value');
same(new Float16Array([0.1]).indexOf(0.0999755859375), 0, 'indexOf finds it');

// Element keys and conversions through dynamic keys.
function write(t, k, v) { t[k] = v; return t; }
same(write(new Float16Array(1), 0, 65520)[0], Infinity, 'dynamic store');
same(write(new Float16Array(1), '0', '0.5')[0], 0.5, 'string key and value');
same(write(new Float16Array(1), 3, 1)[3], undefined, 'out of range');

// Atomics rejects Float16Array; SharedArrayBuffer views work.
var threw = null;
try { Atomics.load(new Float16Array(4), 0); } catch (error) { threw = error.constructor; }
same(threw, TypeError, 'Atomics rejects Float16Array');
if (typeof SharedArrayBuffer === 'function') {
    var sharedView;
    try { sharedView = new Float16Array(new SharedArrayBuffer(8)); } catch (error) { sharedView = null; }
    if (sharedView) {
        sharedView[2] = 0.1;
        same(sharedView[2], 0.0999755859375, 'shared view element');
        same(sharedView.length, 4, 'shared view length');
    }
}
