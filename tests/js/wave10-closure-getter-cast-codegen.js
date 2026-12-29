// Wave 10 Track D regression suite:
// 1. Polymorphic 8-variant WasmGC value switches (SMI, heap Number, StaticString,
//    dynamic String, Object, Array, null, undefined) across GC allocation pressure.
// 2. Fast 0-arg scalar & captured-binding getters (CJS/ESM depth 0/1/2, prototype
//    receiver binding, sloppy primitive receiver boxing, cross-strictness save/restore
//    including throwing getters, and arguments-observing non-PLAIN getters).
// 3. Function.prototype.call / fs_call_scalar_explicit specialization (0..5 args,
//    named functions, arrow lexical `this`, sloppy/strict cross-calls, mid-arg
//    Function.prototype.call mutation, and overridden `.call` method fallback).
// 4. Non-escaping callback closure elision for Array.prototype.{findIndex,flatMap,reduce}
//    (1-arg & 2-arg reduce, numeric & object arrays, holes, custom Symbol.species,
//    mid-loop array mutation/shortening, empty-reduce TypeError, exception bailout)
//    and immediately-invoked inline closures.

function assert(cond, msg) {
  if (!cond) throw new Error('FAIL: ' + msg);
}

function assertEq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(
      'FAIL: ' + label + '\n  actual:   ' + String(actual) +
      '\n  expected: ' + String(expected)
    );
  }
}

// 1. Polymorphic 8-variant value switches under GC pressure
function testPolymorphicCastsUnderGc() {
  class BaseNode {
    constructor(v) { this.v = v; }
  }
  class MidNode extends BaseNode {
    constructor(v, tag) { super(v); this.tag = tag; }
  }
  class LeafNode extends MidNode {
    constructor(v, tag, extra) { super(v, tag); this.extra = extra; }
  }

  function classify(x, peer, iter) {
    // Allocate temporary garbage to exercise moving GC safepoints between casts
    const scratch = { iter, pair: [iter, iter + 1] };
    const eq = (x === peer) ? 1 : 0;
    let tag;
    if (x === null) {
      tag = 'null';
    } else if (x === undefined) {
      tag = 'undef';
    } else if (typeof x === 'number') {
      tag = Number.isInteger(x) ? ('smi:' + x) : ('num:' + x.toFixed(2));
    } else if (typeof x === 'string') {
      tag = 'str:' + x.length + ':' + (x + '!');
    } else if (Array.isArray(x)) {
      tag = 'arr:' + x.length + ':' + x[0];
    } else if (x instanceof LeafNode) {
      tag = 'leaf:' + (x.v + x.extra + scratch.pair[0] - iter);
    } else if (x instanceof MidNode) {
      tag = 'mid:' + x.tag + ':' + x.v;
    } else if (x instanceof BaseNode) {
      tag = 'base:' + x.v;
    } else if (typeof x === 'object') {
      tag = 'obj:' + x.k;
    } else {
      tag = 'other:' + typeof x;
    }
    return tag + '#' + eq;
  }

  const dynStr = ['dy', 'nam', 'ic_', String(42)].join('');
  const variants = [
    42,
    3.25,
    'static_str',
    dynStr,
    { k: 'plain' },
    [9, 8, 7],
    null,
    undefined,
    new BaseNode(10),
    new MidNode(20, 'm'),
    new LeafNode(30, 'l', 5),
  ];

  let digest = '';
  for (let round = 0; round < 200; round++) {
    const idx = round % variants.length;
    const v = variants[idx];
    const peer = (round & 1) === 0 ? v : variants[(idx + 1) % variants.length];
    const res = classify(v, peer, round);
    if (round < variants.length) {
      digest += (round ? '|' : '') + res;
    }
  }
  assertEq(
    digest,
    'smi:42#1|num:3.25#0|str:10:static_str!#1|str:10:dynamic_42!#0|obj:plain#1|arr:3:9#0|null#1|undef#0|base:10#1|mid:m:20#0|leaf:35#1',
    'polymorphic 8+ type classification across GC'
  );

  const jsonCheck = JSON.stringify([42, 3.5, 'static', dynStr, { a: 1 }, [true, false], null]);
  assertEq(jsonCheck, '[42,3.5,"static","dynamic_42",{"a":1},[true,false],null]', 'polymorphic JSON.stringify');
}

// 2. Fast getters: CJS/ESM captured-binding depths, prototype `this`, cross-strictness & throwing
function makeCjsNamespace() {
  let dep0 = 10;
  const exportsObj = {};
  Object.defineProperty(exportsObj, 'd0', {
    enumerable: true,
    get: function() { return dep0; },
  });
  (function outerLayer() {
    let dep1 = 200;
    Object.defineProperty(exportsObj, 'd1', {
      enumerable: true,
      get: function() { return dep0 + dep1; },
    });
    (function innerLayer() {
      let dep2 = 3000;
      Object.defineProperty(exportsObj, 'd2', {
        enumerable: true,
        get: () => dep2,
      });
    })();
  })();
  exportsObj.bump = function() { dep0 += 5; };
  return exportsObj;
}

function sloppyCallerReadsStrictGetter(obj) {
  // In sloppy mode, an assignment to an undeclared variable works ONLY if global_strict_mode
  // was properly restored after calling a strict getter (including one that threw!).
  const a = obj.strictProp;
  let caught = '';
  try {
    void obj.strictThrow;
  } catch (e) {
    caught = e.message;
  }
  const sloppyCheck = (function() { return typeof this; })();
  return a + ':' + caught + ':' + sloppyCheck;
}

function strictCallerReadsSloppyGetter(obj) {
  'use strict';
  const a = obj.sloppyThisType;
  let caught = '';
  try {
    void obj.sloppyThrow;
  } catch (e) {
    caught = e.message;
  }
  const strictCheck = (function() { return this === undefined; })();
  return a + ':' + caught + ':' + strictCheck;
}

function testFastGetters() {
  const ns = makeCjsNamespace();
  let acc = 0;
  for (let i = 0; i < 120; i++) {
    acc += ns.d0 + ns.d1 + ns.d2;
    if (i === 59) ns.bump();
  }
  // First 60 iterations: 10 + 210 + 3000 = 3220 -> 193200
  // Next 60 iterations:  15 + 215 + 3000 = 3230 -> 193800 => total 387000
  assertEq(acc, 387000, 'captured-binding getters depth 0/1/2');

  const proto = {
    get scale() { return this.x * this.factor; },
    get argsLen() { return arguments.length + this.x; },
    get strictProp() {
      'use strict';
      return (typeof this) + ':' + (this && this.x ? this.x : String(this));
    },
    get strictThrow() {
      'use strict';
      throw new Error('boom-strict');
    },
    get sloppyThisType() {
      return typeof this + ':' + (this instanceof Number ? this.valueOf() : this.x);
    },
    get sloppyThrow() {
      throw new Error('boom-sloppy');
    },
  };

  const child = Object.create(proto);
  child.x = 7;
  child.factor = 6;
  let pSum = 0;
  for (let i = 0; i < 100; i++) {
    pSum += child.scale + child.argsLen;
  }
  assertEq(pSum, (42 + 7) * 100, 'prototype scalar + arguments-observing getters');

  // Primitive receiver getter behavior: strict keeps unboxed number, sloppy boxes to Number object
  Object.defineProperty(Number.prototype, '__w10StrictSelf', {
    configurable: true,
    get: function() { 'use strict'; return typeof this + ':' + this; },
  });
  Object.defineProperty(Number.prototype, '__w10SloppySelf', {
    configurable: true,
    get: function() { return typeof this + ':' + (this instanceof Number) + ':' + this.valueOf(); },
  });
  try {
    assertEq((19).__w10StrictSelf, 'number:19', 'strict primitive getter receiver');
    assertEq((19).__w10SloppySelf, 'object:true:19', 'sloppy primitive getter receiver boxing');
  } finally {
    delete Number.prototype.__w10StrictSelf;
    delete Number.prototype.__w10SloppySelf;
  }

  assertEq(
    sloppyCallerReadsStrictGetter(child),
    'object:7:boom-strict:object',
    'sloppy -> strict getter + throwing strictness restore'
  );
  assertEq(
    strictCallerReadsSloppyGetter(child),
    'object:7:boom-sloppy:true',
    'strict -> sloppy getter + throwing strictness restore'
  );
}

// 3. Function.prototype.call / fs_call_scalar_explicit specialization
function testFunctionPrototypeCall() {
  function namedSum(a, b, c, d, e) {
    const base = (this && this.base) ? this.base : 0;
    return base + (a || 0) + (b || 0) + (c || 0) + (d || 0) + (e || 0);
  }
  // Touch namedSum.name so Function.properties holds lazy name / metadata
  assertEq(namedSum.name, 'namedSum', 'namedSum.name');

  const lexicalHolder = {
    base: 500,
    makeArrow() {
      return (a, b) => this.base + a - b;
    },
  };
  const arrowFn = lexicalHolder.makeArrow();

  function strictThisProbe(x) {
    'use strict';
    return (typeof this) + ':' + String(this) + ':' + x;
  }
  function sloppyThisProbe(x) {
    return (typeof this) + ':' + (this instanceof String ? this.valueOf() : 'notstr') + ':' + x;
  }

  const invoke0 = (fn) => fn.call();
  const invoke1 = (fn, t) => fn.call(t);
  const invoke2 = (fn, t, a) => fn.call(t, a);
  const invoke3 = (fn, t, a, b) => fn.call(t, a, b);
  const invoke4 = (fn, t, a, b, c) => fn.call(t, a, b, c);
  const invoke5 = (fn, t, a, b, c, d) => fn.call(t, a, b, c, d);
  const invoke6 = (fn, t, a, b, c, d, e) => fn.call(t, a, b, c, d, e);

  const ctx = { base: 100 };
  let total = 0;
  for (let i = 0; i < 120; i++) {
    total += invoke0(() => 3);
    total += invoke1(namedSum, ctx);
    total += invoke2(namedSum, ctx, 1);
    total += invoke3(namedSum, ctx, 1, 2);
    total += invoke4(namedSum, ctx, 1, 2, 3);
    total += invoke5(namedSum, ctx, 1, 2, 3, 4);
    total += invoke6(namedSum, ctx, 1, 2, 3, 4, 5);
    total += invoke3(arrowFn, { base: -999 }, 20, 5); // lexical `this.base` = 500 => 515
  }
  // Per iteration: 3 + 100 + 101 + 103 + 106 + 110 + 115 + 515 = 1153 => * 120 = 138360
  assertEq(total, 138360, 'fn.call 0..5 args + arrow lexical this');

  assertEq(invoke2(strictThisProbe, 'hi', 9), 'string:hi:9', 'strict fn.call primitive this');
  assertEq(invoke2(strictThisProbe, null, 9), 'object:null:9', 'strict fn.call null this');
  assertEq(invoke2(strictThisProbe, undefined, 9), 'undefined:undefined:9', 'strict fn.call undefined this');
  assertEq(invoke2(sloppyThisProbe, 'hi', 9), 'object:hi:9', 'sloppy fn.call primitive this boxing');

  // Custom `.call` own property override fallback
  function withCustomCall(x) { return x; }
  withCustomCall.call = function(t, x) { return 'custom:' + t.base + ':' + x; };
  assertEq(invoke2(withCustomCall, ctx, 77), 'custom:100:77', 'own .call override fallback');

  // Non-function object with `.call` method
  const callableLike = { call(t, x) { return 'objcall:' + (t.base + x); } };
  assertEq(invoke2(callableLike, ctx, 23), 'objcall:123', 'object .call method fallback');

  // Mid-argument mutation of Function.prototype.call: current call already captured original `.call`,
  // next call must observe the mutated Function.prototype.call!
  const savedCall = Function.prototype.call;
  try {
    const rDuring = namedSum.call(
      ctx,
      (() => {
        Function.prototype.call = function() { return 8888; };
        return 11;
      })(),
      22
    );
    const rAfter = invoke3(namedSum, ctx, 11, 22);
    assertEq(rDuring, 133, 'fn.call captures callee before argument side-effects');
    assertEq(rAfter, 8888, 'subsequent fn.call observes mutated Function.prototype.call');
  } finally {
    Function.prototype.call = savedCall;
  }
}

// 4. Array.prototype.{findIndex,flatMap,reduce} & IIFE non-escaping closure elision
function testArrayHofAndIifeClosureElision() {
  // 4a. reduce (1-arg and 2-arg) over dense numeric & object arrays
  const nums = [1, 2, 3, 4, 5, 6, 7, 8];
  let redHot = 0;
  for (let i = 0; i < 120; i++) {
    const s1 = nums.reduce((acc, x) => acc + x);
    const s2 = nums.reduce((acc, x, idx) => acc + x * (idx + 1), 10);
    const iifeVal = ((a, b, c) => a * b + c)(s1, 2, i & 3);
    redHot += s2 + iifeVal;
  }
  // s1 = 36; s2 = 10 + (1*1 + 2*2 + ... + 8*8 = 204) = 214
  // iifeVal = 72 + (i & 3) -> average 73.5 -> over 120 iters: 120 * 214 + 120 * 72 + 30 * (0+1+2+3) = 25680 + 8640 + 180 = 34500
  assertEq(redHot, 34500, 'hot 1-arg & 2-arg reduce + 3-arg IIFE elision');

  // Single-element 1-arg reduce & empty 2-arg reduce
  let calledSingle = 0;
  assertEq([99].reduce((a, b) => { calledSingle++; return a + b; }), 99, '1-element 1-arg reduce');
  assertEq(calledSingle, 0, '1-element 1-arg reduce makes 0 callback calls');
  assertEq([].reduce((a, b) => a + b, 'seed'), 'seed', 'empty 2-arg reduce returns seed');

  // Empty 1-arg reduce & all-holes 1-arg reduce must throw TypeError
  let emptyErr = false;
  try {
    [].reduce((a, b) => a + b);
  } catch (e) {
    emptyErr = e instanceof TypeError;
  }
  assert(emptyErr, 'empty 1-arg reduce throws TypeError');

  let holesOnlyErr = false;
  try {
    // eslint-disable-next-line no-sparse-arrays
    [ , , ].reduce((a, b) => a + b);
  } catch (e) {
    holesOnlyErr = e instanceof TypeError;
  }
  assert(holesOnlyErr, 'all-holes 1-arg reduce throws TypeError');

  // Leading hole & mid-array hole in 1-arg and 2-arg reduce
  // eslint-disable-next-line no-sparse-arrays
  const leadHole = [ , 10, , 25, 5];
  const seen1 = [];
  const leadRes1 = leadHole.reduce((acc, v, idx) => {
    seen1.push(idx + ':' + v);
    return acc + v;
  });
  assertEq(leadRes1, 40, 'leading-hole 1-arg reduce result');
  assertEq(seen1.join(','), '3:25,4:5', 'leading-hole 1-arg reduce skips holes');

  const seen2 = [];
  const leadRes2 = leadHole.reduce((acc, v, idx) => {
    seen2.push(idx + ':' + v);
    return acc + v;
  }, 100);
  assertEq(leadRes2, 140, 'leading-hole 2-arg reduce result');
  assertEq(seen2.join(','), '1:10,3:25,4:5', 'leading-hole 2-arg reduce skips holes');

  // Side-effecting init expression mutating receiver array before reduce reads length
  const growBeforeReduce = [1, 2, 3];
  const grownSum = growBeforeReduce.reduce(
    (acc, v) => acc + v,
    (growBeforeReduce.push(4), 100)
  );
  assertEq(grownSum, 110, '2-arg reduce evaluates init before clamping array length');

  // Mid-loop array shortening in reduce
  const shrinkRed = [10, 20, 30, 40];
  const shrinkSum = shrinkRed.reduce((acc, v, idx, arr) => {
    if (idx === 1) arr.length = 2;
    return acc + v;
  }, 0);
  assertEq(shrinkSum, 30, 'mid-loop shortening in reduce');

  // 4b. findIndex over dense, numeric, holey (holes MUST visit as undefined!), and shortened arrays
  const denseObjs = [{ id: 'a' }, { id: 'b' }, { id: 'c' }, { id: 'd' }];
  let fiAcc = 0;
  for (let i = 0; i < 100; i++) {
    fiAcc += denseObjs.findIndex((o) => o.id === 'c');
    fiAcc += denseObjs.findIndex((o) => o.id === 'z');
    fiAcc += nums.findIndex((n, idx) => n + idx === 11); // n=6, idx=5 => 5
  }
  // (2 + -1 + 5) * 100 = 600
  assertEq(fiAcc, 600, 'hot findIndex found & not-found');

  // Holes in findIndex MUST invoke callback with `undefined` (unlike filter/forEach/reduce!)
  // eslint-disable-next-line no-sparse-arrays
  const holeyFi = ['x', , 'y'];
  const fiVisited = [];
  const holeIdx = holeyFi.findIndex((v, k) => {
    fiVisited.push(k + ':' + String(v));
    return v === undefined;
  });
  assertEq(holeIdx, 1, 'findIndex visits sparse hole as undefined');
  assertEq(fiVisited.join(','), '0:x,1:undefined', 'findIndex hole visitation order');

  // Mid-loop shortening in findIndex still visits up to initial length with undefined
  const shrinkFi = [1, 2, 3, 4];
  const shrinkFiLog = [];
  const shrinkFiIdx = shrinkFi.findIndex((v, k, arr) => {
    if (k === 0) arr.length = 1;
    shrinkFiLog.push(k + ':' + String(v));
    return k === 2 && v === undefined;
  });
  assertEq(shrinkFiIdx, 2, 'findIndex mid-loop shortening visits trailing indices as undefined');
  assertEq(shrinkFiLog.join(','), '0:1,1:undefined,2:undefined', 'findIndex shortened log');

  // 4c. flatMap over dense arrays, sparse inner arrays, scalars, custom Symbol.species, and exceptions
  const fmInput = [1, 2, 3, 4];
  let fmCheck = '';
  for (let i = 0; i < 80; i++) {
    const out = fmInput.flatMap((x, idx) => (x & 1) ? [x, x * 10 + idx] : x * 100);
    if (i === 79) fmCheck = out.join(',');
  }
  assertEq(fmCheck, '1,10,200,3,32,400', 'hot flatMap nested arrays + scalars');

  // flatMap skips holes in both outer AND inner arrays
  // eslint-disable-next-line no-sparse-arrays
  const sparseOuter = [1, , 2];
  // eslint-disable-next-line no-sparse-arrays
  const sparseFlat = sparseOuter.flatMap((x) => [x, , x + 10]);
  assertEq(sparseFlat.length, 4, 'flatMap skips outer and inner holes length');
  assertEq(sparseFlat.join(','), '1,11,2,12', 'flatMap skips outer and inner holes values');

  // Custom Symbol.species fallback on flatMap
  class SubArray extends Array {}
  const sub = new SubArray(1, 2, 3);
  const subMapped = sub.flatMap((x) => [x, x * 2]);
  assert(subMapped instanceof SubArray, 'flatMap preserves custom Symbol.species SubArray');
  assertEq(subMapped.join(','), '1,2,2,4,3,6', 'flatMap SubArray values');

  // Exception bailout from inside lowered reduce / findIndex / flatMap callbacks
  let caughtCount = 0;
  for (const runner of [
    () => [1, 2, 3].reduce((a, x) => { if (x === 2) throw new Error('red-bail'); return a + x; }, 0),
    () => [1, 2, 3].findIndex((x) => { if (x === 2) throw new Error('fi-bail'); return false; }),
    () => [1, 2, 3].flatMap((x) => { if (x === 2) throw new Error('fm-bail'); return [x]; }),
  ]) {
    try {
      runner();
    } catch (e) {
      if (/-bail$/.test(e.message)) caughtCount++;
    }
  }
  assertEq(caughtCount, 3, 'exception bailout across reduce/findIndex/flatMap');

  // Lexical `this` inside lowered HOF arrow & IIFE arrow
  const multiplierObj = {
    mult: 7,
    compute(arr) {
      const reduced = arr.reduce((acc, v) => acc + v * this.mult, 0);
      const found = arr.findIndex((v) => v * this.mult === 21);
      const flat = arr.flatMap((v) => [v * this.mult]);
      const iife = ((delta) => this.mult + delta)(5);
      return reduced + ':' + found + ':' + flat.join('|') + ':' + iife;
    },
  };
  assertEq(
    multiplierObj.compute([1, 2, 3]),
    '42:2:7|14|21:12',
    'lexical this preserved across elided reduce/findIndex/flatMap/IIFE arrows'
  );
}

testPolymorphicCastsUnderGc();
testFastGetters();
testFunctionPrototypeCall();
testArrayHofAndIifeClosureElision();
console.log('wave10-closure-getter-cast-codegen: ok');
