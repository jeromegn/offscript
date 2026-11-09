// Per-name global readers (src/global_records.rs) keep only data-property
// records and read them without an accessor test. Every way a global data
// property becomes an accessor must reach the reader: a redefinition
// replaces the record (epoch change); an in-place conversion bumps the epoch.
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }
globalThis.a = 1; globalThis.b = 2; var c = 3, d = 4;
function readA() { var s = 0; for (var i = 0; i < 50; i++) s += a; return s; }
function readB() { var s = 0; for (var i = 0; i < 50; i++) s += b; return s; }
function readC() { var s = 0; for (var i = 0; i < 50; i++) s += c; return s; }
function readD() { var s = 0; for (var i = 0; i < 50; i++) s += d; return s; }
for (var r = 0; r < 20; r++) { eq(readA(), 50, 'a data'); eq(readB(), 100, 'b data'); }

var calls = 0;
Object.defineProperty(globalThis, 'a', { get: function () { calls++; return 10; }, configurable: true });
eq(readA(), 500, 'a accessor'); eq(calls, 50, 'getter runs per read');
Object.defineProperty(globalThis, 'a', { value: 7, writable: true, configurable: true });
eq(readA(), 350, 'a data again'); a = 8; eq(readA(), 400, 'a written');

if (typeof globalThis.__defineGetter__ === 'function') {
  globalThis.__defineGetter__('b', function () { return 3; });
  eq(readB(), 150, 'b defineGetter');
} else { print('b defineGetter skipped'); }

// An accessor from the start, read before and after becoming data.
Object.defineProperty(globalThis, 'e', { get: function () { return 5; }, configurable: true });
function readE() { var s = 0; for (var i = 0; i < 50; i++) s += e; return s; }
for (var r = 0; r < 20; r++) eq(readE(), 250, 'e accessor');
Object.defineProperty(globalThis, 'e', { value: 1, writable: true, configurable: true });
eq(readE(), 50, 'e data');

// Writes to a data record are seen; a non-writable redefinition holds.
for (var r = 0; r < 20; r++) { c = r; eq(readC(), 50 * r, 'c write ' + r); }
Object.defineProperty(globalThis, 'c', { value: 2, writable: false });
c = 9; eq(readC(), 100, 'c read-only');
// Freezing the global object replaces its records.
d = 6; eq(readD(), 300, 'd before seal');
Object.seal(globalThis); d = 7; eq(readD(), 350, 'd after seal');
print('global reader data records ok');
