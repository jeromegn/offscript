"use strict";
// Getters that only return a top-level binding, as a classic script
// (js_regressions) and as an ES module in every tier (src/module_sites.rs
// tests). A module's getter learns where its binding is from the first call
// that finds it; everything a call would show must stay the same.
function check(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + ": " + String(actual) + " !== " + String(expected));
}
function error(run, type, label) {
  try { run(); } catch (e) { check(e instanceof type, true, label + " type"); return e; }
  throw new Error(label + ": did not throw");
}
const HOT = 200;
const named = (o) => o.value;
const keyed = (o, k) => o[k];
function define(get) { return Object.defineProperty({}, "value", { configurable: true, enumerable: true, get }); }

// The dead zone throws on every read, then the same closures see the value.
const early = define(() => later), earlyFunction = define(function () { return later; });
for (let i = 0; i < HOT; i++) {
  check(error(() => named(early), ReferenceError, "TDZ").message.includes("later"), true, "TDZ name");
  error(() => keyed(earlyFunction, "value"), ReferenceError, "TDZ keyed");
}
let later = 0;
for (let i = 0; i < HOT; i++) {
  later = i;
  check(named(early), i, "live named");
  check(keyed(earlyFunction, "value"), i, "live keyed");
}

// Every representation; 4 is the payload of the uninitialized marker.
for (const value of [0, -0, 4, NaN, 1.5, 2147483648, true, false, "", "x", null, undefined, 4n, Symbol.iterator, check]) {
  later = value;
  check(named(early), value, "value");
  check({ ...early }.value, value, "spread");
  check(Object.create(early).value, value, "inherited");
  check(Reflect.get(early, "value", 5), value, "Reflect.get");
  check(Object.getOwnPropertyDescriptor(early, "value").get(), value, "explicit call");
  check(new Proxy(early, {}).value, value, "proxy without traps");
}

// Two getters, neither may take the other's place; one body, many closures.
let left = "l", right = "r";
const pair = { get left() { return left; }, get right() { return right; } };
const closures = [];
for (let i = 0; i < 4; i++) closures.push(define(() => right));
for (let i = 0; i < HOT; i++) {
  left = "l" + i; right = "r" + i;
  check(pair.left, left, "left"); check(pair.right, right, "right");
  check(closures[i & 3].value, right, "closure");
}

// A global's accessor that itself reads module bindings, directly and
// through a getter: its place must not be learned for the outer getter.
const direct = () => left;
let accessorCalls = 0;
Object.defineProperty(globalThis, "bindingGetterGlobal", {
  configurable: true, get() { accessorCalls++; return direct() + pair.right + accessorCalls; }
});
const outer = define(() => bindingGetterGlobal);
for (let i = 1; i <= HOT; i++) check(named(outer), left + right + i, "global accessor");
check(accessorCalls, HOT, "global accessor calls");
delete globalThis.bindingGetterGlobal;
error(() => named(outer), ReferenceError, "deleted global");

// Observable order: traps, conversions and lookalike getters still run.
const log = [];
const trapped = new Proxy(early, {
  get(target, key, receiver) { log.push("get " + String(key)); return Reflect.get(target, key, receiver); }
});
const key = { toString() { log.push("key"); later = "from key"; return "value"; } };
check(keyed(early, key), "from key", "key converts before the read");
check(trapped[key], "from key", "trap value");
check(log.join(), "key,key,get value", "order");
let calls = 0;
const touch = () => { calls++; return left; };
const alike = {
  get called() { return touch(); }, get self() { return this; }, get wrote() { return left = left + "!"; },
  get both() { return left, right; }, get type() { return typeof left; }
};
left = "a";
for (let i = 0; i < HOT; i++) {
  check(alike.called, left, "called"); check(alike.self, alike, "receiver");
  const before = left; check(alike.wrote, before + "!", "wrote");
  check(alike.both, right, "comma"); check(alike.type, "string", "typeof");
}
check(calls, HOT, "calls");

// Reflection and redefinition of a hot getter.
const shown = define(function get(a, b, c) { return left; });
for (let i = 0; i < HOT; i++) check(shown.value, left, "shown");
const get = Object.getOwnPropertyDescriptor(shown, "value").get;
check(get.length, 3, "arity"); check(get.name, "get", "name"); check(new get() instanceof get, true, "construct");
Object.defineProperty(shown, "value", { get: () => right });
check(named(shown), right, "another getter");
Object.defineProperty(shown, "value", { value: 9 });
check(named(shown), 9, "data property");

// Shadowing at several depths, and block bindings of one name.
let shadow = "module";
const inner = (() => { let shadow = "function"; { let shadow = "block"; return define(() => shadow); } })();
const outermost = (() => (() => (() => define(() => shadow))())())();
for (let i = 0; i < HOT; i++) { check(inner.value, "block", "inner"); check(outermost.value, "module", "module"); }

console.log("module binding getters ok");
