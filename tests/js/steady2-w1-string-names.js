function assert(condition, message) {
  if (!condition) throw new Error(message);
}

function read(receiver, key) {
  return receiver[key];
}

function freshKey(suffix) {
  return "w1RuntimeKey" + suffix;
}

const lateKey = freshKey("k".repeat(70));
const parent = { __proto__: null };
const receiver = Object.create(Object.create(parent));
for (let i = 0; i < 24; i++) assert(read(receiver, lateKey) === undefined, "unregistered miss");
parent[lateKey] = 42;
for (let i = 0; i < 24; i++) assert(read(receiver, lateKey) === 42, "local inherited key");

// A linked eval can give an existing map-local spelling a canonical offset.
const dynamicEval = globalThis.eval;
if (typeof dynamicEval === "function") {
  const evalRead = dynamicEval("(function (object) { return object." + lateKey + "; })");
  assert(evalRead(receiver) === 42, "eval sees the map-local property");
  assert(read(receiver, lateKey) === 42, "computed read sees the promoted property");
}
delete parent[lateKey];
assert(read(receiver, lateKey) === undefined, "promoted property was deleted");

const newName = freshKey("n".repeat(70));
for (let i = 0; i < 24; i++) assert(read(receiver, newName) === undefined, "absent before eval");
if (typeof dynamicEval === "function") {
  const evalWrite = dynamicEval("(function (object) { object." + newName + " = 57; })");
  evalWrite(parent);
} else {
  parent[newName] = 57;
}
assert(read(receiver, newName) === 57, "newly linked name invalidates the miss");
receiver[newName] = 61;
assert(read(receiver, newName) === 61, "own name takes precedence");

const own = { nodeType: 1, "café": 2, "🐹": 3 };
for (let i = 0; i < 24; i++) {
  assert(read(own, ["node", "Type"].join("")) === 1, "fresh ASCII key");
  assert(read(own, ["ca", "fé"].join("")) === 2, "fresh Latin-1 key");
  assert(read(own, "a🐹b".slice(1, 3)) === 3, "fresh UTF-16 view");
  assert(read(own, freshKey(i)) === undefined, "fresh absent key");
}

// These unequal spellings have the same UTF-16 FNV-1a hash and length.
const collisions = { w1WPkefuk: 71, w1GIsadtY: 72 };
for (let i = 0; i < 24; i++) {
  assert(read(collisions, ["w1", "WPkefuk"].join("")) === 71, "first colliding spelling");
  assert(read(collisions, ["w1", "GIsadtY"].join("")) === 72, "second colliding spelling");
}
