// Written by a nested function: never kept.
export let counter = 0;
export function bump() { counter++; }
// Reassigned by top-level code only.
export var config = { mode: "a" };
config = { mode: "b" };
export var later;
export function setLater(v) { later = v; }
export class Klass { static tag = "k"; }
export function fn() { return "fn"; }
export const value = 42;
export var undef;
export var list = [];
for (var i = 0; i < 3; i++) list.push(i);
export { i as early };
// A nested read during the module's evaluation sees each value.
export var phase = "one";
function readPhase() { return phase; }
export const phases = [];
phases.push(readPhase());
phase = "two";
phases.push(readPhase());
phase = "three";
export function currentPhase() { return readPhase(); }

// Use the same input shape as copyWithoutType in main.js. A linked unit's
// first extraction plan can name a different property in each module.
export function copyWithoutName(source, value) {
  var key, removed;
  var copy = {};
  for (key in source) {
    if (key === "name") removed = source[key];
    else copy[key] = source[key];
  }
  copy.exportedCopyValue = value;
  return [copy, removed, key];
}
