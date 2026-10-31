// Assignment resolves its reference and compound value before the RHS can
// replace/delete the cached descriptor. PutValue must observe the new one.
function check(ok, message) { if (!ok) throw new Error(message); }
globalThis.mutatingRecord = 1;
function readRecord() { return mutatingRecord; }
function writeRecord(value) { mutatingRecord = value; }
function assignRhs(rhs) { mutatingRecord = rhs(); }
function assignStrictRhs(rhs) { 'use strict'; mutatingRecord = rhs(); }
function addRhs(rhs) { mutatingRecord += rhs(); }
for (var i = 0; i < 5; i++) { writeRecord(i); check(readRecord() === i, 'warm'); }
assignRhs(function () {
  Object.defineProperty(globalThis, 'mutatingRecord', { value: 20, writable: false });
  return 30;
});
check(readRecord() === 20, 'RHS makes property read-only');
Object.defineProperty(globalThis, 'mutatingRecord', { writable: true });
writeRecord(5);
var caughtType = false;
try {
  assignStrictRhs(function () {
    Object.defineProperty(globalThis, 'mutatingRecord', { writable: false });
    return 40;
  });
} catch (error) { caughtType = error instanceof TypeError; }
check(caughtType && readRecord() === 5, 'strict RHS read-only transition');
Object.defineProperty(globalThis, 'mutatingRecord', { value: 10, writable: true });
check(readRecord() === 10, 'warm replaced descriptor');
var setterValue = null;
addRhs(function () {
  delete globalThis.mutatingRecord;
  Object.defineProperty(globalThis, 'mutatingRecord', {
    get: function () { return 100; },
    set: function (value) { setterValue = value; },
    configurable: true
  });
  return 3;
});
check(setterValue === 13 && readRecord() === 100, 'compound RHS replaces data with accessor');
Object.defineProperty(globalThis, 'mutatingRecord', { value: 7, writable: true, configurable: true });
check(readRecord() === 7, 'warm before deletion');
assignRhs(function () { delete globalThis.mutatingRecord; return 8; });
check(readRecord() === 8, 'RHS deletion recreates sloppy global');
var caughtReference = false;
try {
  assignStrictRhs(function () { delete globalThis.mutatingRecord; return 9; });
} catch (error) { caughtReference = error instanceof ReferenceError; }
check(caughtReference && !('mutatingRecord' in globalThis), 'resolved strict RHS deletion');
function assignMissingStrict(rhs) { 'use strict'; initiallyMissingRecord = rhs(); }
caughtReference = false;
try {
  assignMissingStrict(function () { globalThis.initiallyMissingRecord = 11; return 12; });
} catch (error) { caughtReference = error instanceof ReferenceError; }
check(caughtReference && globalThis.initiallyMissingRecord === 11, 'unresolvable reference stays unresolvable');
delete globalThis.initiallyMissingRecord;
globalThis.mutatingRecord = {
  valueOf: function () {
    Object.defineProperty(globalThis, 'mutatingRecord', {
      set: function (value) { setterValue = value; }, configurable: true
    });
    return 10;
  }
};
readRecord();
addRhs(function () { return 4; });
check(setterValue === 14, 'compound coercion replaces descriptor before PutValue');
var marker = {};
try {
  assignRhs(function () {
    Object.defineProperty(globalThis, 'mutatingRecord', { set: function () { throw marker; }, configurable: true });
    return 9;
  });
  throw new Error('setter should throw');
} catch (error) { check(error === marker, 'replacement setter exception'); }
delete globalThis.mutatingRecord;
print('global record mutation ok');
