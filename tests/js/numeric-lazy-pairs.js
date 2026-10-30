// Locals that take any value and are updated arithmetically in a loop.
function scale(c, n, k) { while (n-- > 0) c = c * k + 1; return c; }
function concat(c, n) { for (var i = 0; i < n; i++) c = c + i; return c; }
function shifted(c, n) { for (var i = 0; i < n; i++) c = (c << 1) + (c >> 3); return c; }
function viaProperty(o, n) { var x = o.v; for (var i = 0; i < n; i++) { x = x * 2; o.seen = typeof x; } return [x, o.seen]; }
function maybeUndefined(a, n) { var x = a[5]; for (var i = 0; i < n; i++) x = x + 1; return x; }
function readsInLoop(c, n) { var out = []; for (var i = 0; i < n; i++) { c = c * 1.5; out.push(c, typeof c, c === c); } return out.join(); }
function compareLoop(c, n) { var hits = 0; for (var i = 0; i < n; i++) { c = c - 0.25; if (c < 1) hits++; if (c === 2) hits += 10; } return [c, hits]; }
function withValueOf(n) { var c = { valueOf: function () { return 3; } }; for (var i = 0; i < n; i++) c = c * 2; return c; }
function keepsObject(c, n) { var log = []; for (var i = 0; i < n; i++) { log.push(String(c)); c = c * 2; } return log.join("/"); }
function negZero(c, n) { for (var i = 0; i < n; i++) c = c * -1; return [Object.is(c, -0), 1 / c]; }
var out = [];
out.push(scale(1, 10, 3), scale("2", 3, 2), scale(undefined, 2, 2), scale(null, 2, 2), scale(true, 1, 5), scale(1.5, 0, 9), scale("x", 0, 1));
out.push(concat(0, 5), concat("s", 4), concat(undefined, 3), concat([], 2), concat(2.5, 3));
out.push(shifted(1, 10), shifted("7", 3), shifted(-5, 4), shifted(undefined, 2));
out.push(viaProperty({ v: 3 }, 3).join(), viaProperty({ v: "4" }, 2).join(), viaProperty({}, 2).join());
out.push(maybeUndefined([1, 2, 3, 4, 5, 6], 3), maybeUndefined([], 2), maybeUndefined([0, 0, 0, 0, 0, "q"], 2));
out.push(readsInLoop(2, 3), readsInLoop("2", 2));
out.push(compareLoop(3, 8).join(), compareLoop("3", 2).join());
out.push(withValueOf(3), keepsObject({ toString: function () { return "o"; }, valueOf: function () { return 1; } }, 3), keepsObject(2, 3));
out.push(negZero(0, 3).join(), negZero(-0, 2).join());
try { scale(1n, 2, 3); } catch (e) { out.push(e.constructor.name); }
out.push(String(scale(1n, 0, 3)), typeof scale(2n, 0, 1));
try { shifted(2n, 1); } catch (e) { out.push(e.constructor.name); }
print(out.join(" | "));
