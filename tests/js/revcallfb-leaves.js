// Reviewer fixture (revcallfb): small leaf callees through trained call
// sites, with operands that make coercions, getters and throws observable.
var revMode = globalThis.revMode || 0;
var out = [], log = [];
var gv = 5;
function mk(k) { return function (a, b) { return a + k; }; }
var leaves = [
  ["add", function (a, b) { return a + b; }],
  ["sub", function (a, b) { return a - b; }],
  ["mul", function (a, b) { return a * b; }],
  ["div", function (a, b) { return a / b; }],
  ["mod", function (a, b) { return a % b; }],
  ["neg", function (a, b) { return -a; }],
  ["or0", function (a, b) { return a | 0; }],
  ["shr", function (a, b) { return a >>> b; }],
  ["lt", function (a, b) { return a < b; }],
  ["eq", function (a, b) { return a == b; }],
  ["seq", function (a, b) { return a === b; }],
  ["and", function (a, b) { return a && b; }],
  ["nul", function (a, b) { return a ?? b; }],
  ["not", function (a, b) { return !a; }],
  ["typ", function (a, b) { return typeof a; }],
  ["cond", function (a, b) { return a ? b : 0; }],
  ["first", function (a, b) { return a; }],
  ["second", function (a, b) { return b; }],
  ["konst", function (a, b) { return 42; }],
  ["undef", function (a, b) { }],
  ["prop", function (a, b) { return a.x; }],
  ["deep", function (a, b) { return a.x.y; }],
  ["idx", function (a, b) { return a[b]; }],
  ["len", function (a, b) { return a.length; }],
  ["thisv", function (a, b) { return this; }],
  ["thisx", function (a, b) { return this.x; }],
  ["strictThis", function (a, b) { "use strict"; return this; }],
  ["args", function (a, b) { return arguments.length; }],
  ["dflt", function (a, b = 3) { return a + b; }],
  ["glob", function (a, b) { return a + gv; }],
  ["setg", function (a, b) { gv = a; return b; }],
  ["clos1", mk(1)],
  ["clos2", mk(2)],
  ["assign", function (a, b) { a = b; return a; }],
  ["thr", function (a, b) { throw a; }],
  ["obj", function (a, b) { return { x: a }; }],
  ["arr", function (a, b) { return [a, b]; }],
  ["tmpl", function (a, b) { return `${a}-${b}`; }],
  ["arrow", (a, b) => a + b],
  ["inc", function (a, b) { return a + 1; }],
  ["three", function (a, b, c) { return c; }],
  ["cmp", function (a, b) { return a > b ? a : b; }],
  ["sq", function (a, b) { return a * a + b * b; }]];

function k2(f, a, b) { return f(a, b); }
function k1(f, a, b) { return f(a); }
function k3(f, a, b) { return f(a, b, 9); }
function kloop(f, a, b) { var r; for (var i = 0; i < 2; i++) r = f(a, b); return r; }
function knum(f, a, b) { return f(a, b) * 2; }
function kadd(f, a, b) { return 1 + f(a, b); }
function kmeth(o, a, b) { return o.m(a, b); }
function kstrict(f, a, b) { "use strict"; return f(a, b); }
function kvar(f, a, b) { var r = f(a, b); return r; }
function ktwice(f, a, b) { return [f(a, b), f(b, a)]; }
function kcond(f, a, b) { return f(a, b) ? "T" : "F"; }
function klocal(f, a, b) { var x = a + 0.5; var y = b * 2; return f(x, y); }
function kint(f, a, b) { var s = 0; for (var i = 0; i < 3; i++) s += f(i, 2); return s; }
var callers = [
  ["k2", function (f, a, b) { return k2(f, a, b); }],
  ["k1", function (f, a, b) { return k1(f, a, b); }],
  ["k3", function (f, a, b) { return k3(f, a, b); }],
  ["kloop", function (f, a, b) { return kloop(f, a, b); }],
  ["knum", function (f, a, b) { return knum(f, a, b); }],
  ["kadd", function (f, a, b) { return kadd(f, a, b); }],
  ["kmeth", function (f, a, b) { return kmeth({ m: f, x: "hx", H: 1 }, a, b); }],
  ["kstrict", function (f, a, b) { return kstrict(f, a, b); }],
  ["kvar", function (f, a, b) { return kvar(f, a, b); }],
  ["ktwice", function (f, a, b) { return ktwice(f, a, b); }],
  ["kcond", function (f, a, b) { return kcond(f, a, b); }],
  ["klocal", function (f, a, b) { return klocal(f, a, b); }],
  ["kint", function (f, a, b) { return kint(f, a, b); }]];

function vo(tag, v) {
  return { valueOf: function () { log.push(tag); return v; }, toString: function () { log.push(tag + "s"); return String(v); } };
}
var argSets = [
  function () { return [7, 1]; },
  function () { return [-0, 0]; },
  function () { return [NaN, 1]; },
  function () { return [2147483647, 1]; },
  function () { return [-2147483648, -1]; },
  function () { return [0.1, 0.2]; },
  function () { return ["s", 1]; },
  function () { return [vo("A", 3), vo("B", 4)]; },
  function () { return [null, undefined]; },
  function () { return [1n, 1]; },
  function () { return [Symbol.for("q"), 1]; },
  function () { return [{ get x() { log.push("gx"); return 1; }, length: 3, 1: "one" }, 1]; },
  function () { return [[1, 2, 3], 1]; },
  function () { return ["abc", 1]; },
  function () { return [true, false]; },
  function () { return [undefined, undefined]; }];

function show(v, depth) {
  if (v === null) return "null";
  if (v === globalThis) return "G";
  switch (typeof v) {
    case "number": return Object.is(v, -0) ? "-0" : String(v);
    case "string": return JSON.stringify(v);
    case "bigint": return v + "n";
    case "symbol": return "sym";
    case "function": return "fn";
    case "undefined": return "u";
    case "boolean": return String(v);
  }
  if (depth > 2) return "..";
  if (Array.isArray(v)) return "[" + v.map(function (x) { return show(x, (depth || 0) + 1); }).join() + "]";
  if (v.H) return "H";
  if (typeof v.valueOf === "function" && v.valueOf !== Object.prototype.valueOf) return "vo";
  if (Object.prototype.hasOwnProperty.call(v, "length")) return "lenobj";
  if ("x" in v) return "{x:" + show(v.x, (depth || 0) + 1) + "}";
  return "obj";
}
function frames(e) {
  if (!globalThis.revStack || !e || typeof e.stack !== "string") return "";
  return " @" + e.stack.split("\n").slice(1, 4).map(function (l) { return l.replace(/\(.*[\/\\]/, "(").replace(/<anonymous>|[\w-]+\.js/, "F").trim(); }).join("<");
}
function attempt(caller, f, args) {
  var cell;
  try { cell = show(caller(f, args[0], args[1])); }
  catch (e) { cell = "!" + (e && e.name ? e.name + ":" + e.message + frames(e) : show(e)); }
  if (log.length) { cell += " ~" + log.join(); log.length = 0; }
  gv = 5;
  return cell;
}

var trained = leaves[revMode % leaves.length][1];
for (var round = 0; round < 40; round++) {
  for (var ci = 0; ci < callers.length; ci++) attempt(callers[ci][1], trained, [7, 1]);
}
for (var pass = 0; pass < 2; pass++) {
  for (var ci = 0; ci < callers.length; ci++) {
    for (var li = 0; li < leaves.length; li++) {
      var row = [];
      for (var ai = 0; ai < argSets.length; ai++) row.push(attempt(callers[ci][1], leaves[li][1], argSets[ai]()));
      out.push(callers[ci][0] + "/" + leaves[li][0] + " " + row.join(" | "));
    }
  }
}
print(out.join("\n"));
