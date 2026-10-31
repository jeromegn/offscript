// Attribute changes of global properties that programs hold records of
// (src/global_records.rs): defineProperty and Reflect.defineProperty
// (replaced records), sealing and freezing (replaced records), making a
// property an accessor in place, and preventExtensions.
function eq(actual, expected, message) {
  if (!Object.is(actual, expected)) throw new Error(message + ': ' + actual + ' !== ' + expected);
}
function throwsType(f, message) {
  var threw = null;
  try { f(); } catch (error) { threw = error; }
  eq(threw instanceof TypeError, true, message);
}
var a = 0, b = 0;
globalThis.c = 0;
function readA() { return a; } function writeA(v) { a = v; } function writeAStrict(v) { 'use strict'; a = v; }
function readB() { return b; } function writeB(v) { b = v; }
function readC() { return c; } function writeC(v) { c = v; }
for (var i = 0; i < 5; i++) { writeA(i); writeB(i); writeC(i); }
eq(readA() + readB() + readC(), 12, 'warm');

eq(Reflect.defineProperty(globalThis, 'a', { writable: false }), true, 'Reflect.defineProperty');
writeA(10); eq(readA(), 4, 'non-writable after Reflect.defineProperty');
throwsType(function () { writeAStrict(11); }, 'strict write to non-writable');
Object.defineProperty(globalThis, 'b', { value: 20 });
eq(readB(), 20, 'value redefined'); writeB(21); eq(readB(), 21, 'still writable');
writeB(22); eq(readB(), 22, 'written after redefinition');

globalThis.__defineSetter__('c', function (v) { setterSeen = v; });
var setterSeen = null;
writeC(30); eq(setterSeen, 30, 'setter defined in place');
eq(readC(), undefined, 'no getter');

globalThis.extra = 1;
function readExtra() { return extra; } function writeExtra(v) { extra = v; }
for (var j = 0; j < 3; j++) writeExtra(j);
Object.preventExtensions(globalThis);
writeExtra(5); eq(readExtra(), 5, 'existing property after preventExtensions');
function createNew() { brandNew = 1; }
function createNewStrict() { 'use strict'; brandNew = 1; }
createNew(); eq(typeof brandNew, 'undefined', 'no new property when not extensible');
var unresolvable = null;
try { createNewStrict(); } catch (error) { unresolvable = error; }
eq(unresolvable instanceof ReferenceError, true, 'strict creation of an undeclared name');

Object.seal(globalThis);
writeExtra(6); eq(readExtra(), 6, 'writable after seal');
eq(delete globalThis.extra, false, 'sealed property not deletable');
Object.freeze(globalThis);
writeExtra(7); eq(readExtra(), 6, 'frozen after seal');
writeB(23); eq(readB(), 22, 'frozen var');
print('global record attributes ok');
