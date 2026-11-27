"use strict";
// Top-level bindings read and written by hot functions, as a classic script
// (js_regressions) and as an ES module in every tier (src/module_sites.rs
// tests): never-written bindings cached per module record, TDZ before
// initialization, `const` assignment, shadowing and nested closures.
const out = [];
function log(value) { out.push(String(value)); }
function attempt(f) { try { return f(); } catch (error) { return error.constructor.name; } }

// TDZ: hoisted readers run hot before the bindings exist.
function readLater() { return later; }
function readLaterConst() { return laterConst.v; }
function readLaterClass() { return new LaterClass(2).twice(); }
let tdz = 0;
for (let i = 0; i < 40; i++) {
  if (attempt(readLater) === "ReferenceError") tdz++;
  if (attempt(readLaterConst) === "ReferenceError") tdz++;
  if (attempt(readLaterClass) === "ReferenceError") tdz++;
}
log("tdz " + tdz);
let later = 1;
const laterConst = { v: 2 };
class LaterClass { constructor(x) { this.x = x; } twice() { return this.x * 2; } }
let sum = 0;
for (let i = 0; i < 400; i++) sum += readLater() + readLaterConst() + readLaterClass();
log("after " + sum);

// Never-written bindings: functions, arrows, consts holding objects.
function round(v) { return v + 0.5 | 0; }
const lim = (v, l, h) => Math.max(Math.min(v, h), l);
const TABLE = [3, 1, 4, 1, 5];
const OPTIONS = { scale: 3 };
function scaled(i) { return lim(round(i * 1.5), 0, 50) * OPTIONS.scale + TABLE[i % TABLE.length]; }
let total = 0;
for (let i = 0; i < 2000; i++) total += scaled(i);
// Identity and mutation of a cached object stay those of the binding.
OPTIONS.scale = 4;
for (let i = 0; i < 2000; i++) total += scaled(i);
log("constants " + total + " " + (TABLE === TABLE) + " " + OPTIONS.scale);

// `const` assignment throws a TypeError in every tier, and leaves the value.
const fixed = 10;
function assignFixed(v) { fixed = v; }
let typeErrors = 0;
for (let i = 0; i < 300; i++) if (attempt(() => assignFixed(i)) === "TypeError") typeErrors++;
log("const " + typeErrors + " " + fixed);

// Mutable top-level bindings: compound assignments from hot functions.
let counter = 0;
var accumulated = 0;
let lastSeen = null;
function bump(v) { counter++; accumulated += v; lastSeen = v; return counter; }
function snapshot() { return counter + accumulated + (lastSeen === null ? 0 : lastSeen); }
let mixed = 0;
for (let i = 0; i < 3000; i++) { bump(i & 7); mixed = (mixed + snapshot()) % 1000003; }
log("mutable " + counter + " " + accumulated + " " + lastSeen + " " + mixed);

// A var initialized repeatedly in a top-level loop is not a constant.
const seen = [];
function readLoopVar() { return loopVar; }
for (let i = 0; i < 3; i++) { var loopVar = i * 10; for (let j = 0; j < 200; j++) readLoopVar(); seen.push(readLoopVar()); }
log("loop var " + seen.join(","));

// Shadowing: a parameter, a block binding and a closure binding reuse
// top-level names; each reference reads its own binding.
let shade = "top";
function shadowParam(shade) { return shade; }
function shadowBlock(flag) { if (flag) { const shade = "block"; return shade; } return shade; }
function shadowClosure() { let shade = "closure"; return () => shade; }
const closureShade = shadowClosure();
let shades = "";
for (let i = 0; i < 300; i++) {
  const s = shadowParam("param") + shadowBlock(i & 1) + closureShade() + shade;
  if (i === 0 || i === 299) shades += s + ";";
}
shade = "changed";
log("shadow " + shades + shadowBlock(0) + " " + closureShade());

// Nested closures over function locals and top-level bindings.
let created = 0;
function makeCounter(step) {
  let count = 0;
  created++;
  function inc() { count += step; return count + created; }
  function dec() { count -= step; return count; }
  return { inc, dec };
}
const a = makeCounter(1), b = makeCounter(3);
let closures = 0;
for (let i = 0; i < 2000; i++) closures += (i & 1 ? a.inc() : b.inc()) - (i % 7 === 0 ? a.dec() : 0);
log("closures " + closures + " " + a.dec() + " " + b.dec());

console.log(out.join("\n"));
