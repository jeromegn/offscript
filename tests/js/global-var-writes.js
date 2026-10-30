// Top-level loops over global vars and assignments to global bindings.
var out = [];
var sum = 0;
for (var i = 0; i < 5; i++) sum += i;
out.push(sum, i, globalThis.sum, globalThis.i);
globalThis.sum = 100;
sum += 1;
out.push(sum, globalThis.sum);
implicitGlobal = 1;
for (var k = 0; k < 3; k++) implicitGlobal += k;
out.push(implicitGlobal, delete globalThis.implicitGlobal, typeof implicitGlobal);
implicitGlobal = 7;
out.push(implicitGlobal);
var seen = [];
Object.defineProperty(globalThis, "implicitGlobal", { get() { return "getter"; }, set(v) { seen.push(v); }, configurable: true });
implicitGlobal = 8;
implicitGlobal += "!";
out.push(implicitGlobal, seen.join());
var frozenVar = 1;
Object.defineProperty(globalThis, "frozenVar", { writable: false });
frozenVar = 2;
frozenVar += 3;
out.push(frozenVar, (function () { "use strict"; try { frozenVar = 4; return "no error"; } catch (e) { return e.constructor.name; } })());
let counter = 0;
for (var j = 0; j < 4; j++) counter++;
out.push(counter);
const fixed = 1;
out.push((function () { try { fixed = 2; return "no error"; } catch (e) { return e.constructor.name; } })());
var fns = [];
for (var v = 0; v < 3; v++) fns.push(function () { return v; });
out.push(fns.map(function (f) { return f(); }).join());
var lets = [];
for (let w = 0; w < 3; w++) lets.push(function () { return w; });
out.push(lets.map(function (f) { return f(); }).join());
var trace = "";
outer: for (var a = 0; a < 3; a++) {
  for (var b = 0; b < 3; b++) {
    { let inner = a * 10 + b; if (b === 1) continue outer; trace += inner + ","; }
  }
}
out.push(trace);
function update() { for (var n = 0; n < 3; n++) { sum += n; counter += n; } return [sum, counter].join(); }
out.push(update());
function strictMissing() { "use strict"; try { missingGlobal = 1; return "no error"; } catch (e) { return e.constructor.name; } }
out.push(strictMissing(), typeof missingGlobal);
print(out.join(" | "));
