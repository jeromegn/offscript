function assert(condition, message) {
  if (!condition) throw new Error(message);
}

function makeChain(depth) {
  const levels = [];
  let parent = null;
  for (let i = 0; i < depth; i++) {
    parent = { __proto__: parent, other: i };
    levels.unshift(parent);
  }
  return { receiver: { __proto__: parent, marker: 41 }, levels };
}

function read(receiver, key) {
  return receiver[key];
}

function warmMiss(receiver, key) {
  for (let i = 0; i < 24; i++) assert(read(receiver, key) === undefined, "expected a miss");
}

const dataKey = "w1Data";
const getterKey = "w1Getter";
const replacementKey = "w1Replacement";
const proxyKey = "w1Proxy";
const localKey = "w1Local" + "q".repeat(70);
for (let depth = 0; depth < 6; depth++) {
  const { receiver, levels } = makeChain(6);
  const level = levels[depth];

  warmMiss(receiver, dataKey);
  level.w1Data = depth;
  assert(read(receiver, dataKey) === depth, "data property at level " + depth);
  delete level.w1Data;
  warmMiss(receiver, dataKey);

  warmMiss(receiver, getterKey);
  Object.defineProperty(level, getterKey, {
    configurable: true,
    get() { return this.marker + depth; }
  });
  assert(read(receiver, getterKey) === 41 + depth, "getter receiver at level " + depth);
  delete level[getterKey];

  warmMiss(receiver, localKey);
  level[localKey] = depth;
  assert(read(receiver, localKey) === depth, "map-local key at level " + depth);
  delete level[localKey];
  warmMiss(receiver, localKey);

  warmMiss(receiver, replacementKey);
  const previousParent = Object.getPrototypeOf(level);
  const replacement = { __proto__: previousParent, w1Replacement: depth };
  if (depth % 2 === 0) Object.setPrototypeOf(level, replacement);
  else Reflect.setPrototypeOf(level, replacement);
  assert(read(receiver, replacementKey) === depth, "replacement at level " + depth);

  warmMiss(receiver, proxyKey);
  warmMiss(receiver, localKey);
  let calls = 0;
  const proxy = new Proxy(replacement, {
    get(target, key, actualReceiver) {
      calls++;
      assert(actualReceiver === receiver, "proxy receiver");
      if (key === proxyKey || key === localKey) return 42;
      return Reflect.get(target, key, actualReceiver);
    }
  });
  Object.setPrototypeOf(level, proxy);
  assert(read(receiver, proxyKey) === 42, "known name through proxy at level " + depth);
  assert(read(receiver, localKey) === 42, "uninterned name through proxy at level " + depth);
  assert(calls === 2, "proxy calls");
}

const { receiver: deep, levels } = makeChain(10);
levels[9].w1Data = 73;
levels[9][localKey] = 74;
assert(read(deep, dataKey) === 73 && read(deep, localKey) === 74, "deep chain fallback");

const wrapper = Object.create(new String("abc"));
assert(read(wrapper, String(1)) === "b", "string exotic prototype");
const array = Object.create([11, 12]);
assert(read(array, String(1)) === 12, "array prototype");
const typed = Object.create(new Uint8Array([21, 22]));
assert(read(typed, String(1)) === 22, "typed array prototype");

const { receiver: enumerated, levels: enumLevels } = makeChain(6);
const keys = { w1Enumerated: 0 };
function readEnumerated(target) {
  for (const key in keys) return target[key];
}
for (let i = 0; i < 24; i++) assert(readEnumerated(enumerated) === undefined, "enumerated miss");
Object.defineProperty(enumLevels[5], "w1Enumerated", {
  get() { return this.marker; }
});
assert(readEnumerated(enumerated) === 41, "enumerated getter receiver");

const firstChain = makeChain(6);
const secondChain = makeChain(6);
secondChain.levels[5].w1Data = 81;
secondChain.levels[5][localKey] = 82;
warmMiss(firstChain.receiver, dataKey);
warmMiss(firstChain.receiver, localKey);
assert(read(secondChain.receiver, dataKey) === 81, "known miss is scoped to one chain");
assert(read(secondChain.receiver, localKey) === 82, "local miss is scoped to one chain");

const intrinsic = Object.create({});
const intrinsicKey = "w1Intrinsic";
warmMiss(intrinsic, intrinsicKey);
try {
  Object.prototype.w1Intrinsic = 83;
  assert(read(intrinsic, intrinsicKey) === 83, "terminal intrinsic mutation");
} finally {
  delete Object.prototype.w1Intrinsic;
}
