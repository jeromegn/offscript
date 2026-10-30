// Global var/function reads go through a cache private to global reads;
// every way it can go stale must still read the current binding.
function check(label, actual, expected) {
  if (actual !== expected) throw new Error(label + ": " + actual + " !== " + expected);
}
var counter = 0;
function bump() { counter = counter + 1; return counter; }
for (var i = 0; i < 50; i++) bump();
check("reads and writes", counter, 50);

// Implicit globals can be deleted; a cached read must notice.
globalThis.implicit = 1;
function readImplicit() { return implicit; }
check("implicit", readImplicit() + readImplicit(), 2);
delete globalThis.implicit;
var threw = false;
try { readImplicit(); } catch (e) { threw = e instanceof ReferenceError; }
check("deleted", threw, true);
globalThis.implicit = 3;
check("re-added", readImplicit(), 3);

// An accessor replacing a data property is called, not cached.
var calls = 0;
globalThis.dynamic = 5;
function readDynamic() { return dynamic; }
check("data", readDynamic(), 5);
Object.defineProperty(globalThis, "dynamic", { get() { calls++; return 7; }, configurable: true });
check("accessor", readDynamic() + readDynamic(), 14);
check("accessor calls", calls, 2);

// Many globals whose names share cache sets still read their own values.
var names = [];
for (var k = 0; k < 600; k++) { globalThis["g" + k] = k; names.push("g" + k); }
function reader() { return g0 + g37 + g101 + g255 + g256 + g511 + g599; }
var expected = 0 + 37 + 101 + 255 + 256 + 511 + 599;
for (var r = 0; r < 3; r++) check("crowded " + r, reader(), expected);
globalThis.g37 = 1000;
check("crowded update", reader(), expected - 37 + 1000);
print("global read cache ok");
