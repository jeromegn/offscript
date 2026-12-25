// A module graph whose bindings hot functions read across tiers
// (src/module_sites.rs tests): live bindings the exporter changes after
// readers were promoted, TDZ of imports in a cycle, re-exports, writes to
// imports, two records of one source and a collection between reads.
import { counter, bump, label, setLabel, Shape, area, frozen } from "./lib.js";
import * as lib from "./lib.js";
import { plus, renamed, Shape as Again, counter as viaStar } from "./mid.js";
import { cycleA, aValue, earlyReads, pending, advance } from "./cycle-a.js";
import { current } from "./cycle-b.js";
import { touch as touchOne, box as boxOne } from "./twin-a.js";
import { touch as touchTwo, box as boxTwo } from "./twin-b.js";

const out = [];
function log(value) { out.push(String(value)); }
function attempt(f) { try { return f(); } catch (error) { return error.constructor.name; } }
function collect() {
  if (typeof JAWSM === "object") JAWSM.collectGarbage();
  else if (typeof gc === "function") gc();
}

// Live bindings: readers run hot, then the exporter changes the values.
function readCounter() { return counter; }
function readLabel() { return label; }
function readStar() { return viaStar + lib.counter; }
let live = 0;
for (let i = 0; i < 3000; i++) {
  if (i % 250 === 0) bump(i);
  if (i === 1500) setLabel("second");
  live += readCounter() + readStar() + readLabel().length;
}
log("live " + live + " " + readCounter() + " " + readLabel() + " " + lib.label);

// Reparsed bodies have their own reference IDs. Keep a multibyte literal
// before the module reads and shadow both bindings in the nested closure.
var fixedNumber = 13, arrayCheck = Array.isArray;
function checkScope(i) {
  const shadow = (counter, fixedNumber) => counter + fixedNumber;
  const list = ["☃", counter, fixedNumber, shadow(i, i)];
  return arrayCheck(list) && list[1] === lib.counter && list[2] === 13 && list[3] === i * 2;
}
for (let i = 0; i < 100; i++) {
  bump(1);
  if (!checkScope(i)) throw new Error("shadowed module read");
}
bump(-100);

// Re-exports, a renamed one and a class through two paths.
let viaMid = 0;
for (let i = 0; i < 2000; i++) viaMid += plus(i, 1) + renamed(i) + area(new Shape(i & 3)) + new Again(1).side;
log("reexports " + viaMid + " " + (Shape === Again) + " " + (renamed === lib.double));

// Imports are immutable bindings: writing one throws a TypeError, from a
// hot function too, and leaves the exporter's value.
function writeImport(v) { counter = v; }
function writeImported(v) { frozen.n = v; return frozen.n; }
let typeErrors = 0;
for (let i = 0; i < 300; i++) if (attempt(() => writeImport(i)) === "TypeError") typeErrors++;
log("import writes " + typeErrors + " " + counter + " " + writeImported(7));

// The cycle: cycle-b read cycle-a's bindings before they existed.
let cycle = 0;
for (let i = 0; i < 1000; i++) cycle += cycleA(i) + aValue.n;
log("cycle " + earlyReads() + " " + cycle);
for (let i = 0; i < 30; i++) {
  const pair = current();
  if (pair[0] !== pending || pair[1] !== i) throw new Error("live import");
  advance();
}

// Two module records of one source keep their own bindings.
let twins = 0;
for (let i = 0; i < 1000; i++) twins += touchOne() * 2 + (i % 3 === 0 ? touchTwo() : 0);
log("twins " + twins + " " + boxOne.hits + " " + boxTwo.hits + " " + (boxOne !== boxTwo));

// typeof shares the sites' cells: a live import, a TDZ, and a name that
// another function binds, which here is global or nothing at all.
function bindsElsewhere() { const boundElsewhere = 1; return () => typeof boundElsewhere; }
function typeofElsewhere() { return typeof boundElsewhere; }
function typeofPending() { return typeof typeofLater; }
function typeofImports() { return typeof counter + typeof Shape + typeof lib; }
function checkTypeof(elsewhere, later) {
  for (let i = 0; i < 100; i++) {
    const seen = [typeofElsewhere(), attempt(typeofPending), typeofImports(), bindsElsewhere()()].join();
    if (seen !== elsewhere + "," + later + ",numberfunctionobject,number") throw new Error("typeof: " + seen);
  }
}
checkTypeof("undefined", "ReferenceError");
let typeofLater = "ready";
checkTypeof("undefined", "string");
globalThis.boundElsewhere = true;
checkTypeof("boolean", "string");
delete globalThis.boundElsewhere;
checkTypeof("undefined", "string");

// A collection may drop cached copies; reads still see the bindings.
const before = [boxOne, frozen, Shape];
collect();
let after = 0;
for (let i = 0; i < 1000; i++) after += touchOne() + readCounter();
log("collected " + after + " " + (before[0] === boxOne) + " " + (before[1] === frozen) + " " + (before[2] === Shape));
bump(1);
log("final " + readCounter() + " " + counter + " " + lib.counter);

// An update-only var starts at undefined. A sibling shadow is independent.
var serial, owner;
function increment() { return ++serial; }
function next() { return serial++; }
function decrement() { return --serial; }
function readOwner() { return owner; }
function shadow(serial, owner) { return [++serial, owner]; }
if (!Number.isNaN(next()) || readOwner() !== undefined) throw new Error("hoist");
serial = 2, owner = {};
for (let i = 0; i < 40; i++) {
  const local = shadow(i, i);
  if (increment() !== i + 3 || next() !== i + 3 || decrement() !== i + 3
      || local[0] !== i + 1 || local[1] !== i || readOwner() !== owner) {
    throw new Error("captured counter");
  }
}
console.log(out.join("\n"));
