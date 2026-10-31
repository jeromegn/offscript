// The program reads globals through per-name records (src/global_records.rs):
// each read in a loop must see definitions, accessors, deletions, lexical
// bindings and TDZ as an uncached read would.
function eq(actual, expected, message) {
  if (!Object.is(actual, expected)) throw new Error(message + ': ' + actual + ' !== ' + expected);
}
var counter = 0;
function readCounter() { return counter; }
for (var i = 0; i < 50; i++) { counter = i; eq(readCounter(), i, 'var write then read'); }

function g() { return 1; }
function callG() { return g(); }
for (var j = 0; j < 20; j++) eq(callG(), 1, 'function read');
g = function () { return 2; };
eq(callG(), 2, 'reassigned function');
Object.defineProperty(globalThis, 'g', { value: function () { return 3; }, writable: true });
eq(callG(), 3, 'redefined value');
globalThis.h = function () { return 5; };
function callH() { return h(); }
for (var k = 0; k < 5; k++) eq(callH(), 5, 'implicit function');
var calls = 0;
Object.defineProperty(globalThis, 'h', { get: function () { calls++; return function () { return 4; }; }, configurable: true });
for (var k = 0; k < 5; k++) eq(callH(), 4, 'accessor');
eq(calls, 5, 'getter ran each time');
Object.defineProperty(globalThis, 'h', { value: function () { return 6; }, configurable: true, writable: true });
eq(callH(), 6, 'back to data');

globalThis.implicit = 'a';
function readImplicit() { return typeof implicit === 'undefined' ? 'none' : implicit; }
function readImplicitStrict() { 'use strict'; return implicit; }
for (var m = 0; m < 5; m++) eq(readImplicitStrict(), 'a', 'implicit global');
delete globalThis.implicit;
var threw = false;
try { readImplicitStrict(); } catch (error) { threw = error instanceof ReferenceError; }
eq(threw, true, 'deleted implicit global');
eq(readImplicit(), 'none', 'typeof after delete');
globalThis.implicit = 'b';
eq(readImplicitStrict(), 'b', 're-added');

globalThis.__defineGetter__('legacy', function () { return 'getter'; });
function readLegacy() { return legacy; }
for (var n = 0; n < 3; n++) eq(readLegacy(), 'getter', 'legacy getter');

let lexical = 1;
function readLexical() { return lexical; }
for (var p = 0; p < 10; p++) { lexical = p; eq(readLexical(), p, 'lexical'); }
const constant = 'c';
function readConstant() { return constant; }
for (var q = 0; q < 3; q++) eq(readConstant(), 'c', 'const');

var shadowed = 'var';
function readShadowed() { return shadowed; }
eq(readShadowed(), 'var', 'before shadowing');
Object.defineProperty(globalThis, 'shadowed', { value: 'defined', writable: true, configurable: false });
eq(readShadowed(), 'defined', 'defined over var');
print('global record readers ok');
