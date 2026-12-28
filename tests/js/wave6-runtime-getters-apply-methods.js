// Wave 6 Track D: direct scalar fs_call_getter, zero-alloc Function.apply &
// Reflect.apply, single-frame runtime_method_entry, and fast fs_read_compact_miss.
const N = 40;
const out = [];
function warm(fn, make) {
  let last;
  for (let i = 0; i < N; i++) last = fn(make ? make(i) : i);
  return last;
}
function attempt(fn) {
  try { return fn(); } catch (e) { return e.constructor.name; }
}
function report(name, ...vals) {
  out.push(name + ": " + vals.join(" "));
}

// 1. JS getters: strict/sloppy boxing, arrow, throw+stack, recursion, redefinition, Proxy, class, intrinsics.
{
  const sloppyGetter = function () { return typeof this + ":" + (this === globalThis) + ":" + Number(this); };
  const strictGetter = function () { "use strict"; return typeof this + ":" + String(this); };
  const holder = {};
  Object.defineProperty(holder, "sloppy", { get: sloppyGetter, configurable: true });
  Object.defineProperty(holder, "strict", { get: strictGetter, configurable: true });
  Object.defineProperty(holder, "arrow", { get: () => "arrow", configurable: true });
  Object.defineProperty(holder, "setterOnly", { set() {}, configurable: true });
  const readSloppy = o => o.sloppy;
  const readStrict = o => o.strict;
  const readArrow = o => o.arrow;
  const readSetterOnly = o => o.setterOnly;

  // Sloppy & strict primitive boxing via prototype getter and Reflect.get.
  Object.defineProperty(Number.prototype, "__w6Sloppy", { get: sloppyGetter, configurable: true });
  Object.defineProperty(Number.prototype, "__w6Strict", { get: strictGetter, configurable: true });
  const numSloppy = n => n.__w6Sloppy;
  const numStrict = n => n.__w6Strict;
  const r1 = warm(numSloppy, () => 7);
  const r2 = warm(numStrict, () => 7);
  const r3 = Reflect.get(holder, "sloppy", undefined);
  const r4 = Reflect.get(holder, "strict", undefined);
  const r5 = Reflect.get(holder, "sloppy", 9);
  const r6 = Reflect.get(holder, "strict", 9);
  delete Number.prototype.__w6Sloppy;
  delete Number.prototype.__w6Strict;

  // Cross-strictness invocation of strict & sloppy getters.
  function runStrict() {
    "use strict";
    return [warm(readSloppy, () => holder), warm(readStrict, () => holder), warm(readArrow, () => holder), warm(readSetterOnly, () => holder)];
  }
  const cross = runStrict();

  // Throwing getter & Error.stack preserves getter name.
  const boomObj = {};
  Object.defineProperty(boomObj, "boom", {
    get: function w6BoomGetter() { throw new Error("boom-msg"); },
    configurable: true,
  });
  let stackOk = false;
  try { boomObj.boom; } catch (e) {
    stackOk = e.message === "boom-msg" && typeof e.stack === "string" && e.stack.includes("w6BoomGetter");
  }

  // Recursive getter stack overflow.
  const recObj = {};
  Object.defineProperty(recObj, "self", { get() { return this.self; }, configurable: true });
  const recErr = attempt(() => recObj.self);

  // Accessor redefined mid-loop (data -> getter -> new getter -> setter-only -> data -> deleted).
  const mut = { tag: 1, val: "d0" };
  const readMut = o => o.val;
  const m0 = warm(readMut, () => mut);
  Object.defineProperty(mut, "val", { get() { return "g1:" + this.tag; }, configurable: true });
  const m1 = warm(readMut, () => mut);
  Object.defineProperty(mut, "val", { get() { return "g2:" + this.tag; }, configurable: true });
  const m2 = warm(readMut, () => mut);
  Object.defineProperty(mut, "val", { get: undefined, set() {}, configurable: true });
  const m3 = readMut(mut);
  Object.defineProperty(mut, "val", { value: "d1", writable: true, enumerable: true, configurable: true });
  const m4 = readMut(mut);
  delete mut.val;
  const m5 = readMut(mut);

  // Class prototype getters (1-hop & 2-hop) + Proxy receiver + bound/Proxy getter function.
  class GBase { get deep() { return "base:" + this.id; } }
  class GSub extends GBase {
    constructor(id) { super(); this.id = id; }
    get shallow() { return "sub:" + this.id; }
  }
  const readShallow = o => o.shallow;
  const readDeep = o => o.deep;
  const gs = new GSub(42);
  const g1 = warm(readShallow, () => gs);
  const g2 = warm(readDeep, () => gs);
  const proxyRecv = new Proxy(gs, { get(t, k, r) { return Reflect.get(t, k, r); } });
  const g3 = readShallow(proxyRecv);
  const boundObj = {};
  const boundFn = (function () { return "bound:" + this.k; }).bind({ k: 99 });
  const proxyFn = new Proxy(function () { return "pfn:" + this.id; }, {
    apply(t, th, a) { return "trapped:" + Reflect.apply(t, th, a); },
  });
  Object.defineProperty(boundObj, "b", { get: boundFn, configurable: true });
  Object.defineProperty(boundObj, "p", { get: proxyFn, configurable: true });
  boundObj.id = 5;
  const g4 = warm(o => o.b, () => boundObj);
  const g5 = warm(o => o.p, () => boundObj);

  // Native intrinsic getters.
  const map = new Map([["a", 1], ["b", 2]]);
  const set = new Set([1, 2, 3]);
  const u8 = new Uint8Array(4);
  const sym = Symbol("desc");
  const intr = [
    warm(x => x.size, () => map),
    warm(x => x.size, () => set),
    warm(x => x.length, () => u8),
    warm(x => x.description, () => sym),
  ];

  // Captured binding getter (live & TDZ).
  let captured = "v1";
  const capObj = { get x() { return captured; } };
  const readCap = o => o.x;
  const c1 = warm(readCap, () => capObj);
  captured = "v2";
  const c2 = readCap(capObj);
  let tdzErr = "";
  {
    const tdzObj = { get y() { return lateLet; } };
    tdzErr = attempt(() => tdzObj.y);
    let lateLet = 123;
    if (tdzObj.y !== 123) throw new Error("tdz after init");
  }

  report("getters-box", r1, r2, r3, r4, r5, r6);
  report("getters-cross", ...cross, stackOk, recErr);
  report("getters-mut", m0, m1, m2, String(m3), m4, String(m5));
  report("getters-proto", g1, g2, g3, g4, g5, ...intr, c1, c2, tdzErr);
}

// 2. Function.prototype.apply & Reflect.apply.
{
  const sum = (() => {
    "use strict";
    return function sum(...xs) {
      return (this && this.tag ? this.tag : String(this)) + ":" + xs.length + ":" + xs.map(String).join(",");
    };
  })();
  function sloppyThis(a, b) {
    return (this === globalThis ? "global" : typeof this + ":" + this.valueOf()) + ":" + a + ":" + b;
  }
  const arrowThis = (a, b) => "arr:" + a + ":" + b;
  const ctx = { tag: "T" };

  // 0..6 args: dense reference arrays and dense numeric arrays.
  const refCases = [
    [],
    ["a"],
    ["a", "b"],
    ["a", "b", "c"],
    ["a", "b", "c", "d"],
    ["a", "b", "c", "d", "e"],
    ["a", "b", "c", "d", "e", "f"],
  ];
  const numCases = [
    [1],
    [1, 2],
    [1, 2, 3],
    [1, 2, 3, 4],
    [1, 2, 3, 4, 5],
  ];
  const fnApply = (f, t, a) => f.apply(t, a);
  const refApply = (f, t, a) => Reflect.apply(f, t, a);
  const fnRefOut = refCases.map(a => warm(() => fnApply(sum, ctx, a)));
  const rfRefOut = refCases.map(a => warm(() => refApply(sum, ctx, a)));
  const fnNumOut = numCases.map(a => warm(() => fnApply(sum, ctx, a)));
  const rfNumOut = numCases.map(a => warm(() => refApply(sum, ctx, a)));
  if (fnRefOut.join("|") !== rfRefOut.join("|")) throw new Error("ref mismatch");
  if (fnNumOut.join("|") !== rfNumOut.join("|")) throw new Error("num mismatch");

  // null / undefined / omitted / primitive argArray.
  const nullish = [
    warm(() => sum.apply(ctx)),
    warm(() => sum.apply(ctx, undefined)),
    warm(() => sum.apply(ctx, null)),
    attempt(() => sum.apply(ctx, 42)),
    attempt(() => sum.apply(ctx, "str")),
    attempt(() => Reflect.apply(sum, ctx)),
    attempt(() => Reflect.apply(sum, ctx, undefined)),
    attempt(() => Reflect.apply(sum, ctx, null)),
    attempt(() => Reflect.apply(sum, ctx, 42)),
    attempt(() => Reflect.apply(sum, ctx, "str")),
  ];

  // Holey sparse array & numeric holey array with Array.prototype[1] getter vs explicit undefined.
  let holeGetterHits = 0;
  Object.defineProperty(Array.prototype, 1, {
    get() { holeGetterHits++; return "proto1"; },
    configurable: true,
  });
  const sparseRef = ["a", , "c"];
  const explicitUndef = ["a", undefined, "c"];
  const sparseNum = [10, , 30];
  const holeRes = [
    fnApply(sum, ctx, sparseRef),
    refApply(sum, ctx, sparseRef),
    fnApply(sum, ctx, explicitUndef),
    refApply(sum, ctx, explicitUndef),
    fnApply(sum, ctx, sparseNum),
    refApply(sum, ctx, sparseNum),
    holeGetterHits,
  ];
  delete Array.prototype[1];
  holeRes.push(fnApply(sum, ctx, sparseRef), refApply(sum, ctx, sparseRef));

  // Own getter on Array index & Proxy argArray & array-like object.
  const ownGetterArr = ["x", "y"];
  Object.defineProperty(ownGetterArr, 0, { get() { return "own0"; }, configurable: true });
  const proxyLog = [];
  const proxyArr = new Proxy(["p0", "p1"], {
    get(t, k, r) { proxyLog.push(String(k)); return Reflect.get(t, k, r); },
  });
  const arrayLike = { length: 3, 0: "k0", 1: "k1", 2: "k2" };
  const specialSrc = [
    fnApply(sum, ctx, ownGetterArr),
    refApply(sum, ctx, ownGetterArr),
    refApply(sum, ctx, proxyArr),
    proxyLog.join(","),
    fnApply(sum, ctx, arrayLike),
    refApply(sum, ctx, arrayLike),
  ];

  // Strict unmapped arguments (0..5) and sloppy mapped arguments (mutated + deleted).
  function strictForward() {
    "use strict";
    return fnApply(sum, ctx, arguments) + "/" + refApply(sum, ctx, arguments);
  }
  function sloppyForward(a, b) {
    a = "mutA";
    return fnApply(sum, ctx, arguments) + "/" + refApply(sum, ctx, arguments);
  }
  function deletedArgForward(a, b) {
    delete arguments[0];
    return refApply(sum, ctx, arguments);
  }
  const argRes = [
    warm(() => strictForward()),
    warm(() => strictForward(1, 2)),
    warm(() => strictForward(1, 2, 3, 4)),
    warm(() => strictForward(1, 2, 3, 4, 5)),
    sloppyForward("origA", "origB"),
    deletedArgForward("x", "y"),
  ];

  // Non-callable target throws BEFORE observing argArray; new Reflect.apply throws TypeError.
  let observed = 0;
  const trapArgs = new Proxy([], { get() { observed++; return 0; } });
  const callOrder = [
    attempt(() => Function.prototype.apply.call(123, null, trapArgs)),
    attempt(() => Reflect.apply(123, null, trapArgs)),
    observed,
    attempt(() => new Reflect.apply(sum, ctx, [])),
    attempt(() => new Function.prototype.apply(ctx, [])),
  ];

  // Sloppy boxing, arrow, bound, Proxy target, recursive apply overflow.
  const boundSum = sum.bind({ tag: "B" }, "p0");
  const proxySum = new Proxy(sum, {
    apply(t, th, a) { return "P(" + Reflect.apply(t, th, a) + ")"; },
  });
  function recApply(n) { return Reflect.apply(recApply, null, [n + 1]); }
  const targets = [
    warm(() => fnApply(sloppyThis, null, [1, 2])),
    warm(() => refApply(sloppyThis, 5, [3, 4])),
    warm(() => refApply(arrowThis, ctx, ["u", "v"])),
    warm(() => refApply(boundSum, ctx, ["p1", "p2"])),
    warm(() => refApply(proxySum, ctx, ["q"])),
    attempt(() => recApply(0)),
  ];

  report("apply-ref", fnRefOut[0], fnRefOut[2], fnRefOut[4], fnRefOut[6]);
  report("apply-num", fnNumOut[0], fnNumOut[3], fnNumOut[4]);
  report("apply-nullish", ...nullish);
  report("apply-holes", ...holeRes);
  report("apply-special", ...specialSrc);
  report("apply-args", ...argRes);
  report("apply-errors", ...callOrder);
  report("apply-targets", ...targets);
}

// 3. Method reads across all receiver kinds (runtime_method_entry).
{
  const ownCall = o => o.m(1);
  const makeOwn = i => ({ a: i, m(x) { return "own" + x; } });
  const o0 = makeOwn(0);
  const om1 = warm(ownCall, makeOwn);
  o0.m = x => "rep" + x;
  const om2 = ownCall(o0);
  Object.defineProperty(o0, "m", { get() { return x => "get" + x; }, configurable: true });
  const om3 = ownCall(o0);
  delete o0.m;
  const om4 = attempt(() => ownCall(o0));

  class MBase { deep(x) { return "B" + x; } }
  class MMid extends MBase { mid(x) { return "M" + x; } }
  class MLeaf extends MMid {}
  const callMid = o => o.mid(2);
  const callDeep = o => o.deep(3);
  const leaf = new MLeaf();
  const pm1 = warm(callMid, () => leaf);
  const pm2 = warm(callDeep, () => leaf);
  MMid.prototype.deep = x => "shadow" + x;
  const pm3 = callDeep(leaf);
  delete MMid.prototype.deep;
  const pm4 = callDeep(leaf);

  // Dictionary prototype & dictionary receiver.
  const dictProto = {};
  for (let i = 0; i < 80; i++) dictProto["k" + i] = i;
  dictProto.dm = x => "dp" + x;
  const dictChild = Object.create(dictProto);
  const callDm = o => o.dm(4);
  const dm1 = warm(callDm, () => dictChild);
  dictProto.dm = x => "dp'" + x;
  const dm2 = callDm(dictChild);
  dictChild.dm = x => "dc" + x;
  const dm3 = callDm(dictChild);

  // Map, Set, WeakMap, WeakSet.
  const mp = new Map([["a", 10]]);
  const st = new Set(["a"]);
  const wk = {};
  const wm = new WeakMap([[wk, 20]]);
  const ws = new WeakSet([wk]);
  const colRes = [
    warm(m => m.get("a"), () => mp),
    warm(s => s.has("a"), () => st),
    warm(m => m.get(wk), () => wm),
    warm(s => s.has(wk), () => ws),
  ];
  wm.get = () => "own-wm";
  colRes.push(wm.get(wk), new WeakMap([[wk, 30]]).get(wk));

  // Array (with expando shadowing) & String (including length and index).
  const arr = ["a", "b"];
  const arrJoin = a => a.join("-");
  const strSlice = s => s.slice(1);
  const asRes = [
    warm(arrJoin, () => arr),
    warm(strSlice, i => (i & 1 ? "ab" + i : "xyz")),
    "hello".length,
    "hello"[1],
  ];
  arr.join = () => "expando";
  asRes.push(arrJoin(arr), arrJoin(["c", "d"]));

  // Function: own statics, inherited statics, fn.call / fn.apply / fn.bind, metadata guard.
  function FnBase() {}
  FnBase.stat = x => "stat" + x;
  class FnSub extends FnBase {}
  const callStat = f => f.stat(5);
  const callViaCall = f => f.call(null, 6);
  const callViaApply = f => f.apply(null, [7]);
  const callViaBind = f => f.bind(null, 8)();
  const arrowId = x => "id" + x;
  function matFn(x) { return "mat" + x; }
  matFn.prototype; // materialize Function.properties compact map
  const fnRes = [
    warm(callStat, () => FnBase),
    warm(callStat, () => FnSub),
    warm(callViaCall, () => arrowId),
    warm(callViaCall, () => matFn),
    warm(callViaApply, () => arrowId),
    warm(callViaApply, () => matFn),
    warm(callViaBind, () => arrowId),
  ];
  arrowId.call = (_, x) => "own-call" + x;
  fnRes.push(callViaCall(arrowId), callViaCall(x => "fresh" + x));
  // Ensure mark -7 never shadows unmaterialized Function.name.
  function fDel() {}
  function fKeep() {}
  delete fDel.name;
  const readFnName = f => f.name;
  fnRes.push(warm(readFnName, () => fDel), readFnName(fKeep));

  report("methods-obj", om1, om2, om3, om4, pm1, pm2, pm3, pm4, dm1, dm2, dm3);
  report("methods-col", ...colRes);
  report("methods-arr-str", ...asRes);
  report("methods-fn", ...fnRes);
}

// 4. Polymorphic 2..5-shape property reads (fs_read_compact_miss).
{
  const readX = o => o.x;
  const readY = o => o.y;
  const s1 = { x: 1 };
  const s2 = { a: 0, x: 2 };
  const s3 = { a: 0, b: 0, x: 3 };
  const s4 = { a: 0, b: 0, c: 0, x: 4 };
  const s5 = { a: 0, b: 0, c: 0, d: 0, x: 5 };
  const sameSlot = [
    { x: 10 },
    { x: 20, p1: 1 },
    { x: 30, p1: 1, p2: 2 },
    { x: 40, p1: 1, p2: 2, p3: 3 },
    { x: 50, p1: 1, p2: 2, p3: 3, p4: 4 },
  ];
  const diffSlot = [s1, s2, s3, s4, s5];

  let sumDiff = 0;
  let sumSame = 0;
  for (let i = 0; i < N; i++) {
    for (const o of diffSlot) sumDiff += readX(o);
    for (const o of sameSlot) sumSame += readY({ y: o.x, ...o });
  }
  const readSame = o => o.x;
  let sumSameDirect = 0;
  for (let i = 0; i < N; i++) {
    for (const o of sameSlot) sumSameDirect += readSame(o);
  }

  // Own accessor, prototype accessor, frozen data, and absent shapes at a shared site.
  const ownAcc = { tag: "A" };
  Object.defineProperty(ownAcc, "v", { get() { return "acc:" + this.tag; }, configurable: true });
  const protoAcc = Object.create(Object.defineProperty({}, "v", { get() { return "pacc:" + this.tag; } }));
  protoAcc.tag = "P";
  const frozen = Object.freeze({ v: "frz", k: 1 });
  const plain1 = { v: "p1" };
  const plain2 = { k: 1, v: "p2" };
  const absent = { onlyOther: 1 };
  const readV = o => o.v;
  const readOwnAcc = o => o.v;
  const readProtoAcc = o => o.v;
  const rOwnAcc = warm(readOwnAcc, () => ownAcc);
  const rProtoAcc = warm(readProtoAcc, () => protoAcc);
  const mixed = [plain1, plain2, frozen, ownAcc, protoAcc, absent];
  let mixedLast = "";
  for (let i = 0; i < N; i++) {
    mixedLast = mixed.map(readV).map(String).join(",");
  }

  report("poly-reads", sumDiff, sumSame, sumSameDirect, rOwnAcc, rProtoAcc, mixedLast);
}

console.log(out.join("\n"));
