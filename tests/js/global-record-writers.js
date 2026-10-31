// Global writes through per-name records (src/global_records.rs): a current
// record of a writable data property takes the value; accessors, read-only
// properties, lexical bindings, TDZ and strict-mode errors keep the
// runtime's semantics.
function eq(actual, expected, message) {
  if (!Object.is(actual, expected)) throw new Error(message + ': ' + actual + ' !== ' + expected);
}
function throwsType(f, message) {
  var threw = null;
  try { f(); } catch (error) { threw = error; }
  eq(threw instanceof TypeError, true, message);
}
function throwsReference(f, message) {
  var threw = null;
  try { f(); } catch (error) { threw = error; }
  eq(threw instanceof ReferenceError, true, message);
}

var total = 0;
function add(n) { total = total + n; }
function bump() { total += 1; total++; }
for (var i = 0; i < 100; i++) add(i);
eq(total, 4950, 'writes in a loop');
bump(); eq(total, 4952, 'compound and update');
function writeOnly(v) { onlyWritten = v; }
var onlyWritten;
for (var w = 0; w < 10; w++) writeOnly(w);
eq(onlyWritten, 9, 'write-only global');

var fixed = 1;
function setFixed(v) { fixed = v; }
function setFixedStrict(v) { 'use strict'; fixed = v; }
setFixed(2); eq(fixed, 2, 'writable');
Object.defineProperty(globalThis, 'fixed', { writable: false });
setFixed(3); eq(fixed, 2, 'read-only ignored in sloppy mode');
throwsType(function () { setFixedStrict(4); }, 'read-only throws in strict mode');

globalThis.acc = 0;
function setAcc(v) { acc = v; }
for (var a = 0; a < 5; a++) setAcc(a);
eq(acc, 4, 'implicit global');
var seen = [];
Object.defineProperty(globalThis, 'acc', { set: function (v) { seen.push(v); }, get: function () { return 'got'; }, configurable: true });
for (var b = 0; b < 3; b++) setAcc(b);
eq(seen.join(), '0,1,2', 'setter runs');
eq(acc, 'got', 'getter');
Object.defineProperty(globalThis, 'acc', { value: 7, writable: true, configurable: true });
setAcc(8); eq(acc, 8, 'back to data');
delete globalThis.acc;
setAcc(9); eq(acc, 9, 'recreated by sloppy assignment');
function setAccStrict(v) { 'use strict'; acc = v; }
delete globalThis.acc;
throwsReference(function () { setAccStrict(1); }, 'unresolvable in strict mode');

function setLate(v) { late = v; }
throwsReference(function () { setLate(1); }, 'TDZ');
let late = 0;
for (var c = 0; c < 5; c++) setLate(c);
eq(late, 4, 'lexical writes');
const constant = 1;
function setConstant() { constant = 2; }
throwsType(setConstant, 'const');

var counter = 0;
for (var d = 0; d < 1000; d++) counter = counter + d;
eq(counter, 499500, 'top-level loop');
Object.freeze(globalThis);
setFixed(5); eq(fixed, 2, 'frozen global object');
counter = 1; eq(counter, 499500, 'frozen var');
print('global record writers ok');
