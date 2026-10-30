// References to names no scope of the script binds below its top level start
// at the global environment (vendor/jawsm/src/global_names.rs, fs_global_get);
// the global object's properties have an exact index and large scopes a key
// index (fs_global_own_property_index, fs_scope_slot). Each case checks a
// binding the shortcut must still see or must not skip.
function eq(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}
function throws(type, f, label) {
  try { f(); } catch (e) { eq(e instanceof type, true, label); return; }
  throw new Error(label + ': no exception');
}

var topVar = 1;
let topLet = 2;
const topConst = 3;
function topFunction() { return 4; }
class TopClass { static value() { return 5; } }

(function () {
  eq(topVar, 1, 'top-level var');
  eq(topLet, 2, 'top-level let');
  eq(topConst, 3, 'top-level const');
  eq(topFunction(), 4, 'top-level function');
  eq(TopClass.value(), 5, 'top-level class');
  eq(typeof notDeclaredAnywhere, 'undefined', 'typeof undeclared');
  throws(ReferenceError, function () { return notDeclaredAnywhere; }, 'undeclared read');
  topVar = 10; eq(topVar, 10, 'assigned var');
  topLet += 1; eq(topLet, 3, 'compound let');
  throws(TypeError, function () { topConst = 0; }, 'const global');
  implicitGlobal = 7;
  eq(globalThis.implicitGlobal, 7, 'implicit global created');
  eq(implicitGlobal, 7, 'implicit global read');
  throws(ReferenceError, function () { 'use strict'; strictUndeclared = 1; }, 'strict undeclared assignment');
  globalThis.viaObject = 8;
  eq(viaObject, 8, 'global object property');
  Object.defineProperty(globalThis, 'viaAccessor', { get: function () { return 9; }, configurable: true });
  eq(viaAccessor, 9, 'global accessor');
  delete globalThis.viaAccessor;
  eq(typeof viaAccessor, 'undefined', 'deleted accessor');
  globalThis.viaAccessor = 11;
  eq(viaAccessor, 11, 'readded after delete');
  topFunction = function () { return 12; };
  eq(topFunction(), 12, 'reassigned function');
  eq(Math.max(1, 2), 2, 'builtin global');
})();

// A name bound in some nested scope keeps the scope walk everywhere in the
// script, so the nearest binding wins.
var shadowed = 'global';
function readShadowed() { return shadowed; }
function withLocal() { var shadowed = 'local'; return [shadowed, readShadowed()].join(); }
eq(withLocal(), 'local,global', 'shadowed by a var elsewhere');
function withParameter(shadowed) { return function () { return shadowed; }; }
eq(withParameter('parameter')(), 'parameter', 'shadowed by a parameter');
eq((function () { try { throw 'caught'; } catch (shadowed) { return shadowed; } })(), 'caught', 'shadowed by catch');
eq((function () { { let shadowed = 'block'; return shadowed; } })(), 'block', 'shadowed by a block');

// A global lexical declared by the script before a function reads it in its TDZ.
function readLater() { return laterLet; }
throws(ReferenceError, readLater, 'global let in TDZ');
let laterLet = 'ready';
eq(readLater(), 'ready', 'global let after initialization');

// Many global properties: lookups, misses, deletion and re-addition.
for (var g = 0; g < 600; g++) globalThis['many' + g] = g;
(function () {
  var sum = 0;
  for (var i = 0; i < 600; i++) sum += globalThis['many' + i];
  eq(sum, 179700, 'many globals');
  eq(typeof many599, 'number', 'last global');
  eq('many600' in globalThis, false, 'absent global');
  delete globalThis.many10;
  eq(typeof many10, 'undefined', 'deleted global');
  eq(many599, 599, 'global after a deletion');
  globalThis.many10 = 'again';
  eq(many10, 'again', 'global added again');
})();

// A function scope that keeps its bindings by name (a try statement) with more
// than 32 of them, captured by a closure.
function large() {
  try {} catch (e) {}
  var a0 = 0, a1 = 1, a2 = 2, a3 = 3, a4 = 4, a5 = 5, a6 = 6, a7 = 7, a8 = 8, a9 = 9;
  var b0 = 10, b1 = 11, b2 = 12, b3 = 13, b4 = 14, b5 = 15, b6 = 16, b7 = 17, b8 = 18, b9 = 19;
  var c0 = 20, c1 = 21, c2 = 22, c3 = 23, c4 = 24, c5 = 25, c6 = 26, c7 = 27, c8 = 28, c9 = 29;
  var d0 = 30, d1 = 31, d2 = 32, d3 = 33, d4 = 34, d5 = 35, d6 = 36, d7 = 37, d8 = 38, d9 = 39;
  var read = function () { return a0 + a9 + b5 + c3 + d9 + topVar; };
  var write = function () { d9 = 100; a0 = -topVar; };
  var before = read();
  write();
  var a0 = a0; // a redeclaration keeps the first binding
  return [before, read(), typeof shadowed, a0 + d9].join();
}
eq(large(), '96,147,string,90', 'large scope');
print('global reads ok');
