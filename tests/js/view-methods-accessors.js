// DataView and typed-array method reads take the plain-object site cells
// (a DataView) or the view holder record (a typed array); byteLength,
// byteOffset, buffer and length come from the intrinsic accessors without
// their getter calls while those are intact. Every way of changing that
// reads as the spec says, in loops (method and named sites) and once.
// Lines are printed at the end: a host's console may use typed arrays.
var lines = [];
function log() { lines.push(Array.prototype.join.call(arguments, ' ')); }
function show(f) { try { return String(f()); } catch (e) { return e.constructor.name; } }

function calls(dv) { var s = ''; for (var i = 0; i < 3; i++) s += show(function () { return dv.getInt32(0, true); }) + ','; return s; }
function reads(dv) { var s = ''; for (var i = 0; i < 3; i++) s += typeof dv.getInt32 + ','; return s; }
var dv = new DataView(new ArrayBuffer(16));
dv.setInt32(0, 77, true);
log('plain', calls(dv), reads(dv));
dv.getInt32 = function () { return 'own'; };
log('own', calls(dv), reads(dv), Object.keys(dv).join());
delete dv.getInt32;
log('own deleted', calls(dv));
var original = DataView.prototype.getInt32;
DataView.prototype.getInt32 = function () { return 'replaced'; };
log('replaced', calls(dv));
DataView.prototype.getInt32 = original;
log('restored', calls(dv));
delete DataView.prototype.getInt32;
log('deleted', calls(dv), reads(dv));
Object.defineProperty(DataView.prototype, 'getInt32', { get: function () { return function () { return 'from getter'; }; }, configurable: true });
log('getter', calls(dv), reads(dv));
Object.defineProperty(DataView.prototype, 'getInt32', { value: original, writable: true, configurable: true });
log('data again', calls(dv));
Object.setPrototypeOf(dv, { getInt32: function () { return 'other proto'; } });
log('other proto', calls(dv), show(function () { return dv.byteLength; }));
Object.setPrototypeOf(dv, DataView.prototype);
log('back', calls(dv));
class Plain extends DataView {}
class Own extends DataView { getInt32() { return 'subclass'; } }
log('subclass', calls(new Plain(dv.buffer)), calls(new Own(dv.buffer)), new Plain(dv.buffer, 4).byteLength);
DataView.prototype.extra = function () { return 'extra'; };
log('added method', calls(dv), dv.extra(), dv.byteLength);

function sub(ta) { var s = ''; for (var i = 0; i < 3; i++) s += show(function () { return ta.subarray(1).length; }) + ','; return s; }
var u8 = new Uint8Array(8), i16 = new Int16Array(8);
log('typed plain', sub(u8), sub(i16));
Uint8Array.prototype.subarray = function () { return [1, 2]; };
log('kind method', sub(u8), sub(i16));
delete Uint8Array.prototype.subarray;
u8.subarray = function () { return [1]; };
log('typed own', sub(u8), sub(i16));
delete u8.subarray;
log('typed back', sub(u8), sub(i16));

// Accessors on every kind.
function accessors(v) {
  var out = [];
  for (var i = 0; i < 2; i++) {
    out.push(show(function () { return v.byteLength; }), show(function () { return v.byteOffset; }),
      show(function () { return v.buffer === undefined ? 'none' : v.buffer.byteLength; }), show(function () { return v.length; }));
  }
  return out.join(',');
}
var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array,
  Float16Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array, DataView];
var buffer = new ArrayBuffer(64);
var views = kinds.map(function (K, k) { return K === DataView ? new DataView(buffer, 8, 16) : new K(buffer, 8, 2); });
views.forEach(function (v) { log('accessors', v.constructor.name, accessors(v)); });
buffer.transfer();
views.forEach(function (v) { log('detached', v.constructor.name, accessors(v)); });
var resizable = new ArrayBuffer(16, { maxByteLength: 64 });
var tracking = new Uint16Array(resizable), fixed = new Int32Array(resizable, 4, 2);
var trackingView = new DataView(resizable, 2), fixedView = new DataView(resizable, 4, 8);
[16, 48, 10, 3, 64].forEach(function (size) {
  resizable.resize(size);
  log('resize', size, accessors(tracking), accessors(fixed), accessors(trackingView), accessors(fixedView));
});
var growable = new SharedArrayBuffer(8, { maxByteLength: 32 }), shared = new Float32Array(growable), sharedView = new DataView(growable);
growable.grow(24);
log('shared', accessors(shared), accessors(sharedView));

// Own, kind-prototype and other-chain accessors.
var a = new Int16Array(4);
Object.defineProperty(a, 'byteLength', { value: 'own' });
log('own accessor', accessors(a));
Object.defineProperty(Int32Array.prototype, 'byteOffset', { get: function () { return 'kind'; }, configurable: true });
log('kind accessor', accessors(new Int32Array(4)), accessors(new Uint32Array(4)));
delete Int32Array.prototype.byteOffset;
var moved = new Float64Array(4);
Object.setPrototypeOf(moved, Object.create(Float32Array.prototype));
log('chain', accessors(moved));
Object.setPrototypeOf(moved, { byteLength: 'plain' });
log('plain chain', accessors(moved));

// The holders themselves: replaced, restored, made data, deleted, restored.
var TypedArrayPrototype = Object.getPrototypeOf(Uint8Array.prototype);
var probe = [new Uint8Array(4), new DataView(new ArrayBuffer(4))];
[[TypedArrayPrototype, 'byteLength'], [TypedArrayPrototype, 'byteOffset'], [TypedArrayPrototype, 'buffer'],
  [DataView.prototype, 'byteLength'], [DataView.prototype, 'byteOffset'], [DataView.prototype, 'buffer']].forEach(function (pair) {
  var holder = pair[0], name = pair[1], descriptor = Object.getOwnPropertyDescriptor(holder, name);
  var label = (holder === DataView.prototype ? 'DataView ' : 'TypedArray ') + name;
  Object.defineProperty(holder, name, { get: function () { return 'replaced'; }, configurable: true });
  log(label, 'replaced', probe.map(accessors).join(' | '));
  Object.defineProperty(holder, name, descriptor);
  log(label, 'restored', probe.map(accessors).join(' | '));
  Object.defineProperty(holder, name, { value: 'data', configurable: true, writable: true });
  log(label, 'data', probe.map(accessors).join(' | '));
  delete holder[name];
  log(label, 'deleted', probe.map(accessors).join(' | '));
  Object.defineProperty(holder, name, descriptor);
  log(label, 'back', probe.map(accessors).join(' | '));
});
lines.forEach(function (line) { console.log(line); });
