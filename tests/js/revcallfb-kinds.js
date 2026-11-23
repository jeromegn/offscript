// Reviewer fixture (revcallfb): every caller form against every callee kind.
// The unit test revcallfb_differential trains it per mode, then compares a
// plain eager compile with one given trained or injected call feedback.
var revMode = globalThis.revMode || 0;
var out = [];
function id(x) { return x; }
function decl(a, b) { return id(a) + b; }
var expr = function (a, b) { return id(a) - b; };
var arrow = (a, b) => id(a) * 2 + b + typeof this;
var obj = { meth(a, b) { return id(a) + b + (this === obj ? "o" : typeof this); }, get g() { return id(1); }, set g(v) { id(v); } };
function* gen(a, b) { yield id(a); yield b; }
async function asy(a, b) { return id(a) + b; }
class K { constructor(a, b) { this.v = id(a) + b; } static s(a, b) { return id(a) + b + typeof this; } m(a, b) { return id(a) + b + (this instanceof K); } }
class D extends K { constructor(a, b) { super(a, b); id(a); } m(a, b) { return "D" + super.m(id(a), b); } }
function sloppyThis(a, b) { return id(a) + b + (this === globalThis ? "G" : typeof this); }
function strictThis(a, b) { "use strict"; return id(a) + b + typeof this; }
function usesArgs(a, b) { return id(arguments.length) + ":" + Array.prototype.join.call(arguments); }
function defaults(a, b = id(5), c = a + b) { return a + b + c; }
function rest(a, ...r) { return id(a) + ":" + r.length; }
function five(a, b, c, d, e) { return id(a) + [b, c, d, e].join(); }
function thrower(a, b) { if (b === 1) throw new Error("boom " + id(a)); return a; }
function newTarget(a, b) { return id(a) + ":" + (new.target === undefined) + ":" + (this === globalThis); }
function ctor(a, b) { if (this && this !== globalThis) this.v = id(a) + b; return id(a); }
var bound = decl.bind(null, 10);
var getterFn = Object.getOwnPropertyDescriptor(obj, "g").get;

function c2(f, a) { return f(a, 1); }
function cm(o, a) { return o.m(a, 1); }
function cs(o, a) { var f = o.fn; return f(a, 1); }
function cstrict(f, a) { "use strict"; return f(a, 1); }
function c0(f) { return f(); }
function c1(f, a) { return f(a); }
function c6(f, a) { return f(a, 1, 2, 3, 4, 5); }
function copt(f, a) { return f?.(a, 1); }
function cnew(f, a) { return new f(a, 1); }
function cspread(f, a) { var xs = [a, 1]; return f(...xs); }
function ctag(f, a) { return f`x${a}y`; }
function cwith(o, a) { with (o) { return fn(a, 1); } }
function ccall(f, a) { return f.call(obj, a, 1); }
function cuni(f, a) { var s = "ééé😀"; return f(a, 1) + s.length; }

var callees = [["decl", decl], ["expr", expr], ["arrow", arrow], ["meth", obj.meth], ["gen", gen],
  ["asy", asy], ["K", K], ["D", D], ["Ks", K.s], ["Km", K.prototype.m], ["Dm", D.prototype.m],
  ["sloppyThis", sloppyThis], ["strictThis", strictThis], ["usesArgs", usesArgs], ["defaults", defaults],
  ["rest", rest], ["five", five], ["thrower", thrower], ["newTarget", newTarget], ["ctor", ctor],
  ["bound", bound], ["getterFn", getterFn]];
var callers = [
  ["c2", function (f, a) { return c2(f, a); }],
  ["cm", function (f, a) { return cm({ m: f }, a); }],
  ["cs", function (f, a) { return cs({ fn: f }, a); }],
  ["cstrict", function (f, a) { return cstrict(f, a); }],
  ["c0", function (f, a) { return c0(f); }],
  ["c1", function (f, a) { return c1(f, a); }],
  ["c6", function (f, a) { return c6(f, a); }],
  ["copt", function (f, a) { return copt(f, a); }],
  ["cnew", function (f, a) { return cnew(f, a); }],
  ["cspread", function (f, a) { return cspread(f, a); }],
  ["ctag", function (f, a) { return ctag(f, a); }],
  ["cwith", function (f, a) { return cwith({ fn: f }, a); }],
  ["ccall", function (f, a) { return ccall(f, a); }],
  ["cuni", function (f, a) { return cuni(f, a); }]];

function show(v) {
  if (v === null) return "null";
  if (typeof v === "object") {
    if (typeof v.next === "function") { var parts = []; for (var x of v) parts.push(x); return "gen[" + parts.join() + "]"; }
    if (typeof v.then === "function") return "promise";
    if (v instanceof K) return "K{" + v.v + "}";
    if ("v" in v) return "obj{" + v.v + "}";
    return "obj";
  }
  if (typeof v === "function") return "fn";
  return typeof v + ":" + String(v);
}
function attempt(caller, f, a) {
  try { return show(caller(f, a)); } catch (e) { return "!" + e.name + ":" + e.message; }
}

// Training: every caller sees one callee, chosen by the mode.
var trained = callees[revMode % callees.length][1];
for (var round = 0; round < 40; round++) {
  for (var ci = 0; ci < callers.length; ci++) attempt(callers[ci][1], trained, 7);
}
// Then every pair, twice (the second after the first has run each site).
for (var pass = 0; pass < 2; pass++) {
  for (var ci = 0; ci < callers.length; ci++) {
    var row = [];
    for (var fi = 0; fi < callees.length; fi++) row.push(callees[fi][0] + "=" + attempt(callers[ci][1], callees[fi][1], 7));
    out.push(callers[ci][0] + " " + row.join(" | "));
  }
}

// Stack and depth through a monomorphic site.
function stackThrow(v) { if (v === null) throw new Error("st"); return v; }
function stackCall(f, v) { var r = f(v); return r; }
for (var si = 0; si < 40; si++) stackCall(stackThrow, si);
try { stackCall(stackThrow, null); } catch (e) {
  out.push("stack " + String(e.stack).split("\n").map(function (l) { return l.replace(/\(.*[\/\\]/, "(").replace(/<anonymous>|[\w-]+\.js/, "F").trim(); }).slice(0, 3).join(" < "));
}
var deepest = 0;
function dive(self, n) { deepest = n; return self(self, n + 1) + 1; }
for (var di = 0; di < 3; di++) { try { dive(dive, 0); } catch (e) { out.push("depth " + e.name + " " + (globalThis.revDepth ? deepest : "n")); } }
print(out.join("\n"));
