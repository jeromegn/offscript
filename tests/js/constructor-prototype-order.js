function check(value, label) { if (!value) throw new Error(label); }
function bindNewTarget(getter) {
  var newTarget = function () {}.bind(null);
  Object.defineProperty(newTarget, 'prototype', { get: getter });
  return newTarget;
}
function errorOf(f) {
  try { f(); } catch (error) { return error; }
  return null;
}

// ArrayBuffer: AllocateArrayBuffer reads the prototype before it allocates, so
// a prototype getter's exception wins over the allocation RangeError.
function DummyError() {}
var dummy = errorOf(function () {
  Reflect.construct(ArrayBuffer, [7 * 1125899906842624], bindNewTarget(function () { throw new DummyError(); }));
});
check(dummy instanceof DummyError, 'ArrayBuffer reads the prototype before allocation');
check(errorOf(function () { new ArrayBuffer(7 * 1125899906842624); }) instanceof RangeError, 'oversized ArrayBuffer is a RangeError');

// DataView: the prototype read can resize or detach the buffer, so the view's
// bounds and detachment are checked again afterwards.
var resized = new ArrayBuffer(3, { maxByteLength: 3 });
check(errorOf(function () {
  Reflect.construct(DataView, [resized, 1, 2], bindNewTarget(function () { resized.resize(2); }));
}) instanceof RangeError, 'DataView length checked after the prototype read');

var shrunk = new ArrayBuffer(3, { maxByteLength: 3 });
check(errorOf(function () {
  Reflect.construct(DataView, [shrunk, 2], bindNewTarget(function () { shrunk.resize(1); }));
}) instanceof RangeError, 'DataView offset checked after the prototype read');

var detached = new ArrayBuffer(8);
var called = false;
var offset = { valueOf: function () { called = true; return 0; } };
check(errorOf(function () {
  Reflect.construct(DataView, [detached, offset], bindNewTarget(function () { detached.transfer(); }));
}) instanceof TypeError, 'DataView detachment checked after the prototype read');
check(called, 'DataView converts the offset before the prototype read');

var view = Reflect.construct(DataView, [new ArrayBuffer(4), 1, 2], function () {}.bind(null));
check(view.byteOffset === 1 && view.byteLength === 2, 'ordinary DataView construction');
