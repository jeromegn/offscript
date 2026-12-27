'use strict';

function eq(actual, expected, msg) {
  if (actual !== expected) {
    throw new Error((msg || 'mismatch') + ': expected ' + String(expected) + ', got ' + String(actual));
  }
}

// 1. View accessors (%TypedArray%.prototype & DataView.prototype) + TypedArray.length
{
  const TypedArrayProto = Object.getPrototypeOf(Uint8Array.prototype);
  const buf = new ArrayBuffer(64);
  const u8 = new Uint8Array(buf, 8, 16);
  const i32 = new Int32Array(buf, 16, 4);
  const dv = new DataView(buf, 4, 24);

  let sum = 0;
  for (let i = 0; i < 64; i++) {
    sum += u8.length + u8.byteLength + u8.byteOffset + (u8.buffer === buf ? 1 : 0);
    sum += i32.length + i32.byteLength + i32.byteOffset;
    sum += dv.byteLength + dv.byteOffset + (dv.buffer === buf ? 1 : 0);
  }
  eq(sum, 64 * (16 + 16 + 8 + 1 + 4 + 16 + 16 + 24 + 4 + 1), 'view warmup');

  // Unrelated property on %TypedArray%.prototype keeps accessors intact
  TypedArrayProto.__wave3_extra = 123;
  eq(u8.length, 16, 'u8.length after extra');
  eq(u8.byteOffset, 8, 'u8.byteOffset after extra');
  delete TypedArrayProto.__wave3_extra;

  // Mid-loop override & restore of each %TypedArray%.prototype accessor
  for (const [prop, overrideVal, expectedOrig] of [
    ['byteOffset', 991, 8],
    ['byteLength', 992, 16],
    ['buffer', 'ta-custom-buf', buf],
    ['length', 993, 16],
  ]) {
    const desc = Object.getOwnPropertyDescriptor(TypedArrayProto, prop);
    let sawOverride = 0;
    for (let i = 0; i < 40; i++) {
      if (i === 20) {
        Object.defineProperty(TypedArrayProto, prop, {
          configurable: true,
          get() { return overrideVal; },
        });
      }
      const v = u8[prop];
      if (i < 20) eq(v, expectedOrig, 'ta pre ' + prop);
      else {
        eq(v, overrideVal, 'ta post ' + prop);
        sawOverride++;
      }
    }
    eq(sawOverride, 20, 'ta override count ' + prop);
    Object.defineProperty(TypedArrayProto, prop, desc);
    eq(u8[prop], expectedOrig, 'ta restored ' + prop);
    eq(i32.length, 4, 'i32 restored after ' + prop);
  }

  // Mid-loop override & restore of each DataView.prototype accessor
  for (const [prop, overrideVal, expectedOrig] of [
    ['byteOffset', 881, 4],
    ['byteLength', 882, 24],
    ['buffer', 'dv-custom-buf', buf],
  ]) {
    const desc = Object.getOwnPropertyDescriptor(DataView.prototype, prop);
    for (let i = 0; i < 40; i++) {
      if (i === 20) {
        Object.defineProperty(DataView.prototype, prop, {
          configurable: true,
          get() { return overrideVal; },
        });
      }
      eq(dv[prop], i < 20 ? expectedOrig : overrideVal, 'dv ' + prop + ' #' + i);
    }
    Object.defineProperty(DataView.prototype, prop, desc);
    eq(dv[prop], expectedOrig, 'dv restored ' + prop);
  }

  // Instance-level shadow still observed even when prototype is pinned
  const shadowed = new Uint8Array(buf, 8, 10);
  eq(shadowed.length, 10, 'shadowed pre');
  Object.defineProperty(shadowed, 'length', { value: 42, configurable: true });
  eq(shadowed.length, 42, 'shadowed own length');
  eq(u8.length, 16, 'unshadowed u8.length');
}

// 2. TypedArray default species (fs_typedarray_default_species)
{
  const TypedArrayCtor = Object.getPrototypeOf(Uint8Array);
  const u8 = new Uint8Array([10, 20, 30, 40, 50]);
  for (let i = 0; i < 40; i++) {
    const s = u8.subarray(1, 4);
    const c = u8.slice(1, 3);
    eq(s instanceof Uint8Array, true, 'subarray warm');
    eq(c instanceof Uint8Array, true, 'slice warm');
    eq(s[0], 20, 'subarray val');
  }

  // Override Uint8Array[Symbol.species] mid-loop
  for (let i = 0; i < 30; i++) {
    if (i === 15) {
      Object.defineProperty(Uint8Array, Symbol.species, {
        configurable: true,
        value: Int8Array,
      });
    }
    const c = u8.slice(1, 3);
    if (i < 15) eq(c instanceof Uint8Array, true, 'species pre');
    else eq(c instanceof Int8Array, true, 'species post');
  }
  delete Uint8Array[Symbol.species];
  eq(u8.slice(1, 3) instanceof Uint8Array, true, 'species deleted restored');

  // Override Uint8Array.prototype.constructor mid-loop
  const origCtor = Uint8Array.prototype.constructor;
  let ctorHits = 0;
  function CustomTA(len) {
    ctorHits++;
    return new Uint16Array(len);
  }
  CustomTA[Symbol.species] = CustomTA;
  for (let i = 0; i < 20; i++) {
    if (i === 10) Uint8Array.prototype.constructor = CustomTA;
    const c = u8.slice(0, 2);
    if (i >= 10) eq(c instanceof Uint16Array, true, 'proto ctor override');
  }
  eq(ctorHits, 10, 'proto ctor hits');
  Uint8Array.prototype.constructor = origCtor;
  eq(u8.slice(0, 2) instanceof Uint8Array, true, 'proto ctor restored');

  // Override %TypedArray%[Symbol.species]
  const origSpeciesDesc = Object.getOwnPropertyDescriptor(TypedArrayCtor, Symbol.species);
  Object.defineProperty(TypedArrayCtor, Symbol.species, {
    configurable: true,
    get() { return Int16Array; },
  });
  eq(u8.slice(0, 2) instanceof Int16Array, true, 'base species override');
  Object.defineProperty(TypedArrayCtor, Symbol.species, origSpeciesDesc);
  eq(u8.slice(0, 2) instanceof Uint8Array, true, 'base species restored');

  // Override Object.setPrototypeOf(Uint8Array, ...)
  const altBase = { [Symbol.species]: Int32Array };
  Object.setPrototypeOf(Uint8Array, altBase);
  eq(u8.slice(0, 2) instanceof Int32Array, true, 'ctor proto override');
  Object.setPrototypeOf(Uint8Array, TypedArrayCtor);
  eq(u8.slice(0, 2) instanceof Uint8Array, true, 'ctor proto restored');

  // Own constructor on instance while realm pin is intact
  const ownInst = new Uint8Array([1, 2, 3]);
  ownInst.constructor = Int8Array;
  eq(ownInst.slice(0, 2) instanceof Int8Array, true, 'instance own ctor');
}

// 3. RegExp prototype & symbol protectors
{
  const re = /a(\d)/g;
  for (let i = 0; i < 40; i++) {
    eq('a1-a2'.replace(re, 'b$1'), 'b1-b2', 're replace warm');
    eq('xxa3yy'.search(/a\d/), 2, 're search warm');
    eq('a1,a2'.split(/,/).length, 2, 're split warm');
    eq('a1'.match(/a\d/)[0], 'a1', 're match warm');
  }

  // Mid-loop override & restore of RegExp.prototype.exec
  const origExec = RegExp.prototype.exec;
  let execCalls = 0;
  for (let i = 0; i < 20; i++) {
    if (i === 10) {
      RegExp.prototype.exec = function (s) {
        execCalls++;
        return origExec.call(this, s);
      };
    }
    eq(/abc/.test('zabc'), true, 'exec test #' + i);
  }
  eq(execCalls, 10, 'exec override calls');
  RegExp.prototype.exec = origExec;
  execCalls = 0;
  eq(/abc/.test('zabc'), true, 'exec restored');
  eq(execCalls, 0, 'exec restored no calls');

  // Mid-loop override & restore of RegExp.prototype[Symbol.replace/match/split/search]
  for (const [sym, callFn, expectedOrig, tag] of [
    [Symbol.replace, () => 'a1'.replace(/a\d/, 'X'), 'X', 'replace'],
    [Symbol.match, () => { const m = 'a1'.match(/a\d/); return Array.isArray(m) ? m[0] : m; }, 'a1', 'match'],
    [Symbol.split, () => { const p = 'a,b'.split(/,/); return Array.isArray(p) ? p.join('|') : p; }, 'a|b', 'split'],
    [Symbol.search, () => 'zza1'.search(/a\d/), 2, 'search'],
  ]) {
    const orig = RegExp.prototype[sym];
    for (let i = 0; i < 20; i++) {
      if (i === 10) {
        RegExp.prototype[sym] = function () { return 'CUSTOM_' + tag; };
      }
      const res = callFn();
      eq(res, i < 10 ? expectedOrig : 'CUSTOM_' + tag, 're sym ' + tag + ' #' + i);
    }
    RegExp.prototype[sym] = orig;
    eq(callFn(), expectedOrig, 're sym restored ' + tag);
  }

  // Own symbol override on instance while prototype is pinned
  const ownRe = /a/;
  ownRe[Symbol.replace] = () => 'OWN_REP';
  eq('a'.replace(ownRe, 'b'), 'OWN_REP', 'own re @@replace');

  // RegExp.prototype.flags getter override & restore
  const origFlagsDesc = Object.getOwnPropertyDescriptor(RegExp.prototype, 'flags');
  let flagsCalls = 0;
  Object.defineProperty(RegExp.prototype, 'flags', {
    configurable: true,
    get() {
      flagsCalls++;
      return 'i';
    },
  });
  eq('A,B'.split(/a/).length, 2, 'flags override split');
  eq(flagsCalls > 0, true, 'flags getter called');
  Object.defineProperty(RegExp.prototype, 'flags', origFlagsDesc);

  // RegExp[Symbol.species] override & restore
  const origReSpecies = Object.getOwnPropertyDescriptor(RegExp, Symbol.species);
  let reSpeciesCalls = 0;
  Object.defineProperty(RegExp, Symbol.species, {
    configurable: true,
    get() {
      reSpeciesCalls++;
      return RegExp;
    },
  });
  eq('a,b'.split(/,/).length, 2, 're species split');
  eq(reSpeciesCalls > 0, true, 're species getter called');
  Object.defineProperty(RegExp, Symbol.species, origReSpecies);
}

// 4. Promise species & resolve identity
{
  const p = Promise.resolve(10);
  for (let i = 0; i < 40; i++) {
    const q = p.then(x => x + 1);
    eq(q instanceof Promise, true, 'promise warm');
    eq(Promise.resolve(p) === p, true, 'promise resolve warm');
  }

  const origPSpecies = Object.getOwnPropertyDescriptor(Promise, Symbol.species);
  let pSpeciesHits = 0;
  for (let i = 0; i < 20; i++) {
    if (i === 10) {
      Object.defineProperty(Promise, Symbol.species, {
        configurable: true,
        get() {
          pSpeciesHits++;
          return Promise;
        },
      });
    }
    p.then(x => x);
  }
  eq(pSpeciesHits, 10, 'promise species override hits');
  Object.defineProperty(Promise, Symbol.species, origPSpecies);

  // Own constructor override on a promise instance
  const p2 = Promise.resolve(99);
  function FakePromise(exec) {
    exec(() => {}, () => {});
    this.isFake = true;
  }
  FakePromise[Symbol.species] = FakePromise;
  p2.constructor = FakePromise;
  eq(Promise.resolve(p2) === p2, false, 'promise own ctor resolve');
  eq(p2.then(() => {}).isFake, true, 'promise own ctor then');
}

// 5. Array iteration, iterator.next, iterator.return, and Array species
{
  const arr = [1, 2, 3, 4];
  const arrIterProto = Object.getPrototypeOf(arr[Symbol.iterator]());
  let sum = 0;
  for (let i = 0; i < 40; i++) {
    for (const x of arr) {
      sum += x;
      if (x === 2) break;
    }
    const m = arr.map(x => x + 1);
    sum += m[0];
  }
  eq(sum, 40 * (1 + 2 + 2), 'array iter warm');

  // Mid-loop ArrayIteratorPrototype.return installation & removal
  let returnCalls = 0;
  for (let i = 0; i < 20; i++) {
    if (i === 10) {
      arrIterProto.return = function () {
        returnCalls++;
        return { value: undefined, done: true };
      };
    }
    for (const x of arr) {
      if (x === 2) break;
    }
  }
  eq(returnCalls, 10, 'array iter return called');
  delete arrIterProto.return;
  returnCalls = 0;
  for (const x of arr) {
    if (x === 2) break;
  }
  eq(returnCalls, 0, 'array iter return deleted');

  // Mid-loop ArrayIteratorPrototype.next override & restore
  const origNext = arrIterProto.next;
  let nextHits = 0;
  for (let i = 0; i < 10; i++) {
    if (i === 5) {
      arrIterProto.next = function () {
        nextHits++;
        return origNext.call(this);
      };
    }
    let s = 0;
    for (const x of [7, 8]) s += x;
    eq(s, 15, 'array iter next sum #' + i);
  }
  eq(nextHits, 5 * 3, 'array iter next override hits');
  arrIterProto.next = origNext;

  // Mid-loop Array.prototype[Symbol.iterator] override & restore
  const origIter = Array.prototype[Symbol.iterator];
  let iterHits = 0;
  Array.prototype[Symbol.iterator] = function () {
    iterHits++;
    return origIter.call(this);
  };
  let s2 = 0;
  for (const x of [3, 4]) s2 += x;
  eq(s2, 7, 'array @@iterator override');
  eq(iterHits, 1, 'array @@iterator hits');
  Array.prototype[Symbol.iterator] = origIter;

  // Array[Symbol.species] override & restore
  class SubArray extends Array {}
  const origArrSpecies = Object.getOwnPropertyDescriptor(Array, Symbol.species);
  Object.defineProperty(Array, Symbol.species, {
    configurable: true,
    get() { return SubArray; },
  });
  eq(arr.map(x => x * 2) instanceof SubArray, true, 'array species map');
  eq(arr.filter(x => x > 2) instanceof SubArray, true, 'array species filter');
  Object.defineProperty(Array, Symbol.species, origArrSpecies);
  eq(arr.map(x => x * 2) instanceof SubArray, false, 'array species restored');
}

// 6. Proxy trap dispatch, Vue 3 class-prototype handlers, shape transitions,
//    Object.prototype trap inheritance, & static-name caching (>300 keys)
{
  class BaseHandler {
    constructor(tag) { this._tag = tag; }
    get(target, key, receiver) {
      return Reflect.get(target, key, receiver);
    }
  }
  class MutableHandler extends BaseHandler {
    constructor() { super('mut'); }
    set(target, key, value, receiver) {
      return Reflect.set(target, key, value, receiver);
    }
    has(target, key) {
      return Reflect.has(target, key);
    }
  }
  const ch = new MutableHandler();
  const target = { a: 10, b: 20 };
  const pClass = new Proxy(target, ch);

  for (let i = 0; i < 50; i++) {
    eq(pClass.a, 10, 'class proxy get a');
    eq(pClass.b, 20, 'class proxy get b');
    eq('a' in pClass, true, 'class proxy has a');
    pClass.a = 10;
  }

  // Mutate inherited method on BaseHandler.prototype in place
  const origBaseGet = BaseHandler.prototype.get;
  BaseHandler.prototype.get = function (t, k) { return t[k] + 100; };
  eq(pClass.a, 110, 'class proxy mutated base get');
  BaseHandler.prototype.get = origBaseGet;
  eq(pClass.a, 10, 'class proxy restored base get');

  // Shadow inherited trap on instance (shape transition from cached -1)
  ch.get = function (t, k) { return t[k] + 200; };
  eq(pClass.a, 210, 'class proxy shadowed own get');
  delete ch.get;
  eq(pClass.a, 10, 'class proxy deleted shadow get');

  // Literal handler: in-place mutation, accessor redefinition, deletion, Object.prototype trap
  const lh = {
    get(t, k) { return t[k]; },
    set(t, k, v) { t[k] = v; return true; },
  };
  const pLit = new Proxy({ x: 1, y: 2 }, lh);
  for (let i = 0; i < 40; i++) {
    eq(pLit.x, 1, 'lit proxy warm');
    eq('x' in pLit, true, 'lit proxy has warm');
  }
  lh.get = function (t, k) { return t[k] * 3; };
  eq(pLit.y, 6, 'lit proxy mutated get');

  let trapGetterCount = 0;
  Object.defineProperty(lh, 'get', {
    configurable: true,
    get() {
      trapGetterCount++;
      return (t, k) => t[k] * 5;
    },
  });
  eq(pLit.y, 10, 'lit proxy getter trap 1');
  eq(pLit.y, 10, 'lit proxy getter trap 2');
  eq(trapGetterCount, 2, 'lit proxy getter trap count');

  delete lh.get;
  eq(pLit.y, 2, 'lit proxy deleted get falls through');

  // Inherited trap on Object.prototype
  let objProtoHasCount = 0;
  Object.prototype.has = function (t, k) {
    objProtoHasCount++;
    return k === 'magic';
  };
  eq('magic' in pLit, true, 'object.proto has true');
  eq('x' in pLit, false, 'object.proto has false');
  eq(objProtoHasCount, 2, 'object.proto has count');
  delete Object.prototype.has;
  eq('x' in pLit, true, 'object.proto has deleted');

  // Non-callable trap throws TypeError
  lh.get = 42;
  let threw = false;
  try { void pLit.x; } catch (e) { threw = e instanceof TypeError; }
  eq(threw, true, 'non-callable trap TypeError');
  delete lh.get;

  // Non-configurable non-writable target invariant still enforced
  const frozenTarget = {};
  Object.defineProperty(frozenTarget, 'k', { value: 7, writable: false, configurable: false });
  const pInv = new Proxy(frozenTarget, { get() { return 8; } });
  let invThrew = false;
  try { void pInv.k; } catch (e) { invThrew = e instanceof TypeError; }
  eq(invThrew, true, 'proxy get invariant TypeError');

  // Stress fs_name_text_cache with many distinct named proxy reads + Map/Set key reuse
  const seenKeys = new Map();
  const keyProxy = new Proxy({}, {
    get(_t, k) {
      seenKeys.set(k, (seenKeys.get(k) || 0) + 1);
      return k;
    },
  });
  for (let r = 0; r < 5; r++) {
    eq(keyProxy.alpha, 'alpha', 'named proxy alpha');
    eq(keyProxy.beta, 'beta', 'named proxy beta');
    eq(keyProxy.gamma, 'gamma', 'named proxy gamma');
    eq(keyProxy.delta, 'delta', 'named proxy delta');
    eq(keyProxy.__v_isReactive, '__v_isReactive', 'named proxy reactive');
    eq(keyProxy.__v_isReadonly, '__v_isReadonly', 'named proxy readonly');
  }
  eq(seenKeys.get('alpha'), 5, 'map count alpha');
  eq(seenKeys.get('__v_isReactive'), 5, 'map count reactive');
}

// 7. Flat dynamic string equality & hashing (narrow + wide, same + shifted offsets)
{
  function makeDyn(s) {
    return ('_' + s + '_').slice(1, s.length + 1);
  }
  const lengths = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 32, 64];
  const map = new Map();
  for (const len of lengths) {
    let base = '';
    for (let i = 0; i < len; i++) base += String.fromCharCode(65 + (i % 26));
    const a = makeDyn(base);
    const b = ('__' + base + '__').slice(2, len + 2); // shifted offset
    const c = (base + '').split('').join(''); // start=0 fresh StringBytes
    eq(a === b, true, 'narrow eq shifted len=' + len);
    eq(a === c, true, 'narrow eq same len=' + len);
    eq(b === c, true, 'narrow eq b==c len=' + len);
    map.set(a, len);
    eq(map.get(b), len, 'map narrow shifted len=' + len);
    eq(map.get(c), len, 'map narrow fresh len=' + len);

    for (let pos = 0; pos < len; pos++) {
      const diff = base.slice(0, pos) + String.fromCharCode(97 + (pos % 26)) + base.slice(pos + 1);
      const d0 = (diff + '').split('').join('');
      const dShift = ('xxx' + diff).slice(3);
      eq(c === d0, false, 'narrow ne same len=' + len + ' pos=' + pos);
      eq(a === dShift, false, 'narrow ne shifted len=' + len + ' pos=' + pos);
      eq(map.has(d0), false, 'map narrow ne len=' + len + ' pos=' + pos);
    }

    // Wide UTF-16 strings
    if (len > 0) {
      let wbase = '';
      for (let i = 0; i < len; i++) wbase += String.fromCharCode(0x03B1 + (i % 20));
      const wa = ('\u03A9' + wbase).slice(1);
      const wb = ('\u03A9\u03A9' + wbase).slice(2);
      const wc = wbase.split('').join('');
      eq(wa === wb, true, 'wide eq shifted len=' + len);
      eq(wa === wc, true, 'wide eq same len=' + len);
      map.set(wa, 1000 + len);
      eq(map.get(wb), 1000 + len, 'map wide shifted len=' + len);
      eq(map.get(wc), 1000 + len, 'map wide fresh len=' + len);
      for (let pos = 0; pos < len; pos++) {
        const wdiff = wbase.slice(0, pos) + '\u03C9' + wbase.slice(pos + 1);
        eq(wc === wdiff.split('').join(''), false, 'wide ne same len=' + len + ' pos=' + pos);
        eq(wa === ('\u03A9\u03A9' + wdiff).slice(2), false, 'wide ne shifted len=' + len + ' pos=' + pos);
      }
    }
  }
}

print('wave3-guards-proxy-runtime ok');
