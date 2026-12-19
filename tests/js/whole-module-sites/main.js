// A module graph compiled as one whole program (src/module_bundle.rs):
// each module's variable sites, the cached reads of bindings that never
// change once initialized or that only top-level code writes, and import
// reads that follow such bindings across modules, cycles included.
import { counter, bump, config, later, setLater, Klass, fn, value, undef, list, early, phases, currentPhase } from "./lib.js";
import * as ns from "./lib.js";
import { again, star, value as viaStar } from "./mid.js";
import { seen, seenConst, aState } from "./cycle-a.js";
import { peek, peekConst } from "./cycle-b.js";
import { bumpN as bumpA, readN as readA, readTag as tagA, readK as kA } from "./priv-a.js";
import { bumpN as bumpB, readN as readB, readTag as tagB, readK as kB } from "./priv-b.js";

// Sharing the copy helper must preserve each unit's literal filters,
// relocated name and write site, even with an identical source shape.
function copyWithoutType(source, value) {
  var key, removed;
  var copy = {};
  for (key in source) {
    if (key === "type") removed = source[key];
    else copy[key] = source[key];
  }
  copy.localCopyValue = value;
  return [copy, removed, key];
}
for (let n = 0; n < 24; n++) {
  const row = {name: "item", type: n, rank: 3};
  const a = ns.copyWithoutName(row, n);
  const b = copyWithoutType(row, n + 1);
  if (a[1] !== "item" || b[1] !== n || a[2] !== "rank" || b[2] !== "rank" ||
      a[0].type !== n || b[0].name !== "item" || a[0].exportedCopyValue !== n ||
      b[0].localCopyValue !== n + 1 ||
      Object.keys(a[0]).join() !== "type,rank,exportedCopyValue" ||
      Object.keys(b[0]).join() !== "name,rank,localCopyValue") throw Error("copy plan");
  const one = {name: "only"};
  const x = ns.copyWithoutName(one, n), y = copyWithoutType(one, n);
  if (x[1] !== "only" || x[0].name !== undefined || y[1] !== undefined || y[0].name !== "only")
    throw Error("single-field copy plan");
}

// A missing member of a cached module object can determine a predicate.
// The object's own properties and prototype chain are still mutable.
function maybeCall(value) {
  if (hooks.action != null) return hooks.action(value);
  return value;
}
function enabled() {
  if (hooks.debug) return true;
  return false;
}
let beforeHooks;
try { maybeCall(0); } catch (error) { beforeHooks = error.name; }
if (beforeHooks !== "ReferenceError") throw Error("uninitialized module object");
const hooks = { ready: 1 };
for (let i = 0; i < 16; i++) {
  if (maybeCall(i) !== i || enabled()) throw Error("unexpected hook");
}
hooks.action = x => x + 1;
hooks.debug = "yes";
if (maybeCall(8) !== 9 || !enabled()) throw Error("own hook");
delete hooks.action;
delete hooks.debug;
if (maybeCall(8) !== 8 || enabled()) throw Error("deleted hook");
const base = {};
Object.setPrototypeOf(hooks, base);
for (let i = 0; i < 16; i++) if (maybeCall(i) !== i) throw Error("new prototype");
let calls = 0;
Object.defineProperty(base, "action", {
  configurable: true,
  get() { calls++; return x => x * 3; }
});
if (maybeCall(4) !== 12 || calls !== 2) throw Error("inherited hook");
delete base.action;
if (maybeCall(4) !== 4) throw Error("deleted inherited hook");
Object.setPrototypeOf(hooks, null);
Object.defineProperty(hooks, "debug", { get() { calls++; return true; } });
if (!enabled() || calls !== 3) throw Error("debug accessor");

const out = [];
function log(value) { out.push(String(value)); }

function read() {
  return [counter, config.mode, later, Klass.tag, fn(), value, undef, list.length, early,
    again, star.leaf, ns.value, viaStar].map(String).join(",");
}
let total = 0;
for (let i = 0; i < 2000; i++) total += read().length;
log("read " + read() + " " + total);
bump();
setLater("x");
for (let i = 0; i < 2000; i++) total += read().length;
log("after " + read() + " " + total);

// A module's own nested reads during its evaluation, then after it.
log("phases " + phases.join(",") + " " + currentPhase());

// Imports read inside a cycle while the exporter evaluates, then after.
log("cycle " + seen.join(",") + " " + seenConst + " " + peek() + " " + peekConst() + " " + aState);

// Private and constant bindings of the same names in two modules.
bumpA(); bumpA(); bumpB();
for (let i = 0; i < 1000; i++) { readA(); readB(); }
log("private " + readA() + " " + readB() + " " + tagA() + " " + tagB() + " " + kA() + " " + kB());

// A parameter of the imported name: every read of the name is not the
// import's.
function shadow(fn) { return () => fn; }
let shadowed = "";
for (let i = 0; i < 1000; i++) shadowed = shadow("param")() + "/" + fn();
log("shadow " + shadowed);

// Imports stay immutable.
function writeImport() { value = 1; }
try { writeImport(); } catch (error) { log("write " + error.constructor.name + " " + value); }

// Reading a constant is still a normal binding lookup. The shortcut for
// an empty string must preserve strict equality and + with the default hint.
function withSuffix(x) { return x + emptySuffix; }
function isEmpty(x) { if (x === emptySuffix) return true; return false; }
let beforeSuffix;
try { withSuffix("early"); } catch (e) { beforeSuffix = e.name; }
if (beforeSuffix !== "ReferenceError") throw Error("uninitialized suffix");
const emptySuffix = "";
let hints = "";
const converted = {
  [Symbol.toPrimitive](hint) { hints += hint; return "value"; }
};
if (!isEmpty("") || !isEmpty("abc".slice(1, 1)) || isEmpty("text") ||
    isEmpty(new String("")) || isEmpty(0) || isEmpty(null) || isEmpty(converted) || hints)
  throw Error("strict string comparison coerced an operand");
if (withSuffix(converted) !== "value" || hints !== "default" ||
    withSuffix("雪") !== "雪" || withSuffix(-0) !== "0" ||
    withSuffix(42n) !== "42" || withSuffix(undefined) !== "undefined")
  throw Error("empty suffix coercion");
let symbolError;
try { withSuffix(Symbol("token")); } catch (e) { symbolError = e.name; }
if (symbolError !== "TypeError") throw Error("implicit Symbol coercion");

const delta = 5;
function plusDelta(x) { return x + delta; }
function equalsDelta(x) { if (x === delta) return true; return false; }
if (plusDelta(5) !== 10 || plusDelta("5") !== "55" || !equalsDelta(5) || equalsDelta("5"))
  throw Error("nonstring constant fallback");

const letter = "x";
function withLetter(x) { return x + letter; }
function isLetter(x) { if (x === letter) return true; return false; }
if (withLetter("z") !== "zx" || !isLetter("ax".slice(1)) || isLetter("y"))
  throw Error("nonempty string constant");

function appendIfString(accumulator, piece) {
  if (typeof piece === "string") accumulator += piece;
  return accumulator;
}
if (appendIfString("abc", "def") !== "abcdef" || appendIfString(2, "x") !== "2x" ||
    appendIfString(converted, "x") !== "valuex" || hints !== "defaultdefault" ||
    appendIfString(2, new String("x")) !== 2)
  throw Error("guarded append");

console.log(out.join("\n"));

// A var can be observed both before and inside its initializer. A cached
// lookup may keep the object only after the initializer has returned.
function readHoisted() { return hoisted; }
if (readHoisted() !== undefined) throw Error("var before declaration");
var hoisted = { prior: readHoisted(), count: 1 };
if (readHoisted() !== hoisted || hoisted.prior !== undefined)
  throw Error("var during initialization");
hoisted.count++;
if (readHoisted().count !== 2) throw Error("var object identity");

// These bindings can change even without an explicit assignment expression.
function readLoopValue() { return loopValue; }
for (let i = 0; i < 4; ++i) {
  var loopValue = i + 1;
  if (readLoopValue() !== i + 1) throw Error("var in a loop");
}
function readRepeat() { return repeated; }
var repeated = 1;
if (readRepeat() !== 1) throw Error("first declaration");
var repeated = 2;
if (readRepeat() !== 2) throw Error("second declaration");
function readIterated() { return iterated; }
for (var iterated of [1, 2, 3]) {
  if (readIterated() !== iterated) throw Error("var iteration");
}
function readShadowed() { return shadowedVar; }
function makeReader(shadowedVar) { return () => shadowedVar; }
var shadowedVar = 5;
if (readShadowed() !== 5 || makeReader(7)() !== 7 || makeReader(9)() !== 9)
  throw Error("var in different scopes");
