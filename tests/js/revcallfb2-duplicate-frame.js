// Second reviewer reproducer (revcallfb2): no feedback involved. A function
// with a numeric-return copy (its result is used as a number somewhere) that
// is called for its value must appear once in Error.stack.
function frames(e) {
  return String(e.stack).split("\n").filter(function (l) { return /^\s*at [\w ]+ \(/.test(l); })
    .map(function (l) { return l.replace(/\s*\(.*$/, "").trim(); }).join(" < ");
}
function thrower(o) { return o.x; }
function twice(f, o) { return f(o) * 2; }
function summed(f, o) { var s = 0; for (var i = 0; i < 2; i++) s += f(o); return s; }
var throwing = { get x() { throw new Error("getter"); } };
function viaValue() { return twice(thrower, throwing); }
function loopValue() { return summed(thrower, throwing); }
function unused() { return twice(thrower, {}) + 1; }
[viaValue, loopValue].forEach(function (run) {
  try { run(); } catch (e) { console.log(run.name + ": " + frames(e)); }
});
