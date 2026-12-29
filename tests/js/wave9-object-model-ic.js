// Regression tests for Wave 9 Track B:
// 1. Flat 32-bit `$Object.$key_filter` (`plain_compact_shape_word`) across 0..48
//    properties, shape transitions, constructor runs, clone/spread/Object.assign,
//    Object.fromEntries, iterator results, and dominated read/store ICs
//    (including 1-op local and 2-op i31/number immediate stores).
// 2. Compact `delete`, >64-key dictionary transition, and dictionary `key_filter`
//    (`FS_DICT_FILTER_TAG` + negative local-spelling hints) across >36 distinct
//    missed ASCII and non-ASCII Unicode keys.
// 3. `Object.defineProperty` data -> accessor -> data (`attributes != null`),
//    non-writable data descriptors, `preventExtensions` / `seal` / `freeze`, and
//    non-empty `Object.defineProperty` append shadowing inherited properties.
// 4. Exotic receivers (`Proxy`, `Uint8Array`, `Date`, `Map`, `new String`, `RegExp`)
//    hitting the exact same pre-warmed read, store, and method IC sites.
// 5. `Function` own properties + `instanceof` constructor proofs (`map.value`).
// 6. Prototype chain mutations, depth-1/depth-2 watched holders, and shadowing.

// ---- 1. 0..48 own properties, transitions, clone/assign & dominated store/read ICs ----
{
  const sizes = [0, 1, 2, 4, 6, 8, 16, 24, 32, 48];
  const sums = [];
  for (const n of sizes) {
    const o = {};
    for (let i = 0; i < n; i++) {
      o['p' + i] = i + 1;
    }
    let s = 0;
    for (let i = 0; i < n; i++) {
      s += o['p' + i];
    }
    const copy = { ...o };
    const assigned = Object.assign({}, o);
    let cs = 0;
    for (let i = 0; i < n; i++) {
      cs += copy['p' + i] + assigned['p' + i];
    }
    if (cs !== s * 2) throw new Error(`mismatch at n=${n}: ${cs} !== ${s * 2}`);
    sums.push(s);
  }
  console.log('props-0-48:', sums.join(','));

  // Large-body function exercising dominated receiver + ReuseShape + Store ICs
  // (local value, boolean i31 immediate, numeric immediate, and computed arithmetic)
  function updateAndScoreRecord(rec, delta, extraObj) {
    const a0 = rec.a;
    const b0 = rec.b;
    const c0 = rec.c;
    const d0 = rec.d;
    rec.a = a0 + delta;
    rec.b = b0 + 1;
    rec.flag = true;
    rec.tag = extraObj;
    rec.c = c0 + 2;
    rec.d = d0 + 3;
    const e0 = rec.e;
    const f0 = rec.f;
    const g0 = rec.g;
    const h0 = rec.h;
    return (
      rec.a +
      rec.b +
      rec.c +
      rec.d +
      e0 +
      f0 +
      g0 +
      h0 +
      (rec.flag === true ? 10 : 0) +
      rec.tag.weight
    );
  }

  class HotRec {
    constructor(base) {
      this.a = base;
      this.b = base + 1;
      this.c = base + 2;
      this.d = base + 3;
      this.e = base + 4;
      this.f = base + 5;
      this.g = base + 6;
      this.h = base + 7;
      this.flag = false;
      this.tag = null;
    }
  }

  const tagObj = { weight: 7 };
  const rec1 = new HotRec(1);
  let totalScore = 0;
  for (let i = 0; i < 600; i++) {
    totalScore += updateAndScoreRecord(rec1, 1, tagObj);
  }
  const fromEnt = Object.fromEntries([
    ['x', 11],
    ['y', 22],
    ['z', 33],
  ]);
  let iterSum = 0;
  for (const v of [4, 5, 6]) iterSum += v;
  console.log('hot-store-ic:', totalScore, rec1.a, rec1.b, rec1.flag, fromEnt.x + fromEnt.y + fromEnt.z, iterSum);
}

// ---- 2. Compact delete, >64-key dictionary conversion & >36 ASCII/Unicode absence misses ----
{
  // Compact delete from 12 keys down to 0 (returning to empty shape) and re-adding
  const compactDel = {};
  for (let i = 0; i < 12; i++) compactDel['k' + i] = i * 3;
  for (let i = 11; i >= 0; i--) {
    if (i % 2 === 0) delete compactDel['k' + i];
  }
  let remSum = 0;
  for (let i = 0; i < 12; i++) remSum += compactDel['k' + i] || 0;
  for (const k of Object.keys(compactDel)) delete compactDel[k];
  compactDel.reborn = 77;

  // Build >64-property dictionary + non-ASCII keys
  const dict = {};
  for (let i = 0; i < 72; i++) {
    dict['field_' + i] = i + 1;
  }
  dict['λ_key'] = 100;
  dict['ключ'] = 200;
  dict['键_α'] = 300;
  dict['🚀_prop'] = 400;
  delete dict.field_10;
  delete dict.field_40;

  // Probe >36 distinct missed keys (covering all 30+ positive filter buckets & Unicode)
  const missedKeys = [
    'miss_00', 'miss_01', 'miss_02', 'miss_03', 'miss_04', 'miss_05',
    'miss_06', 'miss_07', 'miss_08', 'miss_09', 'miss_10', 'miss_11',
    'miss_12', 'miss_13', 'miss_14', 'miss_15', 'miss_16', 'miss_17',
    'miss_18', 'miss_19', 'miss_20', 'miss_21', 'miss_22', 'miss_23',
    'miss_24', 'miss_25', 'miss_26', 'miss_27', 'miss_28', 'miss_29',
    'miss_30', 'miss_31', 'miss_32', 'miss_33', 'miss_34', 'miss_35',
    'absent_λ', 'нет_ключа', '不存在_键', '🛸_missing',
  ];

  function probeDict(d) {
    let hit = 0;
    let miss = 0;
    hit += (d.field_0 || 0) + (d.field_35 || 0) + (d.field_71 || 0);
    hit += (d['λ_key'] || 0) + (d['ключ'] || 0) + (d['键_α'] || 0) + (d['🚀_prop'] || 0);
    if (d.field_10 !== undefined || d.field_40 !== undefined) throw new Error('deleted key visible');
    for (let i = 0; i < missedKeys.length; i++) {
      if (d[missedKeys[i]] === undefined) miss++;
    }
    return `${hit}:${miss}`;
  }

  let dictRes = '';
  for (let r = 0; r < 200; r++) {
    dictRes = probeDict(dict);
  }
  console.log('dict-filter:', remSum, compactDel.reborn, dictRes);
}

// ---- 3. defineProperty data -> accessor -> data, integrity & non-empty append ----
{
  function readHotSlot(o) {
    return o.x + o.y;
  }
  function writeHotSlot(o, v) {
    'use strict';
    o.x = v;
    return o.x;
  }

  const plainA = { x: 10, y: 20 };
  const plainB = { x: 3, y: 7 };
  for (let i = 0; i < 500; i++) {
    readHotSlot(plainA);
    writeHotSlot(plainB, i);
  }

  // Convert plainA.x: data -> accessor -> data (attributes != null)
  let backingX = 100;
  let setCount = 0;
  Object.defineProperty(plainA, 'x', {
    get() {
      return backingX + 5;
    },
    set(v) {
      setCount++;
      backingX = v * 2;
    },
    enumerable: true,
    configurable: true,
  });
  const accRead1 = readHotSlot(plainA); // 105 + 20 = 125
  const accWrite1 = writeHotSlot(plainA, 30); // backingX=60, getter returns 65

  // Convert plainA.x back to data (non-writable first, then writable)
  Object.defineProperty(plainA, 'x', {
    value: 50,
    writable: false,
    enumerable: true,
    configurable: true,
  });
  const dataReadNw = readHotSlot(plainA); // 50 + 20 = 70
  let nwThrew = false;
  try {
    writeHotSlot(plainA, 99);
  } catch (e) {
    nwThrew = e instanceof TypeError;
  }

  Object.defineProperty(plainA, 'x', {
    value: 12,
    writable: true,
    enumerable: true,
    configurable: true,
  });
  const dataWriteAgain = writeHotSlot(plainA, 44); // 44

  // preventExtensions allows overwriting existing writable own data; freeze rejects
  const noExt = { x: 1, y: 2 };
  Object.preventExtensions(noExt);
  const noExtWrite = writeHotSlot(noExt, 88);
  const frozen = { x: 5, y: 6 };
  Object.freeze(frozen);
  let freezeThrew = false;
  try {
    writeHotSlot(frozen, 99);
  } catch (e) {
    freezeThrew = e instanceof TypeError;
  }
  console.log(
    'define-prop:',
    accRead1,
    accWrite1,
    setCount,
    dataReadNw,
    nwThrew,
    dataWriteAgain,
    noExtWrite,
    readHotSlot(frozen),
    freezeThrew,
  );
}

// ---- 4. Exotic objects hitting the exact same IC site after warming on plain objects ----
{
  function sharedReadSite(target) {
    return target.alpha;
  }
  function sharedWriteSite(target, val) {
    target.alpha = val;
    return target.alpha;
  }
  function sharedLengthSite(target) {
    return target.length;
  }

  const warmObj = { alpha: 1, length: 9 };
  for (let i = 0; i < 600; i++) {
    sharedWriteSite(warmObj, i + 1);
    sharedReadSite(warmObj);
    sharedLengthSite(warmObj);
  }

  let proxyGets = 0;
  let proxySets = 0;
  const proxy = new Proxy(
    { alpha: 10, length: 42 },
    {
      get(t, k, r) {
        proxyGets++;
        return Reflect.get(t, k, r) + 100;
      },
      set(t, k, v, r) {
        proxySets++;
        return Reflect.set(t, k, v + 10, r);
      },
    },
  );
  const u8 = new Uint8Array([11, 22, 33, 44]);
  u8.alpha = 71;
  const dt = new Date(1700000000000);
  dt.alpha = 72;
  const mp = new Map([['k', 1]]);
  mp.alpha = 73;
  const strWrap = new String('hello');
  strWrap.alpha = 74;
  const rx = /abc/g;
  rx.alpha = 75;

  const pWrite = sharedWriteSite(proxy, 5); // stores 15, get returns 115
  const exoticReads = [
    pWrite,
    sharedLengthSite(proxy),
    sharedWriteSite(u8, 81),
    sharedLengthSite(u8),
    sharedWriteSite(dt, 82),
    sharedWriteSite(mp, 83),
    sharedWriteSite(strWrap, 84),
    sharedLengthSite(strWrap),
    sharedWriteSite(rx, 85),
  ];
  console.log('exotics:', exoticReads.join(','), `${proxyGets}:${proxySets}`);
}

// ---- 5. Function properties + instanceof constructor proofs + Prototype chain mutations ----
{
  function BaseCtor(v) {
    this.v = v;
  }
  BaseCtor.tag = 'fn-own-1';
  function readFnTag(f) {
    return f.tag;
  }
  function writeFnTag(f, val) {
    f.tag = val;
    return f.tag;
  }
  function checkInst(obj, C) {
    return obj instanceof C;
  }

  const inst1 = new BaseCtor(10);
  for (let i = 0; i < 400; i++) {
    readFnTag(BaseCtor);
    checkInst(inst1, BaseCtor);
  }
  // Mutate Function own properties AFTER fs_remember_constructor set map.value!
  const updatedTag = writeFnTag(BaseCtor, 'fn-own-2');
  const beforeProtoSwap = checkInst(inst1, BaseCtor);
  BaseCtor.prototype = { replaced: true };
  const inst2 = new BaseCtor(20);
  const afterProtoSwapOld = checkInst(inst1, BaseCtor);
  const afterProtoSwapNew = checkInst(inst2, BaseCtor);

  // Prototype chain depth-2 watched read + non-empty Object.defineProperty append shadowing!
  const grandProto = { inheritedVal: 100, method() { return this.seed + 1; } };
  const midProto = Object.create(grandProto);
  function makeChild(seed) {
    const c = Object.create(midProto);
    c.seed = seed;
    return c;
  }
  function readChain(c) {
    return c.inheritedVal + c.method();
  }

  const child1 = makeChild(10);
  const child2 = makeChild(20);
  let chainWarm = 0;
  for (let i = 0; i < 500; i++) {
    chainWarm = readChain(child1) + readChain(child2);
  }
  // Shadow `inheritedVal` on non-empty `child1` via Object.defineProperty!
  Object.defineProperty(child1, 'inheritedVal', {
    value: 500,
    writable: true,
    enumerable: true,
    configurable: true,
  });
  const afterChildShadow = readChain(child1) + readChain(child2);
  // Shadow on `midProto`
  midProto.inheritedVal = 300;
  const afterMidShadow = readChain(child1) + readChain(child2);
  // Delete own shadow on `child1`
  delete child1.inheritedVal;
  const afterDeleteShadow = readChain(child1) + readChain(child2);

  console.log(
    'fn-proto:',
    updatedTag,
    beforeProtoSwap,
    afterProtoSwapOld,
    afterProtoSwapNew,
    chainWarm,
    afterChildShadow,
    afterMidShadow,
    afterDeleteShadow,
  );
}
