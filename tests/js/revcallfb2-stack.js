// Second reviewer reproducer (revcallfb2): Error.stack, line and column of
// every frame, through call sites that get call-target feedback. The unit
// test revcallfb2_stack_matrix trains this source and compares a plain eager
// compile with the trained ones (call table alone, table and parameters).
var out = [];
function frames(e) {
  return String(e && e.stack).split("\n").slice(1, 8).map(function (l) { return l.replace(/(\(|at )[^()]*[\/\\]/, "$1").replace(/<anonymous>|[\w-]+\.js/, "F").trim(); }).join(" < ");
}
function report(label, run) {
  try { out.push(label + " returned " + String(run())); } catch (e) { out.push(label + " " + e.name + " @ " + frames(e)); }
}

// G: the stack is read inside a getter that the target calls.
function getTarget(o) { return o.x; }
function getSite(f, o) { return f(o); }
function getNum(f, o) { return f(o) * 2; }
function getLoop(f, o) { var s = 0; for (var i = 0; i < 2; i++) s += f(o); return s; }
var plainObject = { x: 1 };
var throwing = { get x() { throw new Error("getter"); } };
var seen = [];
var reading = { get x() { seen.push(frames(new Error("read"))); return 3; } };

// K: Error.captureStackTrace and new Error().stack inside the target.
var captured = {};
function capTarget(a) { Error.captureStackTrace(captured); return a + 1; }
function capNum(f, a) { return f(a) * 2; }
function capLoop(f, a) { var s = 0; for (var i = 0; i < 2; i++) s += f(a); return s; }
var noted = "";
function noteTarget(a) { if (a < 0) noted = frames(new Error("note")); return a + 1; }
function noteNum(f, a) { return f(a) * 2; }
function notePlus(f, a) { return 1 + f(a); }
function noteValue(f, a) { return f(a); }

// D: a numeric target that throws directly, several sites in one caller on
// different lines and columns (more than the four guards a caller gets).
function directThrow(v) { if (v === null) throw new TypeError("direct"); return v * 2; }
function manySites(f, v, which) {
  var a = f(1) * 2;
  var b = 1 + f(2); var c = f(which === 3 ? v : 3) - 1;
  var d = which === 4 ? f(v) * 2 : f(4) * 2;
  var e = 0; for (var i = 0; i < 2; i++) e += f(which === 5 ? v : i);
  var g =
      f(which === 6 ? v : 6) | 0;
  return a + b + c + d + e + g + f(which === 7 ? v : 7);
}

// M: a method target and a miss at a trained site.
var holder = { m: function (v) { return directThrow(v) + 1; } };
function methSite(o, v) { return o.m(v) * 2; }
function otherTarget(v) { if (v === null) throw new RangeError("other"); return v * 3; }
function missSite(f, v) { return f(v) * 2; }

// A: async functions and generators as targets.
async function asyncTarget(v) { if (v === null) throw new Error("async"); return v; }
function asyncSite(f, v) { return f(v); }
function* genTarget(v) { if (v === null) throw new Error("gen"); yield v; }
function genSite(f, v) { return f(v).next().value; }
function genNum(f, v) { return f(v).next().value * 2; }

// R: recursion through trained sites that ends in a RangeError. The depth
// and the position of every frame must not depend on feedback.
var depth = 0;
function recLeaf(n) { return n + 1; }
function recSelf(self, n) { depth = n; return self(self, n + 1) + 1; }
function recWithLeaf(f, n) { depth = n; var k = f(n); return recWithLeaf(f, k) + 1; }
function recPing(a, b, n) { depth = n; return a(b, a, n + 1) + 1; }
function recPong(a, b, n) { depth = n; return a(b, a, n + 1) + 1; }
function recBounded(self, n, limit) { return n >= limit ? 0 : self(self, n + 1, limit) + 1; }
function recLeafBounded(f, n, limit) { if (n >= limit) return 0; var k = f(n); return recLeafBounded(f, k, limit) + 1; }
function recPingBounded(a, b, n, limit) { return n >= limit ? 0 : a(b, a, n + 1, limit) + 1; }

// C: try, catch and finally around a trained site.
function catchSite(f, v) { try { return f(v) * 2; } catch (e) { e.message += " seen"; throw e; } finally { depth = -1; } }

for (var i = 0; i < 40; i++) {
  getSite(getTarget, plainObject); getNum(getTarget, plainObject); getLoop(getTarget, plainObject);
  capNum(capTarget, i); capLoop(capTarget, i); noteNum(noteTarget, i); notePlus(noteTarget, i); noteValue(noteTarget, i);
  manySites(directThrow, i, 0); methSite(holder, i); missSite(directThrow, i);
  asyncSite(asyncTarget, i); genSite(genTarget, i); genNum(genTarget, i);
  recBounded(recBounded, 0, 3); recLeafBounded(recLeaf, 0, 3); recPingBounded(recPingBounded, recPingBounded, 0, 3);
  catchSite(directThrow, i);
}
function overflow(label, run) {
  depth = 0;
  try { out.push(label + " returned " + run()); } catch (e) { out.push(label + " " + e.name + " depth " + depth + " @ " + frames(e)); }
}
// The unit test trains with revTrain set, so that only the loop above is observed.
if (!globalThis.revTrain) {
report("G site throws", function () { return getSite(getTarget, throwing); });
report("G number throws", function () { return getNum(getTarget, throwing); });
report("G loop throws", function () { return getLoop(getTarget, throwing); });
report("G site reads", function () { return getSite(getTarget, reading) + " | " + seen.pop(); });
report("G number reads", function () { return getNum(getTarget, reading) + " | " + seen.pop(); });
report("G loop reads", function () { return getLoop(getTarget, reading) + " | " + seen.join(" || "); });
report("K capture number", function () { return capNum(capTarget, 1) + " | " + frames(captured); });
report("K capture loop", function () { return capLoop(capTarget, 1) + " | " + frames(captured); });
report("K note number", function () { return noteNum(noteTarget, -5) + " | " + noted; });
report("K note plus", function () { return notePlus(noteTarget, -5) + " | " + noted; });
report("K note value", function () { return noteValue(noteTarget, -5) + " | " + noted; });
for (var which = 1; which <= 7; which++) {
  (function (which) { report("D site " + which, function () { return manySites(directThrow, null, which); }); })(which);
}
report("D bigint", function () { return manySites(directThrow, 1n, 4); });
report("M method", function () { return methSite(holder, null); });
report("M miss", function () { return missSite(otherTarget, null); });
report("M hit", function () { return missSite(directThrow, null); });
report("A generator", function () { return genSite(genTarget, null); });
report("A generator number", function () { return genNum(genTarget, null); });
report("C catch", function () { return catchSite(directThrow, null); });
overflow("R self", function () { return recSelf(recSelf, 0); });
overflow("R leaf", function () { return recWithLeaf(recLeaf, 0); });
overflow("R ping", function () { return recPing(recPong, recPing, 0); });
print(out.join("\n"));
out = [];
var rejected = asyncSite(asyncTarget, null);
rejected.then(function () { out.push("A async resolved"); }, function (e) { out.push("A async " + e.name + " @ " + frames(e)); })
  .then(function () { print(out.join("\n")); });
}
