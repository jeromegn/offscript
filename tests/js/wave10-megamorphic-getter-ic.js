"use strict";

function assertEq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(label + ": expected " + expected + ", got " + actual);
  }
}

// 1. 8-shape megamorphic own-data reads (target at slot 0..7)
const ownShapes = [
  { target: 10, a: 1 },
  { a: 1, target: 20, b: 2 },
  { a: 1, b: 2, target: 30, c: 3 },
  { a: 1, b: 2, c: 3, target: 40 },
  { p: 1, q: 2, r: 3, s: 4, target: 50 },
  { p: 1, q: 2, r: 3, s: 4, t: 5, target: 60 },
  { u1: 1, u2: 2, u3: 3, u4: 4, u5: 5, u6: 6, target: 70 },
  { v1: 1, v2: 2, v3: 3, v4: 4, v5: 5, v6: 6, v7: 7, target: 80 },
];

function readMegaOwn(arr, rounds) {
  let sum = 0;
  for (let r = 0; r < rounds; r++) {
    for (let i = 0; i < arr.length; i++) {
      sum += arr[i].target;
    }
  }
  return sum;
}
// 10+20+30+40+50+60+70+80 = 360; 360 * 500 = 180000
assertEq(readMegaOwn(ownShapes, 500), 180000, "8-shape megamorphic own-data");

// 2. 8-shape depth-1 prototype method calls (object-literal & ES6 class prototypes + empty-shape instances)
const litProtos = [];
const litInstances = [];
for (let i = 0; i < 8; i++) {
  const proto = {};
  for (let pad = 0; pad < i; pad++) {
    proto["pad_" + pad] = pad;
  }
  const bonus = i + 1;
  proto.calc = function (x) {
    return this.v + x + bonus;
  };
  litProtos.push(proto);
  const inst = Object.create(proto);
  for (let f = 0; f < (i % 4); f++) {
    inst["own_" + i + "_" + f] = f;
  }
  inst.v = (i + 1) * 10;
  litInstances.push(inst);
}

function callMegaLitMethods(arr, rounds) {
  let sum = 0;
  for (let r = 0; r < rounds; r++) {
    for (let i = 0; i < arr.length; i++) {
      sum += arr[i].calc(2);
    }
  }
  return sum;
}
// Each i: (i+1)*10 + 2 + (i+1) = 11*(i+1) + 2; sum_{i=0..7} = 11*36 + 16 = 412; 412 * 400 = 164800
assertEq(callMegaLitMethods(litInstances, 400), 164800, "8-shape object-literal proto methods");

class C0 { step(n) { return this.a + n + 1; } }
class C1 { p0() {} step(n) { return this.b + n + 2; } }
class C2 { p0() {} p1() {} step(n) { return this.c + n + 3; } }
class C3 { p0() {} p1() {} p2() {} step(n) { return this.d + n + 4; } }
class C4 { step(n) { return 10 + n; } } // zero own fields (shape.id == 0)
class C5 { p0() {} step(n) { return 20 + n; } } // zero own fields
class C6 { p0() {} p1() {} step(n) { return this.e + n + 7; } }
class C7 { p0() {} p1() {} p2() {} p3() {} step(n) { return this.f + n + 8; } }

const clsInstances = [
  Object.assign(new C0(), { a: 1 }),
  Object.assign(new C1(), { x: 0, b: 2 }),
  Object.assign(new C2(), { x: 0, y: 0, c: 3 }),
  Object.assign(new C3(), { w: 0, x: 0, y: 0, d: 4 }),
  new C4(),
  new C5(),
  Object.assign(new C6(), { k1: 0, e: 7 }),
  Object.assign(new C7(), { m1: 0, m2: 0, f: 8 }),
];

function callMegaClassMethods(arr, rounds) {
  let sum = 0;
  for (let r = 0; r < rounds; r++) {
    for (let i = 0; i < arr.length; i++) {
      sum += arr[i].step(3);
    }
  }
  return sum;
}
// i=0:5, i=1:7, i=2:9, i=3:11, i=4:13, i=5:23, i=6:17, i=7:19 => sum = 104; 104 * 400 = 41600
assertEq(callMegaClassMethods(clsInstances, 400), 41600, "8-shape ES6 class proto methods");

// 3. Monomorphic & 8-shape own and prototype accessor getters (verifying `this === receiver`)
let cjsLiveValue = 7;
const cjsExports = { tag: 100 };
Object.defineProperty(cjsExports, "value", {
  enumerable: true,
  configurable: true,
  get() {
    if (this !== cjsExports) throw new Error("own getter bad receiver");
    return cjsLiveValue + this.tag;
  },
});
Object.defineProperty(cjsExports, "fn", {
  enumerable: true,
  configurable: true,
  get() {
    if (this !== cjsExports) throw new Error("own method getter bad receiver");
    const base = cjsLiveValue;
    return function (delta) {
      if (this !== cjsExports) throw new Error("cjs fn bad this");
      return this.tag + base + delta;
    };
  },
});
Object.defineProperty(cjsExports, "writeOnly", {
  configurable: true,
  set(_v) {},
});

function readCjsExports(exp, rounds) {
  let sum = 0;
  for (let i = 0; i < rounds; i++) {
    if (i === 250) cjsLiveValue = 19;
    sum += exp.value + exp.fn(1) + (exp.writeOnly === undefined ? 1 : 0);
  }
  return sum;
}
// i=0..249 (250 iters): value=107, fn(1)=108, writeOnly=1 => 216 * 250 = 54000
// i=250..499 (250 iters): value=119, fn(1)=120, writeOnly=1 => 240 * 250 = 60000
// total = 114000
assertEq(readCjsExports(cjsExports, 500), 114000, "monomorphic CJS live-export own getters");

// Monomorphic depth-1 prototype getter + method
class HeaderLike {
  constructor(raw) {
    this._raw = raw;
  }
  get count() {
    if (!(this instanceof HeaderLike)) throw new Error("proto getter bad receiver");
    return this._raw.length;
  }
  at(idx) {
    return this._raw[idx];
  }
}

function readMonoProtoGetter(h, rounds) {
  let sum = 0;
  for (let i = 0; i < rounds; i++) {
    sum += h.count + h.at(i & 1);
  }
  return sum;
}
const hl = new HeaderLike([10, 30]);
// per pair of iters: (2 + 10) + (2 + 30) = 44; 250 pairs = 11000
assertEq(readMonoProtoGetter(hl, 500), 11000, "monomorphic depth-1 proto getter & method");

// Web/Fetch internal-slot ($AnyrefArray) URL / Headers prototype getters & methods if present
if (typeof URL === "function" && typeof Headers === "function") {
  const u = new URL("http://example.com/items/42?mode=fast");
  const h = new Headers({ "x-wave": "10a" });
  let webAcc = 0;
  for (let i = 0; i < 300; i++) {
    if (u.pathname === "/items/42" && h.get("x-wave") === "10a") {
      webAcc += 1;
    }
  }
  assertEq(webAcc, 300, "URL/Headers internal-slot proto getter & method");
}

// 8-shape megamorphic own getters & 8-shape depth-1 prototype getters
const megaOwnGetters = [];
const megaProtoGetters = [];
for (let i = 0; i < 8; i++) {
  const ownObj = {};
  for (let f = 0; f < i; f++) ownObj["f" + f] = f;
  ownObj.seed = (i + 1) * 3;
  Object.defineProperty(ownObj, "g", {
    enumerable: true,
    configurable: true,
    get() {
      if (this !== ownObj) throw new Error("mega own getter receiver mismatch");
      return this.seed + 5;
    },
  });
  megaOwnGetters.push(ownObj);

  const p = {};
  for (let f = 0; f < i; f++) p["p" + f] = f;
  Object.defineProperty(p, "pg", {
    enumerable: true,
    configurable: true,
    get() {
      if (this === p || this !== inst) throw new Error("mega proto getter receiver mismatch");
      return this.seed * 2 + i;
    },
  });
  const inst = Object.create(p);
  for (let f = 0; f < (i % 5); f++) inst["k" + i + "_" + f] = f;
  inst.seed = i + 10;
  megaProtoGetters.push(inst);
}

function readMegaGetters(ownArr, protoArr, rounds) {
  let sum = 0;
  for (let r = 0; r < rounds; r++) {
    for (let i = 0; i < 8; i++) {
      sum += ownArr[i].g + protoArr[i].pg;
    }
  }
  return sum;
}
// ownObj[i].g = 3*(i+1)+5 => sum_{0..7} = 3*36 + 40 = 148
// protoArr[i].pg = 2*(i+10)+i = 3*i + 20 => sum_{0..7} = 3*28 + 160 = 244
// total per round = 392; 392 * 300 = 117600
assertEq(readMegaGetters(megaOwnGetters, megaProtoGetters, 300), 117600, "8-shape own & proto getters");

// 4. Dynamic `obj[k]` reads across 8 shapes (own data, own getter, proto data, proto getter)
function readDynamicBracket(ownData, litInst, ownGet, protoGet, rounds) {
  const kTarget = ["tar", "get"].join("");
  const kCalc = ["ca", "lc"].join("");
  const kOwnG = String.fromCharCode(103); // "g"
  const kProtoG = ["p", "g"].join("");
  let sum = 0;
  for (let r = 0; r < rounds; r++) {
    for (let i = 0; i < 8; i++) {
      const fn = litInst[i][kCalc];
      sum += ownData[i][kTarget] + fn.call(litInst[i], 2) + ownGet[i][kOwnG] + protoGet[i][kProtoG];
    }
  }
  return sum;
}
// per round: 360 + 412 + 148 + 244 = 1164; 1164 * 300 = 349200
assertEq(
  readDynamicBracket(ownShapes, litInstances, megaOwnGetters, megaProtoGetters, 300),
  349200,
  "dynamic obj[k] across 8 shapes"
);

// 5. Mid-loop prototype & own mutations (replace method, convert to getter, delete, __proto__ swap)
function testMidLoopMutations() {
  const baseProto = {
    m() {
      return this.x + 1000;
    },
  };
  const midProto = Object.create(baseProto);
  midProto.m = function () {
    return this.x + 10;
  };
  const altProto = {
    m() {
      return this.x + 500;
    },
  };
  const item = Object.create(midProto);
  item.x = 5;

  const kM = ["m", ""].join("");
  let total = 0;
  for (let i = 0; i < 400; i++) {
    if (i === 100) {
      // In-place prototype method value replacement
      midProto.m = function () {
        return this.x + 20;
      };
    } else if (i === 200) {
      // Redefine prototype data method into a prototype accessor getter!
      Object.defineProperty(midProto, "m", {
        configurable: true,
        get() {
          const self = this;
          return function () {
            if (self !== item) throw new Error("mutated proto getter bad this");
            return self.x + 30;
          };
        },
      });
    } else if (i === 300) {
      // Delete from midProto so lookup falls through to depth-2 baseProto.m!
      delete midProto.m;
    } else if (i === 350) {
      // Reassign receiver __proto__ to altProto!
      Object.setPrototypeOf(item, altProto);
    }
    total += item.m() + item[kM]();
  }
  // 0..99 (100): (15 + 15) = 30 * 100 = 3000
  // 100..199 (100): (25 + 25) = 50 * 100 = 5000
  // 200..299 (100): (35 + 35) = 70 * 100 = 7000
  // 300..349 (50): (1005 + 1005) = 2010 * 50 = 100500
  // 350..399 (50): (505 + 505) = 1010 * 50 = 50500
  // sum = 166000
  assertEq(total, 166000, "mid-loop prototype mutations");
}
testMidLoopMutations();

// 6. Proxy receivers: both trap-bearing Proxies and passthrough Proxies (`this === proxy`)
function testProxies() {
  const backing = { base: 40 };
  Object.defineProperty(backing, "ownSelf", {
    enumerable: true,
    configurable: true,
    get() {
      return this;
    },
  });
  const proto = {};
  Object.defineProperty(proto, "protoSelf", {
    enumerable: true,
    configurable: true,
    get() {
      return this;
    },
  });
  Object.setPrototypeOf(backing, proto);

  const passthrough = new Proxy(backing, {});
  const trapped = new Proxy(backing, {
    get(target, prop, receiver) {
      if (receiver !== trapped) throw new Error("proxy trap receiver mismatch");
      if (prop === "base") return target.base + 9;
      return Reflect.get(target, prop, receiver);
    },
  });

  const kOwnSelf = ["own", "Self"].join("");
  const kProtoSelf = ["proto", "Self"].join("");
  const kBase = ["ba", "se"].join("");

  let ok = 0;
  for (let i = 0; i < 250; i++) {
    if (passthrough.ownSelf !== passthrough) throw new Error("passthrough dot ownSelf !== proxy");
    if (passthrough.protoSelf !== passthrough) throw new Error("passthrough dot protoSelf !== proxy");
    if (passthrough[kOwnSelf] !== passthrough) throw new Error("passthrough bracket ownSelf !== proxy");
    if (passthrough[kProtoSelf] !== passthrough) throw new Error("passthrough bracket protoSelf !== proxy");
    if (trapped.ownSelf !== trapped) throw new Error("trapped ownSelf !== proxy");
    if (trapped.protoSelf !== trapped) throw new Error("trapped protoSelf !== proxy");
    ok += passthrough[kBase] + trapped.base + trapped[kBase];
  }
  // (40 + 49 + 49) * 250 = 138 * 250 = 34500
  assertEq(ok, 34500, "Proxy passthrough & trap receiver identity");
}
testProxies();

// 7. Multi-realm prototype isolation (when $262.createRealm or node:vm is available, plus cross-hierarchy isolation)
function testRealmIsolation() {
  let otherGlobal = null;
  if (typeof $262 === "object" && $262 !== null && typeof $262.createRealm === "function") {
    otherGlobal = $262.createRealm().global;
  } else if (typeof require === "function") {
    try {
      const vm = require("node:vm");
      otherGlobal = vm.runInNewContext("this");
    } catch (_e) {}
  }

  if (otherGlobal) {
    Object.prototype.realmTag = function () {
      return "main";
    };
    otherGlobal.eval('Object.prototype.realmTag = function () { return "other"; };');
    const otherObj = otherGlobal.eval("({ a: 1 })");
    const mainShapes = [
      { a: 1 },
      { a: 1, b: 2 },
      { a: 1, b: 2, c: 3 },
      { a: 1, b: 2, c: 3, d: 4 },
      { x: 1 },
      otherObj,
    ];
    const kTag = ["realm", "Tag"].join("");
    let otherHits = 0;
    for (let r = 0; r < 200; r++) {
      for (let i = 0; i < mainShapes.length; i++) {
        const v1 = mainShapes[i].realmTag();
        const v2 = mainShapes[i][kTag]();
        if (v1 !== v2) throw new Error("dot vs bracket realm mismatch");
        if (v1 === "other") otherHits++;
      }
    }
    delete Object.prototype.realmTag;
    assertEq(otherHits, 200, "multi-realm Object.prototype isolation");
  }
}
testRealmIsolation();

console.log("wave10-megamorphic-getter-ic: ok");
