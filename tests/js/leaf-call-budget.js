function leafAdd(a, b) { return a + b; }
function leafProp(o) { return o.x; }
function leafSloppyThis() { return typeof this; }
function leafStrictThis() { "use strict"; return this; }
function leafThrow(o) { return o.missing.prop; }
function Point(x, y) { this.x = x; this.y = y; }
function manyParams(a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11) {
  return a0 + a11;
}

function assert(cond, msg) {
  if (!cond) throw new Error("FAIL: " + msg);
}

// 1. Ordinary direct, method, indirect, and builtin-invoked leaf calls.
var sum = 0;
for (var i = 0; i < 200; i++) sum += leafAdd(i, 1);
assert(sum === 20100, "direct leaf sum");
assert(Object.is(leafAdd(-0, -0), -0), "negative zero");
assert(Number.isNaN(leafAdd(NaN, 1)), "NaN");

var obj = { x: 42, m(v) { return this.x + v; } };
var msum = 0;
for (var i = 0; i < 100; i++) msum += obj.m(1);
assert(msum === 4300, "method leaf sum");

var fns = [leafAdd, (a, b) => a - b];
assert(fns[0](10, 5) === 15 && fns[1](10, 5) === 5, "indirect leaf");
assert(leafAdd.call(null, 3, 4) === 7, "Function.prototype.call leaf");
assert(leafAdd.apply(null, [3, 4]) === 7, "Function.prototype.apply leaf");
assert([1, 2, 3].map(x => x * 2).join(",") === "2,4,6", "array map leaf");

// 2. Sloppy and strict receiver handling.
assert(leafSloppyThis() === "object", "sloppy global this");
assert(leafSloppyThis.call(7) === "object", "sloppy boxed this");
assert(leafStrictThis() === undefined, "strict undefined this");
assert(leafStrictThis.call(7) === 7, "strict primitive this");

// 3. Constructor & metadata preservation (Function.builtin bit 28 must not disturb length or [[Construct]]).
var p = new Point(3, 4);
assert(p instanceof Point && p.x === 3 && p.y === 4, "leaf constructor");
assert(Point.length === 2 && Point.name === "Point", "leaf ctor metadata");
assert(manyParams.length === 12 && manyParams(1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2) === 3, "manyParams length");

// 4. Throwing from a leaf inside try/catch must not leak call budget.
var caught = 0;
for (var i = 0; i < 1500; i++) {
  try {
    leafThrow({});
  } catch (e) {
    if (e instanceof TypeError) caught++;
  }
}
assert(caught === 1500, "leaf throw budget restore: " + caught);

// 5. Runtime re-entry recursion through leaf functions must still throw RangeError.
function overflows(run) {
  try { run(); } catch (e) { return e instanceof RangeError; }
  return false;
}
assert(overflows(function () { var o = { get x() { return this.x; } }; return o.x; }), "leaf getter recursion");
assert(overflows(function () { var o = { set x(v) { this.x = v; } }; o.x = 1; }), "leaf setter recursion");
assert(overflows(function () { var o = { valueOf() { return +this; } }; return +o; }), "leaf valueOf recursion");
assert(overflows(function () { var o = { toString() { return "" + this; } }; return "" + o; }), "leaf toString recursion");
assert(overflows(function () { var p = new Proxy({}, { get(t, k, r) { return r[k]; } }); return p.x; }), "leaf proxy get recursion");
assert(overflows(function () { var p = new Proxy({}, { set(t, k, v, r) { r[k] = v; return true; } }); p.x = 1; }), "leaf proxy set recursion");

// 6. Error.stack still reports leaf frames on throw.
var stack = "";
try {
  leafProp(null);
} catch (e) {
  stack = String(e.stack);
}
assert(stack.indexOf("leafProp") !== -1, "leaf frame in Error.stack: " + stack);

console.log("leaf call budget ok");
