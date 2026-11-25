function check(condition, message) {
  if (!condition) throw new Error(message);
}
function text(value) {
  return ("x" + value + "_").slice(1, -1);
}

// These strings collide under the collection's full 32-bit FNV hash.
const first = "syCEUIaq";
const second = "djUIqzjW";
const object = {};
const other = {};
const symbol = Symbol("same");
const map = new Map();
const set = new Set();
const keys = [object, other, first, text(second), -0, NaN, 17, 42n,
  symbol, null, undefined, "é", text("漢😀"), text("Ā")];
for (let i = 0; i < keys.length; i++) {
  map.set(keys[i], i);
  set.add(keys[i]);
  check(map.get(keys[i]) === i && set.has(keys[i]), "insertion " + i);
}
for (let i = 0; i < 80; i++) {
  map.set({}, i);
  set.add({});
}
const probes = [object, other, text(first), second, +0, Number("x"), Number("17"),
  BigInt("42"), symbol, null, undefined, text("é"), "漢😀", "Ā"];
for (let i = 0; i < probes.length; i++) {
  check(map.get(probes[i]) === i && set.has(probes[i]), "indexed hit " + i);
}
check(!set.has({}) && !map.has(Symbol("same")), "distinct identity");
check(map.delete(text(first)) && set.delete(text(first)), "delete collision");
check(!map.has(first) && !set.has(first) && map.get(second) === 3 && set.has(second),
  "other colliding key survives");
map.set(first, 123);
set.add(first);
check(Array.from(map.keys()).pop() === first && Array.from(set).pop() === first,
  "reinsertion order");
const size = map.size;
map.set(+0, "zero").set(Number("invalid"), "nan");
set.add(+0).add(Number("invalid"));
check(map.size === size && set.size === size, "SameValueZero count");
check(map.get(-0) === "zero" && map.get(NaN) === "nan", "SameValueZero update");
check(1 / Array.from(set)[3] === Infinity, "positive zero stored");
