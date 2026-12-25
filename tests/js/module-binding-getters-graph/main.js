// lib.js evaluates first and reads this module's binding through the cycle.
import { count, bump, views, dead } from "./lib.js";
import * as lib from "./lib.js";
export let late = "late";
export function setLate(value) { late = value; }
// Getters of an import: the exporter owns the binding.
const own = { get count() { return count; }, get late() { return late; }, get lib() { return lib; } };
function check(actual, expected, label) {
  if (!Object.is(actual, expected)) throw new Error(label + ": " + String(actual) + " !== " + String(expected));
}
check(dead, 100, "dead zone through an import");
for (let i = 1; i <= 200; i++) {
  bump();
  setLate(i);
  check(own.count, i, "import");
  check(lib.count, i, "namespace");
  check(views.count, i, "exporter");
  check(views.late, i, "cycle import");
  check(own.late, i, "own export");
  check(own.lib, lib, "namespace binding");
}
console.log("module getter graph ok");
