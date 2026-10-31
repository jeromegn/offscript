// The global read cache keeps the global object's property records
// (vendor/jawsm/src/wasm.rs, fs_global_read_properties): replaced, redefined,
// deleted and re-added properties read and write their current values.
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }
function f() { return 1; }
function read() { return f(); }
eq(read(), 1, 'first');
f = function () { return 2; };
eq(read(), 2, 'assigned');
Object.defineProperty(globalThis, 'f', { value: function () { return 3; } });
eq(read(), 3, 'defined value');
var v = 1;
function getV() { return v; }
function setV(x) { v = x; }
eq(getV(), 1, 'var'); setV(5); eq(getV(), 5, 'var write');
Object.defineProperty(globalThis, 'v', { value: 6, writable: false });
eq(getV(), 6, 'var defined'); setV(7); eq(getV(), 6, 'non-writable after define');
globalThis.w = 1;
function getW() { return typeof w === 'undefined' ? 'gone' : w; }
function readW() { return w; }
eq(readW(), 1, 'implicit'); delete globalThis.w;
var threw = false; try { readW(); } catch (e) { threw = e instanceof ReferenceError; } eq(threw, true, 'deleted');
globalThis.w = 2; eq(readW(), 2, 'readded');
Object.defineProperty(globalThis, 'w', { get: function () { return 'getter'; }, configurable: true });
eq(readW(), 'getter', 'accessor');
Object.defineProperty(globalThis, 'w', { value: 9, writable: true, configurable: true });
eq(readW(), 9, 'back to data');
let lex = 1; function getLex() { return lex; } eq(getLex(), 1, 'lexical'); lex = 2; eq(getLex(), 2, 'lexical write');
for (var i = 0; i < 1000; i++) { f = i; } eq(f, 999, 'loop writes');
var o = {}; for (var k = 0; k < 600; k++) globalThis['g' + k] = k;
var total = 0; for (var k = 0; k < 600; k++) total += globalThis['g' + k]; eq(total, 179700, 'many globals');
eq(g599, 599, 'named read'); g599 = 1; eq(g599, 1, 'named write');
print('global records ok');
