"use strict";
// Direct eval in a module's functions reads and writes top-level bindings
// by name; a direct eval anywhere keeps the module's bindings uncached.
// Run as a module only (src/module_sites.rs tests): whole-program
// compiles, which js_regressions makes, have no direct eval.
const out = [];
function log(value) { out.push(String(value)); }
let state = 1;
const fixedObject = { n: 5 };
function evalRead(name) { return eval(name); }
function evalWrite(v) { eval("state = v"); return state; }
function evalLocal(v) { eval("var local = v * 2"); return typeof local; }
function hotRead() { return state + fixedObject.n; }
let total = 0;
for (let i = 0; i < 500; i++) {
  total += hotRead();
  if (i % 50 === 0) total += evalWrite(i);
  total += evalRead("state");
}
log("eval " + total + " " + state + " " + evalLocal(3) + " " + evalRead("fixedObject.n"));
// Strict eval code cannot declare a binding in the enclosing scope.
function evalDeclare() { eval("var declared = 1"); return typeof declared; }
let undeclared = 0;
for (let i = 0; i < 200; i++) if (evalDeclare() === "undefined") undeclared++;
log("declared " + undeclared);
// A name only eval text writes is still a mutable top-level binding.
let viaEval = 0;
function readViaEval() { return viaEval; }
let reads = 0;
for (let i = 0; i < 300; i++) { if (i % 100 === 0) eval("viaEval = " + i); reads += readViaEval(); }
log("eval-written " + reads + " " + viaEval);
try { eval("fixedObject = 1"); } catch (error) { log(error.constructor.name); }
var serial;
function increment() { return ++serial; }
serial = 7;
if (increment() !== 8 || evalRead("serial") !== 8) throw new Error("eval counter");
eval("serial = 1");
if (increment() !== 2) throw new Error("eval write");
console.log(out.join("\n"));
