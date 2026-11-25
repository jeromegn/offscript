function check(condition, message) {
  if (!condition) throw new Error(message);
}
function name(parts) {
  return parts.join("");
}

const key = name(["steady", "Late", "Alpha"]);
const otherKey = name(["steady", "Late", "Beta"]);
const missing = name(["steady", "Absent", "Name"]);
const object = {};
for (let i = 0; i < 15; i++) {
  check(object[key] === undefined && !(otherKey in object), "initial miss");
}
// Whole-module JS tests have no eval; the page host exercises the late units.
globalThis.__steadyS4Object = object;
const canEval = typeof globalThis.eval === "function";
if (canEval) globalThis.eval("__steadyS4Object.steadyLateAlpha = 17");
else object[key] = 17;
check(object[key] === 17, "previous miss resolves after first unit");
check(!(otherKey in object), "second miss before index insertion");
if (canEval) globalThis.eval("__steadyS4Object.steadyLateBeta = 23");
else object[otherKey] = 23;
check(object[otherKey] === 23, "previous miss resolves after second unit");
check(object[key] === 17 && object[missing] === undefined, "old hit and new miss");

for (let i = 0; i < 1100; i++) {
  const computed = name(["steady", "Runtime", i]);
  check(object[computed] === undefined, "miss before admission");
  object[computed] = i;
  check(object[computed] === i, "lookup after admission");
}
let visited = 0;
for (const field in object) {
  if (visited === 0) check(field === key && object[field] === 17, "first for-in key");
  if (visited === 1) check(field === otherKey && object[field] === 23, "second for-in key");
  if (visited > 1) check(object[field] === visited - 2, "dynamic for-in key");
  visited++;
}
check(visited === 1102, "enumeration count");
const lengthKey = name(["len", "gth"]);
check(key[lengthKey] === 15 && otherKey[lengthKey] === 14, "computed string length");
