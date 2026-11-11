// Typed-array bulk operations: fast paths and the cases that must leave them.
function show(label, value) {
  var text;
  if (value && typeof value === 'object' && typeof value.length === 'number') text = Object.prototype.toString.call(value) + '[' + Array.prototype.join.call(value, ',') + ']';
  else text = String(value);
  console.log(label + ': ' + text);
}
function attempt(label, f) {
  try { show(label, f()); } catch (e) { console.log(label + ': ' + e.name); }
}

// fill on two-, four- and eight-byte elements over byte storage
var i16 = new Int16Array(10); i16.fill(-2, 1, 9); show('fill i16', i16);
var u16 = new Uint16Array(new ArrayBuffer(14), 2, 5); u16.fill(0x1234); show('fill u16 offset', u16);
var f64b = new Float64Array(new ArrayBuffer(48), 8, 4); f64b.fill(1.5, 1); show('fill f64 bytes', f64b);
var f32b = new Float32Array(new ArrayBuffer(36), 4); f32b.fill(-0.25, -3, -1); show('fill f32 bytes', f32b);
var bigb = new BigInt64Array(new ArrayBuffer(40), 8); bigb.fill(-3n, 0, 3); show('fill big bytes', bigb);
show('fill i16 one', new Int16Array(3).fill(7, 2));
show('fill i16 empty', new Int16Array(3).fill(7, 2, 1));
var rab = new ArrayBuffer(8, { maxByteLength: 16 });
var tracking = new Int16Array(rab);
attempt('fill shrinks', function () { return tracking.fill({ valueOf: function () { rab.resize(4); return 9; } }); });
show('fill shrunk buffer', new Int16Array(rab));

// set between views of one kind, overlapping, offsets, errors
var a = new Int32Array([1, 2, 3, 4, 5, 6, 7, 8]);
a.set(a.subarray(0, 5), 2); show('set overlap forward', a);
var b = new Int32Array([1, 2, 3, 4, 5, 6, 7, 8]);
b.set(b.subarray(3, 8), 0); show('set overlap back', b);
var c = new Float64Array(6); c.set(new Float64Array([1.5, -0, NaN]), 3); show('set f64 at 3', c);
attempt('set too large', function () { return new Int8Array(4).set(new Int8Array(3), 2); });
attempt('set negative', function () { return new Int8Array(4).set(new Int8Array(1), -1); });
attempt('set offset 1.5', function () { var t = new Int8Array(4); t.set(new Int8Array([9]), 1.5); return t; });
attempt('set offset string', function () { var t = new Int8Array(4); t.set(new Int8Array([9]), '2'); return t; });
attempt('set offset object', function () { var t = new Int8Array(4); t.set(new Int8Array([9]), { valueOf: function () { return 3; } }); return t; });
var buf = new ArrayBuffer(16); var whole = new Uint8Array(buf); for (var k = 0; k < 16; k++) whole[k] = k;
new Uint16Array(buf, 2, 4).set(new Uint16Array(buf, 0, 3)); show('set same buffer', whole);
var detached = new Int8Array(4); var src = new Int8Array(2);
attempt('set detached source', function () { src.buffer.transfer(); return detached.set(src); });
show('set u8 clamped', (function () { var t = new Uint8ClampedArray(3); t.set(new Uint8Array([200, 255, 1])); return t; })());
show('set cross kind', (function () { var t = new Int8Array(3); t.set(new Float32Array([1.9, -129, 300])); return t; })());
show('set from array', (function () { var t = new Float32Array(4); t.set([1, 2.5, , undefined], 0); return t; })());

// copyWithin
var w = new Int16Array([0, 1, 2, 3, 4, 5, 6, 7]); w.copyWithin(2, 0, 5); show('copyWithin forward', w);
var x = new Int16Array([0, 1, 2, 3, 4, 5, 6, 7]); x.copyWithin(0, 3); show('copyWithin back', x);
var y = new Uint8Array([0, 1, 2, 3, 4, 5]); y.copyWithin(-2, 0); show('copyWithin negative', y);

// subarray and slice: intrinsic species, replaced constructor and species
var base = new Int16Array([10, 11, 12, 13, 14, 15]);
var sub = base.subarray(1, 4); sub[0] = 99; show('subarray shares', base); show('subarray proto', Object.getPrototypeOf(sub) === Int16Array.prototype);
show('subarray offset', sub.byteOffset + ' ' + sub.length);
show('slice copies', base.slice(-3)); show('slice empty', base.slice(4, 2));
var grow = new ArrayBuffer(8, { maxByteLength: 32 }); var tracked = new Uint8Array(grow);
var tail = tracked.subarray(2); grow.resize(16); show('subarray tracks', tail.length);
var fixedTail = tracked.subarray(2, 6); grow.resize(20); show('subarray fixed', fixedTail.length);
var calls = [];
var own = new Uint8Array([1, 2, 3, 4]);
Object.defineProperty(own, 'constructor', { get: function () { calls.push('constructor'); return undefined; } });
show('own constructor slice', own.slice(1)); show('calls', calls.join());
class Sub extends Float32Array {}
var subclass = new Sub([1, 2, 3]);
show('subclass slice', subclass.slice(1) instanceof Sub); show('subclass subarray', subclass.subarray(1) instanceof Sub);
var saved = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Int8Array), Symbol.species);
var seen = 0;
Object.defineProperty(Object.getPrototypeOf(Int8Array), Symbol.species, { configurable: true, get: function () { seen++; return this; } });
show('species getter slice', new Int8Array([5, 6]).slice(0)); show('species getter calls', seen);
Object.defineProperty(Object.getPrototypeOf(Int8Array), Symbol.species, saved);
Int8Array.prototype.constructor = Uint8Array;
show('replaced constructor slice', Object.prototype.toString.call(new Int8Array([-1]).slice()));
show('replaced constructor subarray', Object.prototype.toString.call(new Int8Array([-1]).subarray(0)));
Int8Array.prototype.constructor = Int8Array;
var small = function (n) { return new Int8Array(1); };
Uint16Array[Symbol.species] = undefined;
show('own species undefined', new Uint16Array([7, 8]).slice(1));
delete Uint16Array[Symbol.species];
show('own species deleted', new Uint16Array([7, 8]).slice(1));
var detach = new Int8Array(8);
attempt('subarray detaching', function () { return detach.subarray({ valueOf: function () { detach.buffer.transfer(); return 0; } }, 2); });

// construction and from
show('from array', Float64Array.from([1, 2.5, , undefined, -0]));
show('from mixed', Int8Array.from([1, '2', { valueOf: function () { return 3; } }]));
show('from mapper', Uint8Array.from([1, 2], function (v, i) { return v * 10 + i; }));
show('new from array', new Int16Array([1, 70000, -1.5]));
show('new from typed', new Float32Array(new Int16Array([1, -2, 3])));
show('new from buffer', new Int16Array(new ArrayBuffer(8), 2, 2).length);
attempt('new bad offset', function () { return new Int32Array(new ArrayBuffer(8), 2); });
attempt('big from numbers', function () { return BigInt64Array.from([1, 2]); });
class FromSub extends Uint8Array {}
show('from subclass', FromSub.from([1, 2]) instanceof FromSub);
var patched = Array.prototype[Symbol.iterator];
Array.prototype[Symbol.iterator] = function* () { yield 42; };
show('from patched iterator', Int8Array.from([1, 2, 3]));
show('new patched iterator', new Int8Array([1, 2, 3]));
Array.prototype[Symbol.iterator] = patched;
var holey = [1, , 3]; Array.prototype[1] = 7;
show('from hole with proto', Int8Array.from(holey));
delete Array.prototype[1];

// DataView
var dv = new DataView(new ArrayBuffer(24), 4);
dv.setFloat64(0, Math.PI); dv.setFloat64(8, -1e-300, true); dv.setInt32(16, -123456, true);
show('dv float64', dv.getFloat64(0) + ' ' + dv.getFloat64(8, true) + ' ' + dv.getFloat64(8));
show('dv int32', dv.getInt32(16, true) + ' ' + dv.getUint32(16, true) + ' ' + dv.getInt32(16));
dv.setUint16(2, 0xBEEF); show('dv uint16', dv.getUint16(2) + ' ' + dv.getUint16(2, true) + ' ' + dv.getInt16(2));
dv.setFloat32(4, 1.1); show('dv float32', dv.getFloat32(4));
dv.setInt8(0, -1); show('dv int8', dv.getInt8(0) + ' ' + dv.getUint8(0));
show('dv index string', dv.getInt32('16', true));
attempt('dv out of range', function () { return dv.setFloat64(13, 1); });
attempt('dv negative', function () { return dv.getInt32(-1); });
var dvr = new ArrayBuffer(16, { maxByteLength: 32 }); var dvt = new DataView(dvr);
dvt.setFloat64(8, 2.5); dvr.resize(12); attempt('dv shrunk', function () { return dvt.getFloat64(8); });
dvr.resize(24); show('dv regrown', dvt.getFloat64(8));
var dvd = new DataView(new ArrayBuffer(8)); dvd.buffer.transfer(); attempt('dv detached', function () { return dvd.getInt8(0); });
show('dv on typed', (function () { var t = new Uint8Array(8); var v = new DataView(t.buffer); v.setUint32(0, 0x01020304); return t; })());
show('typed method on dataview', Object.getOwnPropertyNames(Object.getPrototypeOf(dv)).indexOf('fill'));
