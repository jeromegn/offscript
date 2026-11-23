// Reviewer reproducer (revcallfb): Error.stack through call sites that get
// call-target feedback. The unit test revcallfb_stack_through_feedback_sites
// trains this source and compares a plain eager compile with the trained one.
var out = [];
function frames(e) {
  return String(e.stack).split("\n").slice(1, 5).map(function (l) { return l.replace(/(\(|at )[^()]*[\/\\]/, "$1").replace(/<anonymous>|[\w-]+\.js/, "F").trim(); }).join(" < ");
}
function report(label, run) {
  try { out.push(label + " returned " + run()); } catch (e) { out.push(label + " " + e.name + " @ " + frames(e)); }
}

// A: a small leaf, trained as the only target of a site whose result is used
// as a number. Its own frame must stay in the stack when it throws.
function leafOr(a, b) { return a | 0; }
function useNumber(f, a, b) { return f(a, b) * 2; }
function usePlus(f, a, b) { return 1 + f(a, b); }
function useValue(f, a, b) { return f(a, b); }

// B: a function that is the trained target of one site keeps the positions
// of the calls it makes itself.
function innerThrow(v) { if (v === null) throw new Error("inner"); return v; }
function viaStatic(v) { var r = innerThrow(v); return r; }
function viaNumber(f, v) { return f(v) * 2; }
function viaLoop(f, v) { var s = 0; for (var i = 0; i < 2; i++) s += f(v); return s; }
function viaPlain(f, v) { return f(v); }
function site1(g, v) { return g(v); }
function site2(g, f, v) { return g(f, v); }
function site3(g, f, v) { return g(f, v); }
function site4(g, f, v) { return g(f, v); }

// C: as B, but the target returns a number and the trained site uses the
// result as a number.
function numTargetA(f, v) { return f(v) * 2; }
function numTargetB(f, v) { return f(v) * 2; }
function loopTarget(f, v) { var s = 0; for (var i = 0; i < 2; i++) s += f(v); return s; }
function numSite(g, f, v) { return g(f, v) * 2; }
function plusSite(g, f, v) { return 1 + g(f, v); }
function sumSite(g, f, v) { var s = 0; for (var i = 0; i < 2; i++) s += g(f, v); return s; }

for (var i = 0; i < 40; i++) {
  numSite(numTargetA, innerThrow, i); plusSite(loopTarget, innerThrow, i); sumSite(numTargetB, innerThrow, i);
  useNumber(leafOr, i, 1); usePlus(leafOr, i, 1); useValue(leafOr, i, 1);
  site1(viaStatic, i); site2(viaNumber, innerThrow, i); site3(viaLoop, innerThrow, i); site4(viaPlain, innerThrow, i);
}
report("A number", function () { return useNumber(leafOr, 1n, 1); });
report("A plus", function () { return usePlus(leafOr, Symbol.iterator, 1); });
report("A value", function () { return useValue(leafOr, 1n, 1); });
report("B static", function () { return site1(viaStatic, null); });
report("B number", function () { return site2(viaNumber, innerThrow, null); });
report("B loop", function () { return site3(viaLoop, innerThrow, null); });
report("B plain", function () { return site4(viaPlain, innerThrow, null); });
// The same targets called directly, not through the trained sites.
report("B direct static", function () { return viaStatic(null); });
report("B direct number", function () { return viaNumber(innerThrow, null); });
report("B direct loop", function () { return viaLoop(innerThrow, null); });
report("C number", function () { return numSite(numTargetA, innerThrow, null); });
report("C plus", function () { return plusSite(loopTarget, innerThrow, null); });
report("C sum", function () { return sumSite(numTargetB, innerThrow, null); });
report("C direct number", function () { return numTargetA(innerThrow, null); });
report("C direct loop", function () { return loopTarget(innerThrow, null); });
print(out.join("\n"));
