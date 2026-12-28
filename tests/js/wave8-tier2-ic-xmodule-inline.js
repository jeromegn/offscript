// Regression tests for Wave 8 Track B:
// 1. Cross-module / cross-unit small-function speculative inlining (`isRef`,
//    `unref`, `toRaw`, `isObject`, `isString`, `isFunction`, `clamp`, `length`
//    predicates, object-pattern destructuring), negative-absence caching across
//    many shapes + `Object.prototype` watch-epoch invalidation, and getter/Proxy
//    bailouts.
// 2. 2-way inline polymorphic read hits (`compact_ic` Standalone + Dominated +
//    ReuseShape) with 3rd/4th shape & dictionary fallbacks.
// 3. `hot_reads` + `read_feedback` (`Own`, `Inherited`, `Missing`, `Accessor`)
//    and `method_pair` single-transition method calls on `Map`, `Set`, `WeakMap`,
//    `RegExp`, and user objects (preserving exact argument/receiver evaluation).

// ---- 1. Small helper predicates, negative absence & Object.prototype invalidation ----
{
  const isObject = (val) => val !== null && typeof val === 'object';
  const isString = (val) => typeof val === 'string';
  const isFunction = (val) => typeof val === 'function';
  function isRef(r) {
    return !!(r && r.__v_isRef === true);
  }
  function unref(r) {
    return isRef(r) ? r.value : r;
  }
  function toRaw(observed) {
    const raw = observed && observed.__v_raw;
    return raw ? raw : observed;
  }
  function hasNonEmptyLen(x) {
    return x.length > 0;
  }
  function clamp(x, lo, hi) {
    return x < lo ? lo : x > hi ? hi : x;
  }
  function sumPair({ a, b }) {
    return a + b;
  }

  const nullProto = Object.create(null);
  nullProto.v = 9;
  const shapes = [
    { __v_isRef: true, value: 14 },
    { a: 1, v: 5 },
    { b: 2, c: 3, v: 7 },
    { d: 4, e: 5, f: 6, v: 11 },
    { __v_raw: { v: 13 }, v: 99 },
    nullProto,
  ];

  function runPredicates(items, rounds) {
    let acc = 0;
    let strCount = 0;
    let fnCount = 0;
    for (let r = 0; r < rounds; r++) {
      for (let i = 0; i < items.length; i++) {
        const it = items[i];
        if (isObject(it)) {
          const u = unref(it);
          const base = typeof u === 'number' ? u : toRaw(u).v;
          acc += clamp(base, 0, 20);
        } else if (isString(it)) {
          if (hasNonEmptyLen(it)) strCount += it.length;
        } else if (isFunction(it)) {
          fnCount += it(3);
        }
      }
      acc += sumPair({ a: 2, b: 3 });
    }
    return `${acc}:${strCount}:${fnCount}`;
  }

  const mixed = [...shapes, 'hello', '', (n) => n * 2, null, undefined, 17, false];
  console.log('pred-warm:', runPredicates(mixed, 400));

  // Accessor & Proxy bailout after warmup
  let getterCalls = 0;
  const getterItem = {
    get __v_isRef() {
      getterCalls++;
      return true;
    },
    get value() {
      return 19;
    },
  };
  const proxyItem = new Proxy(
    { __v_isRef: true, value: 4 },
    {
      get(target, key, recv) {
        if (key === 'value') return 16;
        return Reflect.get(target, key, recv);
      },
    },
  );
  console.log('pred-bail:', runPredicates([getterItem, proxyItem], 5), getterCalls);

  // Prototype mutation invalidating negative-absence watch epoch
  Object.prototype.__v_isRef = true;
  Object.prototype.value = 18;
  try {
    console.log('pred-proto:', runPredicates([{ onlyA: 1 }, nullProto], 4));
  } finally {
    delete Object.prototype.__v_isRef;
    delete Object.prototype.value;
  }
  console.log('pred-restored:', runPredicates(mixed, 2));
}

// ---- 2. Bimodal 2-way inline PIC (Standalone & Dominated) + 3rd/dict fallback ----
{
  function sumStandaloneBimodal(nodes) {
    let sum = 0;
    for (let i = 0; i < nodes.length; i++) {
      sum += nodes[i].payload;
    }
    return sum;
  }

  function renderVNodeBimodal(nodes) {
    let score = 0;
    for (let i = 0; i < nodes.length; i++) {
      const v = nodes[i];
      score += v.shapeFlag * 10 + v.patchFlag + (v.key === null ? 1 : 2);
    }
    return score;
  }

  const biStandalone = [
    { payload: 10 },
    { tag: 'span', payload: 25 },
    { payload: 15 },
    { tag: 'div', payload: 30 },
  ];
  const biDominated = [
    { shapeFlag: 1, patchFlag: 4, key: null },
    { type: 'p', shapeFlag: 2, patchFlag: 8, key: 'k1' },
    { shapeFlag: 3, patchFlag: 2, key: null },
    { type: 'li', shapeFlag: 4, patchFlag: 6, key: 'k2' },
  ];

  let s1 = 0;
  let s2 = 0;
  for (let r = 0; r < 500; r++) {
    s1 = sumStandaloneBimodal(biStandalone);
    s2 = renderVNodeBimodal(biDominated);
  }
  console.log('bimodal-hot:', s1, s2);

  // Introduce 3rd compact shape and dictionary object after bimodal warmup
  const dictNode = { a: 1, b: 2, shapeFlag: 5, patchFlag: 3, key: null, payload: 40 };
  delete dictNode.a;
  const triStandalone = [...biStandalone, { x: 1, y: 2, payload: 35 }, dictNode];
  const triDominated = [...biDominated, { extra: true, shapeFlag: 6, patchFlag: 1, key: 'k3' }, dictNode];
  console.log('bimodal-fallback:', sumStandaloneBimodal(triStandalone), renderVNodeBimodal(triDominated));
}

// ---- 3. `method_pair` on Map, Set, WeakMap, RegExp & user objects ----
{
  const map = new Map([
    ['a', 10],
    ['b', 20],
    ['c', 30],
  ]);
  const set = new Set(['a', 'c', 'e']);
  const wm = new WeakMap();
  const k1 = { id: 1 };
  const k2 = { id: 2 };
  wm.set(k1, 100);
  wm.set(k2, 250);
  const re = /^item-[0-9]+$/;

  class Accumulator {
    constructor(scale) {
      this.scale = scale;
    }
    combine(x, y) {
      return (x + y) * this.scale;
    }
  }
  const accObj = new Accumulator(3);

  function exerciseMethodPairs(keys, objs, tags) {
    let total = 0;
    for (let i = 0; i < keys.length; i++) {
      const k = keys[i];
      if (set.has(k)) {
        total += map.get(k) || 0;
      }
      const o = objs[i & 1];
      total += wm.get(o);
      if (re.test(tags[i])) {
        total += accObj.combine(i, 2);
      }
    }
    return total;
  }

  const keys = ['a', 'b', 'c', 'd', 'e'];
  const objs = [k1, k2];
  const tags = ['item-1', 'skip', 'item-22', 'item-333', 'nope'];
  let mp = 0;
  for (let r = 0; r < 500; r++) {
    mp = exerciseMethodPairs(keys, objs, tags);
  }
  console.log('method-pair:', mp);

  // Replace prototype method dynamically after warmup to verify live slot load
  Accumulator.prototype.combine = function (x, y) {
    return (x + y) * this.scale + 1000;
  };
  console.log('method-pair-rebound:', exerciseMethodPairs(keys, objs, tags));

  // Verify exact exception order when receiver is null/getter throws
  const order = [];
  const throwingRecv = {
    get combine() {
      order.push('getter');
      throw new Error('combine-getter-boom');
    },
  };
  function callUnobservableArgs( target, a, b ) {
    return target.combine(a + 1, b + 2);
  }
  for (let r = 0; r < 300; r++) {
    callUnobservableArgs(accObj, 1, 2);
  }
  try {
    callUnobservableArgs(throwingRecv, 4, 5);
  } catch (e) {
    order.push(e.message);
  }
  console.log('method-pair-throw:', order.join('|'));
}
