function assertEq(actual, expected, msg) {
  if (actual !== expected) {
    throw new Error(msg + ": expected " + JSON.stringify(expected) + ", got " + JSON.stringify(actual));
  }
}

function assertThrows(fn, msg) {
  let threw = false;
  try {
    fn();
  } catch (e) {
    threw = true;
  }
  if (!threw) throw new Error(msg + ": expected exception");
}

// 1. Computed property keys & .length read BEFORE property lookup (lazy atomization + slot-hint upgrade)
const objSmall1 = { alpha: 1, beta: 2, gamma: 3 };
const objSmall2 = { delta: 4, gamma: 30, alpha: 10, beta: 20 };
const objEmpty = {};
const objLarge = {
  k0: 0, k1: 1, k2: 2, k3: 3, k4: 4, k5: 5, k6: 6, k7: 7,
  alpha: 100, beta: 200, gamma: 300,
};

const compAlpha = "al" + "pha";
// Read .length first to ensure cached Number length_box does not block atomization.
assertEq(compAlpha.length, 5, "compAlpha length before lookup");
assertEq(objSmall1[compAlpha], 1, "first lookup atomizes + upgrades slot hint");
assertEq(compAlpha.length, 5, "compAlpha length after atomization");
assertEq(objSmall1[compAlpha], 1, "second lookup hits slot hint 0");
assertEq(objSmall2[compAlpha], 10, "lookup on different shape misses slot hint 0 and resolves slot 2");
assertEq(objLarge[compAlpha], 100, "lookup on large (>4) shape resolves slot 8");
assertEq(objEmpty[compAlpha], undefined, "lookup on empty object returns undefined");
assertEq(compAlpha === "alpha", true, "atomized computed key === literal");
assertEq(compAlpha === "gamma", false, "atomized computed key !== same-length literal");
assertEq(Object.hasOwn(objSmall1, compAlpha), true, "hasOwn on atomized computed key");
assertEq(Object.hasOwn(objEmpty, compAlpha), false, "hasOwn absent on empty object");
assertEq(compAlpha in objSmall2, true, "in operator on atomized key");

// 2. JSON.parse keys reused across shapes, equality, Set, and Map
const parsed = JSON.parse('{"alpha":7,"beta":8,"gamma":9,"customRuntimeKey":42}');
const pKeys = Object.keys(parsed);
assertEq(pKeys.length, 4, "parsed keys count");
assertEq(objSmall1[pKeys[0]], 1, "JSON key alpha on small1");
assertEq(objSmall2[pKeys[1]], 20, "JSON key beta on small2");
assertEq(objLarge[pKeys[2]], 300, "JSON key gamma on large");
assertEq(parsed[pKeys[3]], 42, "JSON runtime key on parsed");
assertEq(objSmall1[pKeys[3]], undefined, "JSON runtime key absent on small1");
assertEq(pKeys[0] === "alpha", true, "JSON key === literal");

// 3. Computed writes via set_property_or_array_value (atomized & non-atomized dynamic keys)
const targetWrite = {};
const wKey1 = "he" + "llo";
const wKey2 = "wo" + "rld";
targetWrite[wKey1] = 11;
targetWrite[wKey2] = 22;
assertEq(targetWrite.hello, 11, "computed write append 1");
assertEq(targetWrite.world, 22, "computed write append 2");
targetWrite[wKey1] = 111;
assertEq(targetWrite[wKey1], 111, "computed write overwrite via slot hint");

// Computed read/write with accessor on compact shape
const accObj = {};
let accBacked = 5;
Object.defineProperty(accObj, "alpha", {
  get() { return accBacked; },
  set(v) { accBacked = v * 2; },
  enumerable: true,
  configurable: true,
});
assertEq(accObj[compAlpha], 5, "computed getter read with atomized key");
accObj[compAlpha] = 9;
assertEq(accObj[compAlpha], 18, "computed setter write with atomized key");

// 4. for..in / Object.keys slot-hint reuse across shapes + null-prototype objects
const nullProto = Object.create(null);
nullProto.alpha = 77;
nullProto.beta = 88;
for (const k in objSmall1) {
  assertEq(objSmall2[k], objSmall1[k] * 10, "for-in cross-shape read " + k);
  assertEq(objEmpty[k], undefined, "for-in absent on empty " + k);
}
assertEq(nullProto[compAlpha], 77, "null-proto own hit");
assertEq(nullProto["ga" + "mma"], undefined, "null-proto absent");

// 5. Absent prototype probes (Vue __v_isRef / __v_raw & React $$typeof / then)
// Mix real refs (triggering multi-shape PIC) with many plain shapes lacking __v_isRef,
// then mutate Object.prototype.__v_isRef to test epoch invalidation!
function isRef(r) {
  return !!(r && r.__v_isRef === true);
}
function hasThen(v) {
  return typeof (v && v.then) === "function";
}
const refA = { __v_isRef: true, value: 1 };
const refB = { value: 2, __v_isRef: true, dep: null };
const refC = { a: 1, b: 2, __v_isRef: true };
const plainShapes = [
  {},
  { a: 1 },
  { a: 1, b: 2 },
  { a: 1, b: 2, c: 3 },
  { a: 1, b: 2, c: 3, d: 4 },
  { x: 1, y: 2, z: 3, w: 4, p: 5, q: 6, r: 7, s: 8 },
  { tag: "div", props: null, children: null, key: null, ref: null, shapeFlag: 1, patchFlag: 0, dynamicProps: null },
  Object.create(null),
];

for (let round = 0; round < 50; round++) {
  assertEq(isRef(refA), true, "isRef refA");
  assertEq(isRef(refB), true, "isRef refB");
  assertEq(isRef(refC), true, "isRef refC");
  for (let i = 0; i < plainShapes.length; i++) {
    assertEq(isRef(plainShapes[i]), false, "isRef plain " + i);
    assertEq(hasThen(plainShapes[i]), false, "hasThen plain " + i);
    assertEq(plainShapes[i]["__v_is" + "Ref"], undefined, "computed absent __v_isRef " + i);
  }
}

// Invalidate watched prototype chain by defining __v_isRef on Object.prototype!
Object.prototype.__v_isRef = true;
try {
  for (let i = 0; i < plainShapes.length - 1; i++) {
    assertEq(isRef(plainShapes[i]), true, "isRef sees Object.prototype.__v_isRef " + i);
    assertEq(plainShapes[i]["__v_is" + "Ref"], true, "computed read sees Object.prototype.__v_isRef " + i);
  }
  // Object.create(null) still does NOT inherit from Object.prototype
  assertEq(isRef(plainShapes[plainShapes.length - 1]), false, "null-proto unaffected by Object.prototype");
} finally {
  delete Object.prototype.__v_isRef;
}
for (let i = 0; i < plainShapes.length; i++) {
  assertEq(isRef(plainShapes[i]), false, "isRef restored after delete " + i);
  assertEq(plainShapes[i]["__v_is" + "Ref"], undefined, "computed read restored after delete " + i);
}

// 6. Proxy unconstrained fast-path + non-configurable invariant enforcement + accessor handler
const plainTarget = { foo: 1, bar: 2 };
const reactiveProxy = new Proxy(plainTarget, {
  get(t, k, r) {
    if (k === "__v_raw") return t;
    return Reflect.get(t, k, r);
  },
  set(t, k, v, r) {
    return Reflect.set(t, k, v, r);
  },
});
assertEq(reactiveProxy.__v_raw, plainTarget, "proxy __v_raw trap");
assertEq(reactiveProxy.foo, 1, "proxy foo read");
assertEq(reactiveProxy["ba" + "r"], 2, "proxy computed bar read");
assertEq(reactiveProxy["miss" + "ing"], undefined, "proxy computed absent read");
reactiveProxy["ba" + "r"] = 22;
assertEq(plainTarget.bar, 22, "proxy computed set");

// Proxy invariant MUST still throw for non-configurable non-writable own property!
const lockedTarget = {};
Object.defineProperty(lockedTarget, "fixed", { value: 99, writable: false, configurable: false });
const badProxy = new Proxy(lockedTarget, {
  get() { return 123; },
  set() { return true; },
});
assertThrows(() => badProxy.fixed, "proxy get invariant on non-configurable non-writable");
assertThrows(() => badProxy["fix" + "ed"], "proxy computed get invariant");
assertThrows(() => { badProxy.fixed = 123; }, "proxy set invariant");

// Proxy handler with getter for `get` trap
let trapGetterCalls = 0;
const accHandler = {};
Object.defineProperty(accHandler, "get", {
  get() {
    trapGetterCalls++;
    return (t, k) => t[k] + 100;
  },
  configurable: true,
});
const accProxy = new Proxy({ a: 5 }, accHandler);
assertEq(accProxy.a, 105, "proxy accessor handler trap");
assertEq(trapGetterCalls, 1, "proxy accessor handler getter called once");

// 7. Map & Set mixed StaticString / String / rope / atomized keys
const m = new Map();
const s = new Set();
const keys = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta"];
for (let i = 0; i < keys.length; i++) {
  const dyn = keys[i].slice(0, 2) + keys[i].slice(2);
  m.set(dyn, i + 1);
  s.add(keys[i]);
}
for (let i = 0; i < keys.length; i++) {
  const fresh = ("X" + keys[i] + "Y").slice(1, 1 + keys[i].length);
  assertEq(m.get(keys[i]), i + 1, "map static lookup " + i);
  assertEq(m.get(fresh), i + 1, "map fresh slice lookup " + i);
  assertEq(s.has(fresh), true, "set fresh slice lookup " + i);
  assertEq(s.has(fresh), true, "set cached hash lookup " + i);
}
// Rope key in Map/Set
let ropeKey = "part";
for (let i = 0; i < 20; i++) ropeKey += "-chunk" + i;
m.set(ropeKey, 999);
assertEq(m.get(ropeKey.slice(0, 4) + ropeKey.slice(4)), 999, "map rope key lookup");

// 8. SSR HTML string concatenation & narrow leaf copies across lengths 0..64 + Latin-1 + UTF-16
const lens = [0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 24, 31, 32, 48, 64];
for (let i = 0; i < lens.length; i++) {
  const n = lens[i];
  const payload = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-_".slice(0, n);
  const dynPayload = ("_" + payload + "_").slice(1, 1 + n);
  const tag1 = `<div class="${dynPayload}" data-n="${n}">${payload}</div>`;
  const tag2 = '<div class="' + dynPayload + '" data-n="' + n + '">' + payload + "</div>";
  assertEq(tag1, tag2, "template vs concat len " + n);
  assertEq(tag1.length, 12 + n + 10 + String(n).length + 2 + n + 6, "html len " + n);
}
assertEq(`<span>${"café"}</span>`, "<span>café</span>", "latin1 template concat");
assertEq(`<span>${"日本語"}</span>`, "<span>日本語</span>", "utf16 template concat");
assertEq("a" + ("b" + "c") + "d", "abcd", "short concat chain");

print("atomized-key-lookups ok");
