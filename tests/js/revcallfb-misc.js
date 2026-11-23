// Reviewer fixture (revcallfb): receivers, call depth and call forms through
// trained sites. Compared plain against trained by revcallfb_misc_differential.
var revMode = globalThis.revMode || 0;
var out = [];
function id(x) { return x; }
function sloppyRecv(a) { return typeof this + ":" + (this instanceof Number) + ":" + (this === globalThis) + ":" + id(a); }
function strictRecv(a) { "use strict"; return typeof this + ":" + (this === undefined) + ":" + id(a); }
function leafSloppy(a) { return typeof this; }
function leafStrict(a) { "use strict"; return typeof this; }
function leafThisProp(a) { return this.tag; }
var targets = [sloppyRecv, strictRecv, leafSloppy, leafStrict, leafThisProp];
var names = ["sloppyRecv", "strictRecv", "leafSloppy", "leafStrict", "leafThisProp"];

function callDot(o, a) { return o.m(a); }
function callOptObj(o, a) { return o?.m(a); }
function callOptFn(o, a) { return o.m?.(a); }
function callKey(o, k, a) { return o[k](a); }
function callStrictDot(o, a) { "use strict"; return o.m(a); }
function callBare(f, a) { return f(a); }
function callComma(o, a) { return (0, o.m)(a); }
function callApply(f, o, a) { return f.apply(o, [a]); }

var protos = [Number.prototype, String.prototype, Boolean.prototype, BigInt.prototype, Symbol.prototype, Object.prototype];
function install(f) { for (var i = 0; i < protos.length; i++) Object.defineProperty(protos[i], "m", { value: f, configurable: true, writable: true }); }
function attempt(run) { try { return String(run()); } catch (e) { return "!" + e.name; } }
var receivers = [function () { return { tag: "obj" }; }, function () { return 5; }, function () { return "s"; }, function () { return true; },
  function () { return 1n; }, function () { return Symbol.iterator; }, function () { return null; }, function () { return undefined; },
  function () { return [1]; }, function () { return function () {}; }];

var trained = targets[revMode % targets.length];
install(trained);
var trainedHolder = { tag: "holder" };
for (var round = 0; round < 40; round++) {
  attempt(function () { return callDot(trainedHolder, round); });
  attempt(function () { return callOptObj(trainedHolder, round); });
  attempt(function () { return callOptFn(trainedHolder, round); });
  attempt(function () { return callKey(trainedHolder, "m", round); });
  attempt(function () { return callStrictDot(trainedHolder, round); });
  attempt(function () { return callBare(trained, round); });
  attempt(function () { return callComma(trainedHolder, round); });
  attempt(function () { return callApply(trained, trainedHolder, round); });
}
for (var ti = 0; ti < targets.length; ti++) {
  install(targets[ti]);
  for (var ri = 0; ri < receivers.length; ri++) {
    var make = receivers[ri];
    out.push(names[ti] + " r" + ri + " " + [
      attempt(function () { return callDot(make(), 1); }),
      attempt(function () { return callOptObj(make(), 1); }),
      attempt(function () { return callOptFn(make(), 1); }),
      attempt(function () { return callKey(make(), "m", 1); }),
      attempt(function () { return callStrictDot(make(), 1); }),
      attempt(function () { return callBare(targets[ti], make()); }),
      attempt(function () { return callComma(make(), 1); }),
      attempt(function () { return callApply(targets[ti], make(), 1); })].join(" | "));
  }
}
for (var i = 0; i < protos.length; i++) delete protos[i].m;

// Call depth through sites that training makes direct.
var deepest = 0;
function divePlain(self, n) { deepest = n; var r = self(self, n + 1); return r; }
function diveNumber(self, n) { deepest = n; return self(self, n + 1) * 2; }
function divePlus(self, n) { deepest = n; return 1 + self(self, n + 1); }
var diveHolder = { m: function (o, n) { deepest = n; var r = o.m(o, n + 1); return r; } };
function diveA(a, b, n) { deepest = n; return b(b, a, n + 1) + 1; }
function diveB(a, b, n) { deepest = n; return b(b, a, n + 1) + 1; }
function depth(label, run) {
  for (var round = 0; round < 3; round++) {
    deepest = 0;
    try { run(); out.push(label + " returned"); } catch (e) { out.push(label + " " + e.name + " " + (globalThis.revDepth ? deepest : "n")); }
  }
}
depth("divePlain", function () { return divePlain(divePlain, 0); });
depth("diveNumber", function () { return diveNumber(diveNumber, 0); });
depth("divePlus", function () { return divePlus(divePlus, 0); });
depth("diveMethod", function () { return diveHolder.m(diveHolder, 0); });
depth("diveMutual", function () { return diveA(diveA, diveB, 0); });
print(out.join("\n"));
