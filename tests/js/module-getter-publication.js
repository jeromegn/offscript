"use strict";
// Getters whose call runs other getters before it returns. In a module, a
// getter that only returns a binding keeps the binding's place after a call
// (fs_learn_getter): it must never keep the place that a nested getter, an
// earlier failed read or another closure of its own code reported. Run as a
// classic script (js_regressions) and as a module in every tier
// (src/module_sites.rs tests).
function check(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + ": " + String(actual) + " !== " + String(expected));
}
function throws(run, type, label) {
  try { run(); } catch (error) { check(error instanceof type, true, label + " type"); return; }
  throw new Error(label + ": did not throw");
}
const HOT = 60;
function define(get) { return Object.defineProperty({}, "value", { configurable: true, enumerable: true, get }); }
function onGlobal(name, get) { Object.defineProperty(globalThis, name, { configurable: true, get }); }

// A failed read reports its site and leaves no result. Neither the next
// getter nor the failed one itself may take anything wrong from it.
let first = "first", second = "second";
const failing = define(() => late), afterFailure = define(() => first);
for (let i = 0; i < HOT; i++) {
  throws(() => failing.value, ReferenceError, "dead zone");
  check(afterFailure.value, first, "after a failed read");
}
let late = "late";
for (let i = 0; i < HOT; i++) {
  late = "late" + i; first = "first" + i;
  check(failing.value, late, "initialized");
  check(afterFailure.value, first, "still its own");
}

// A global's accessor reads fresh getters each time, so that they report
// during the outer call: before, after and instead of one another.
const fresh = (which) => which ? define(() => first) : define(() => second);
let mode = 0;
onGlobal("publicationGlobal", () => {
  if (mode === 0) return fresh(1).value;
  if (mode === 1) return fresh(0).value + fresh(1).value;
  if (mode === 2) { fresh(1).value; fresh(0).value; return "neither"; }
  // The nested read fails, and the failure is handled inside the call.
  try { return define(() => never).value; } catch (error) { return error instanceof ReferenceError ? "caught" : "wrong"; }
});
const outers = [];
for (let i = 0; i < 4; i++) outers.push(define(() => publicationGlobal));
for (let i = 0; i < HOT; i++) {
  first = "f" + i; second = "s" + i;
  for (mode = 0; mode < 4; mode++) {
    const expected = [first, second + first, "neither", "caught"][mode];
    check(outers[mode].value, expected, "own mode " + mode);
    check(outers[i & 3].value, expected, "shared mode " + mode);
  }
}
let never;

// Closures of one code, one read inside the other's call. Their common
// parameter makes each closure's scope its own.
const twins = (tag) => ({ tag, get value() { return twinGlobal; } });
const outerTwin = twins("outer"), innerTwin = twins("inner");
let nesting = 0;
onGlobal("twinGlobal", () => {
  if (nesting === 1) { nesting = 0; return first + innerTwin.value; }
  return second;
});
for (let i = 0; i < HOT; i++) {
  first = "x" + i; second = "y" + i;
  nesting = 1;
  check(outerTwin.value, first + second, "outer twin");
  check(innerTwin.value, second, "inner twin");
}

// The same with a module binding at another depth of blocks: each closure
// of the loop body has an environment of its own between it and the module.
const perIteration = [];
for (let i = 0; i < 3; i++) {
  let own = i;
  perIteration.push({ shared: define(() => first), own: define(() => own), keep: () => own++ });
}
for (let i = 0; i < HOT; i++) {
  first = i;
  for (const [index, one] of perIteration.entries()) {
    check(one.shared.value, first, "shared binding");
    check(one.own.value, index + i, "own binding");
    one.keep();
  }
}

// One closure in several places: a getter of two objects, a plain function,
// a method and a constructor's prototype getter.
const alias = () => second;
const one = define(alias), two = define(alias), plain = { alias };
class Holder { get value() { return second; } }
const holder = new Holder(), inherited = Object.create(holder);
for (let i = 0; i < HOT; i++) {
  second = i;
  check(alias(), i, "plain call");
  check(one.value, i, "one"); check(plain.alias(), i, "method call"); check(two.value, i, "two");
  check(holder.value, i, "class getter"); check(inherited.value, i, "inherited class getter");
  check(Reflect.get(Holder.prototype, "value", null), i, "null receiver");
}

// Recursion through a getter that is still learning ends in a RangeError and
// leaves nothing behind.
const recursive = define(() => recursionGlobal);
let recursing = true;
onGlobal("recursionGlobal", () => recursing ? recursive.value : first);
for (let i = 0; i < 3; i++) {
  recursing = true;
  throws(() => recursive.value, RangeError, "recursion");
  recursing = false; first = "end" + i;
  check(recursive.value, first, "after recursion");
  check(define(() => second).value, second, "new getter after recursion");
}

// The global changes under getters that have been read many times.
onGlobal("publicationGlobal", () => second);
second = "replaced";
check(outers[0].value, "replaced", "replaced accessor");
Object.defineProperty(globalThis, "publicationGlobal", { configurable: true, value: 7 });
check(outers[1].value, 7, "data property");
for (const name of ["publicationGlobal", "twinGlobal", "recursionGlobal"]) delete globalThis[name];
throws(() => outers[2].value, ReferenceError, "deleted global");
throws(() => outerTwin.value, ReferenceError, "deleted twin global");

console.log("module getter publication ok");
