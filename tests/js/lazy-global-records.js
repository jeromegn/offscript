// Deferred global readers must retain the eager pass's mutation guards.
function lazyRecordCheck(value, message) {
  if (!value) throw new Error(message);
}
function lazyReadMath(value) {
  var result;
  for (var index = 0; index < 2; index++) result = Math.imul(value, 3);
  return result;
}
var lazyOriginalMath = Math;
lazyRecordCheck(lazyReadMath(7) === 21, 'initial builtin record');
globalThis.Math = { imul: function (a, b) { return a + b; } };
lazyRecordCheck(lazyReadMath(7) === 10, 'replaced builtin record');
var lazyMathGets = 0;
Object.defineProperty(globalThis, 'Math', {
  configurable: true,
  get: function () { lazyMathGets++; return lazyOriginalMath; }
});
lazyRecordCheck(lazyReadMath(7) === 21 && lazyReadMath(8) === 24, 'builtin accessor');
lazyRecordCheck(lazyMathGets === 4, 'each loop read calls accessor');
Object.defineProperty(globalThis, 'Math', {
  configurable: true, writable: true, value: lazyOriginalMath
});

globalThis.lazyRecordProperty = 11;
function lazyReadProperty() {
  var result, index = 0;
  while (index++ < 2) result = lazyRecordProperty;
  return result;
}
lazyRecordCheck(lazyReadProperty() === 11, 'own data property');
delete globalThis.lazyRecordProperty;
var lazyOldPrototype = Object.getPrototypeOf(globalThis);
var lazyRecordPrototype = Object.create(lazyOldPrototype);
lazyRecordPrototype.lazyRecordProperty = 12;
Object.setPrototypeOf(globalThis, lazyRecordPrototype);
lazyRecordCheck(lazyReadProperty() === 12, 'deleted own property exposes prototype');
lazyRecordPrototype.lazyRecordProperty = 13;
lazyRecordCheck(lazyReadProperty() === 13, 'prototype value changes');
globalThis.lazyRecordProperty = 14;
lazyRecordCheck(lazyReadProperty() === 14, 'recreated own property');
Object.setPrototypeOf(globalThis, lazyOldPrototype);

// A later script in the integrated regression declares this configurable
// property as a global lexical, after these bodies have cached its record.
globalThis.lazyRecordShadow = 17;
function lazyReadShadow() {
  var result, index = 0;
  do { result = lazyRecordShadow; } while (++index < 2);
  return result;
}
function lazyWriteShadow(value) { lazyRecordShadow = value; }
lazyRecordCheck(lazyReadShadow() === 17, 'before later lexical declaration');
lazyWriteShadow(18);
lazyRecordCheck(lazyReadShadow() === 18, 'write before lexical declaration');

print('lazy global records ok');
