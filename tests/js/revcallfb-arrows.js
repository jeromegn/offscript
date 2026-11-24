// Fixture: arrow functions as observed call targets. An arrow that never
// reads its receiver is a direct target; one that reads `this`, `arguments`,
// `new.target` or `super` lexically keeps the ordinary call. Compared plain
// against trained by revcallfb_arrows_differential.
var revMode = globalThis.revMode || 0;
var out = [];
function makeAdd(k) { return (a) => a + k; }
function makeThis() { return (a) => typeof this + ":" + (this === globalThis) + ":" + (this && this.tag) + ":" + a; }
function makeArgs() { return (a) => arguments.length + ":" + arguments[0] + ":" + a; }
function Maker(tag) { this.tag = tag; this.own = (a) => this.tag + a; this.target = () => new.target === Maker; }
class Shape { constructor(n) { this.n = n; } area() { return this.n * 2; } }
class Square extends Shape { constructor(n) { super(n); this.up = (a) => super.area() + a; this.me = (a) => this.n + a; } }
var maker = new Maker("mk");
var square = new Square(4);
var holder = { tag: "holder" };
var callees = [
  ["add1", makeAdd(1)], ["add2", makeAdd(2)],
  ["this-global", makeThis()], ["this-holder", makeThis.call(holder)],
  ["args", makeArgs("x", "y")],
  ["own", maker.own], ["target", maker.target],
  ["super", square.up], ["me", square.me],
  ["plain", function (a) { return typeof this + ":" + a; }],
  ["strict", function (a) { "use strict"; return typeof this + ":" + a; }],
  ["leaf", (a) => a],
  ["nested", (a) => ((b) => a + b)(1)],
];
function callBare(f, a) { return f(a); }
function callDot(o, a) { return o.m(a); }
function callStrict(f, a) { "use strict"; return f(a); }
function callCall(f, o, a) { return f.call(o, a); }
function callOpt(f, a) { return f?.(a); }
function callLoop(f, n) { var s = ""; for (var i = 0; i < n; i++) s += f(i); return s; }
function attempt(run) { try { return String(run()); } catch (e) { return "!" + e.name; } }

var trained = callees[revMode % callees.length][1];
var trainedHolder = { tag: "trained", m: trained };
for (var round = 0; round < 40; round++) {
  attempt(function () { return callBare(trained, round); });
  attempt(function () { return callDot(trainedHolder, round); });
  attempt(function () { return callStrict(trained, round); });
  attempt(function () { return callCall(trained, holder, round); });
  attempt(function () { return callOpt(trained, round); });
  attempt(function () { return callLoop(trained, 3); });
}
for (var ci = 0; ci < callees.length; ci++) {
  var f = callees[ci][1];
  var o = { tag: "o" + ci, m: f };
  out.push(callees[ci][0] + " " + [
    attempt(function () { return callBare(f, 1); }),
    attempt(function () { return callDot(o, 2); }),
    attempt(function () { return callStrict(f, 3); }),
    attempt(function () { return callCall(f, holder, 4); }),
    attempt(function () { return callCall(f, 5, 5); }),
    attempt(function () { return callOpt(f, 6); }),
    attempt(function () { return callLoop(f, 2); })].join(" | "));
}
print(out.join("\n"));
