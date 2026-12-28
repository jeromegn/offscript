// Wave 5 Track D regression test covering:
// 1. instanceof memoization & 1-hop plain/exotic/null-proto fast paths + invalidation
// 2. NewSite constructor slack-tracking pre-sizing (empty, small, 28-field, >64-field, class, polymorphic)
// 3. O(1) atom-tag & cached-hash string equality + SIMD/i64 fs_string_units_equal_memory + fs_literal_rest
// 4. SIMD/SWAR JSON.stringify (StaticString, StringBytes, StringChars, ropes, Latin-1, lone surrogates)
// 5. Built-in prototype PROPERTY_PINNED descriptor preservation & mutability
'use strict';

const out = [];
function log(tag, val) {
  out.push(tag + ': ' + JSON.stringify(val));
}

// =========================================================================
// 1. instanceof fast paths & fs_hook_epoch invalidation
// =========================================================================
(function testInstanceof() {
  class Base {}
  class Mid extends Base {}
  class Leaf extends Mid {}
  function PlainCtor() {}

  const plainObj = { a: 1 };
  const nullProto = Object.create(null);
  const mapObj = new Map();
  const setObj = new Set();
  const dateObj = new Date(0);
  const u8Obj = new Uint8Array(2);
  const errObj = new RangeError('boom');
  const leafObj = new Leaf();
  const plainInst = new PlainCtor();
  const arrObj = [1, 2];

  const ctors = [Object, Array, Map, Set, Date, RegExp, Uint8Array, Error, RangeError, Base, Mid, Leaf, PlainCtor];
  const samples = [plainObj, nullProto, mapObj, setObj, dateObj, u8Obj, errObj, leafObj, plainInst, arrObj, 'str', 42, null, undefined, true];

  function check(v, C) { return v instanceof C; }
  function matrix() {
    return ctors.map((C) => samples.map((v) => (check(v, C) ? '1' : '0')).join(''));
  }

  for (let i = 0; i < 6; i++) matrix();
  log('inst-matrix', matrix());

  // Receiver & middle prototype mutation
  const m = new Base();
  for (let i = 0; i < 4; i++) { check(m, Base); check(m, Mid); }
  Object.setPrototypeOf(m, Mid.prototype);
  log('inst-recv-move', [check(m, Base), check(m, Mid), check(m, Leaf)]);
  Object.setPrototypeOf(m, null);
  log('inst-recv-null', [check(m, Base), check(m, Object)]);

  // Proxy receiver getPrototypeOf trap must still fire
  let proxyGets = 0;
  const pRecv = new Proxy(new Base(), {
    getPrototypeOf(t) { proxyGets++; return Reflect.getPrototypeOf(t); }
  });
  for (let i = 0; i < 4; i++) check(pRecv, Base);
  log('inst-proxy-recv', [check(pRecv, Base), check(pRecv, Map), proxyGets]);

  // Symbol.hasInstance hook on ancestor invalidates memo
  let hookCalls = 0;
  Object.defineProperty(Base, Symbol.hasInstance, {
    configurable: true,
    value(v) { hookCalls++; return v === 99; }
  });
  log('inst-hook', [check(99, Leaf), check(leafObj, Leaf), check(leafObj, Base), check(mapObj, Map), hookCalls]);
  delete Base[Symbol.hasInstance];
  log('inst-hook-del', [check(99, Leaf), check(leafObj, Leaf), hookCalls]);

  // Function prototype chain mutation invalidates memo
  function HookParent() {}
  Object.defineProperty(HookParent, Symbol.hasInstance, { value() { return true; } });
  Object.setPrototypeOf(Mid, HookParent);
  log('inst-parent-mut', [check({}, Leaf), check({}, Base)]);
  Object.setPrototypeOf(Mid, Base);
  log('inst-parent-restored', [check({}, Leaf), check(leafObj, Leaf)]);

  // Writable prototype replacement & non-object prototype TypeError
  const nextProto = {};
  PlainCtor.prototype = nextProto;
  log('inst-proto-swap', [check(plainInst, PlainCtor), check(Object.create(nextProto), PlainCtor)]);
  function BadProto() {}
  for (let i = 0; i < 4; i++) check({}, BadProto);
  BadProto.prototype = 123;
  let badErr = 'none';
  try { check({}, BadProto); } catch (e) { badErr = e.name; }
  log('inst-bad-proto', [badErr, check(1, BadProto)]);

  // Bound function defers to target
  const boundLeaf = Leaf.bind(null);
  log('inst-bound', [check(leafObj, boundLeaf), check(plainObj, boundLeaf)]);
})();

// =========================================================================
// 2. NewSite constructor slack-tracking pre-sizing
// =========================================================================
(function testNewSite() {
  function EmptyCtor() {}
  function Small3(a, b, c) {
    this.a = a; this.b = b; this.c = c;
  }
  function Med6(x) {
    this.p0 = x; this.p1 = x + 1; this.p2 = x + 2;
    this.p3 = x + 3; this.p4 = x + 4; this.p5 = x + 5;
  }
  // 28-field constructor matching React Flight `eP` with nested exotic constructors
  function FlightReq28(id) {
    const s1 = new Set();
    const s2 = new Set();
    this.type = 20;
    this.status = 10;
    this.flushScheduled = false;
    this.destination = null;
    this.fatalError = null;
    this.bundlerConfig = id;
    this.cache = new Map();
    this.cacheController = null;
    this.pendingChunks = 0;
    this.nextChunkId = 0;
    this.hints = s2;
    this.abortableTasks = s1;
    this.pingedTasks = [];
    this.completedImportChunks = [];
    this.completedHintChunks = [];
    this.completedRegularChunks = [];
    this.completedErrorChunks = [];
    this.writtenSymbols = new Map();
    this.writtenClientReferences = new Map();
    this.writtenServerReferences = new Map();
    this.writtenObjects = new WeakMap();
    this.writtenImportStrings = new Map();
    this.writtenImportStringsSize = 0;
    this.temporaryReferences = undefined;
    this.identifierPrefix = 'p' + id;
    this.identifierCount = 1;
    this.taintCleanupQueue = [];
    this.onError = null;
  }
  class Class12 {
    constructor(v) {
      this.f0 = v; this.f1 = v + 1; this.f2 = v + 2; this.f3 = v + 3;
      this.f4 = v + 4; this.f5 = v + 5; this.f6 = v + 6; this.f7 = v + 7;
      this.f8 = v + 8; this.f9 = v + 9; this.f10 = v + 10; this.f11 = v + 11;
    }
  }
  class Class2 {
    constructor(a, b) { this.x = a; this.y = b; }
  }
  function Dict70(v) {
    for (let i = 0; i < 70; i++) this['k' + i] = v + i;
  }
  function OverrideCtor(retObj) {
    this.ignored = 1;
    if (retObj) return { custom: 42 };
    return 7;
  }

  let last28 = null;
  let lastC12 = null;
  let lastC2 = null;
  let lastEmpty = null;
  let lastSmall = null;
  let lastMed = null;
  let lastDict = null;
  for (let i = 0; i < 10; i++) {
    lastEmpty = new EmptyCtor();
    lastSmall = new Small3(i, i + 1, i + 2);
    lastMed = new Med6(i);
    last28 = new FlightReq28(i);
    lastC12 = new Class12(i);
    lastC2 = new Class2(i, i * 2);
    lastDict = new Dict70(i);
  }
  // Grow beyond learned 28-slot capacity
  last28.extra29 = 'grown';
  last28.extra30 = 'ok';
  log('new-28', [
    Object.keys(last28).length,
    Object.keys(last28)[0],
    Object.keys(last28)[27],
    last28.identifierPrefix,
    last28.extra29,
    last28.extra30,
    last28 instanceof FlightReq28,
    last28.cache instanceof Map,
    last28.hints instanceof Set,
  ]);
  log('new-sizes', [
    Object.keys(lastEmpty).length,
    Object.keys(lastSmall).join(','),
    lastSmall.c,
    Object.keys(lastMed).length,
    lastMed.p5,
    Object.keys(lastC12).length,
    lastC12.f11,
    lastC12 instanceof Class12,
    lastC2.x + lastC2.y,
    Object.keys(lastDict).length,
    lastDict.k0,
    lastDict.k69,
  ]);

  // Polymorphic new site switching constructors & return override
  function makePoly(C, a) { return new C(a); }
  const polyResults = [];
  for (let i = 0; i < 6; i++) {
    const a = makePoly(FlightReq28, i);
    const b = makePoly(EmptyCtor, i);
    const c = makePoly(OverrideCtor, i % 2 === 0);
    const d = makePoly(Class12, i);
    if (i === 5) {
      polyResults.push(Object.keys(a).length, Object.keys(b).length, c.custom || c.ignored, Object.keys(d).length);
    }
  }
  log('new-poly', polyResults);

  // Prototype swap after warmup
  function SwapCtor(v) {
    this.a = v; this.b = v + 1; this.c = v + 2; this.d = v + 3; this.e = v + 4; this.f = v + 5;
  }
  for (let i = 0; i < 6; i++) new SwapCtor(i);
  const altProto = { tag: 'alt' };
  SwapCtor.prototype = altProto;
  const swapped = new SwapCtor(9);
  log('new-swap', [Object.getPrototypeOf(swapped) === altProto, swapped.tag, swapped.f]);
})();

// =========================================================================
// 3. String equality (atom-tag, hash, SIMD fs_string_units_equal_memory)
// =========================================================================
(function testStringEq() {
  function dyn(s) { return ('_' + s + '_').slice(1, s.length + 1); }
  function rope(s) {
    let out = '';
    for (let i = 0; i < s.length; i += 3) out += s.slice(i, i + 3);
    return out;
  }

  const cases = [
    '', 'a', 'ab', 'abc', 'abcd', 'abcde', 'abcdef', 'abcdefg', 'abcdefgh',
    'abcdefghi', '0123456789abcde', '0123456789abcdef', '0123456789abcdefg',
    '0123456789abcdef0123456789abcdef',
    'children', 'dangerouslySetInnerHTML', 'fulfilled', 'rejected', 'pending',
    'caf\u00e9', 'caf\u00e9_0123456789',
    '\u65e5', '\u65e5\u672c', '\u65e5\u672c\u8a9e', '\u65e5\u672c\u8a9e\u30c6\u30b9\u30c8\u6587\u5b57\u5217',
    '\ud83d\ude00\ud83c\udf89hello\ud83d\ude80',
  ];

  let pass = 0;
  let total = 0;
  for (const lit of cases) {
    const d1 = dyn(lit);
    const d2 = dyn(lit);
    const r = rope(lit);
    total += 4;
    if (d1 === lit) pass++;
    if (lit === d2) pass++;
    if (d1 === d2) pass++;
    if (r === lit) pass++;

    // Mutate single character at start, middle, lane 7, and end
    if (lit.length > 0) {
      const positions = [0, lit.length - 1];
      if (lit.length > 4) positions.push(3);
      if (lit.length > 8) positions.push(7, 8);
      if (lit.length > 16) positions.push(15, 16);
      for (const pos of positions) {
        const ch = lit.charCodeAt(pos) === 120 ? 'y' : 'x';
        const diff = lit.slice(0, pos) + ch + lit.slice(pos + 1);
        total += 2;
        if (diff !== lit) pass++;
        if (dyn(diff) !== lit) pass++;
      }
    }
  }
  log('str-eq-lengths', [pass, total, pass === total]);

  // Literal equality & atom propagation across dynamic strings + property lookup + length
  const obj = { children: 11, dangerouslySetInnerHTML: 22, fulfilled: 33, x: 44 };
  const dynKeys = ['children', 'dangerouslySetInnerHTML', 'fulfilled', 'x'].map(dyn);
  const litHits = [
    dynKeys[0] === 'children',
    dynKeys[1] === 'dangerouslySetInnerHTML',
    dynKeys[2] === 'fulfilled',
    dynKeys[3] === 'x',
    dynKeys[0] === 'fulfilled',
    dynKeys[1] === 'children',
  ];
  // Repeat comparisons after atom stamping + verify property reads & .length
  const postAtom = [
    dynKeys[0] === 'children',
    dynKeys[1] === 'dangerouslySetInnerHTML',
    dynKeys[0] === 'otherKey',
    obj[dynKeys[0]],
    obj[dynKeys[1]],
    obj[dynKeys[2]],
    obj[dynKeys[3]],
    dynKeys[0].length,
    dynKeys[1].length,
  ];
  // Atom propagation in fs_equal_flat_units (enumerated key === fresh dynamic string)
  const enumKeys = [];
  for (const k in obj) enumKeys.push(k);
  const fresh = dyn('dangerouslySetInnerHTML');
  const eqEnum = enumKeys[1] === fresh;
  const map = new Map([[fresh, 99], ['children', 88]]);
  log('str-atoms', [litHits, postAtom, eqEnum, fresh === enumKeys[1], map.get(dynKeys[1]), map.get(dynKeys[0]), fresh.length]);
})();

// =========================================================================
// 4. SIMD/SWAR JSON.stringify (StaticString, StringBytes, StringChars, escapes, surrogates)
// =========================================================================
(function testJsonStringify() {
  function dynBytes(s) { return ('Z' + s + 'Z').slice(1, s.length + 1); }

  // StaticString pure ASCII across SIMD boundary lengths
  const statics = [
    '', 'a', 'ab', 'abc', 'abcd', 'abcde', 'abcdefg', 'abcdefgh', 'abcdefghi',
    '0123456789abcde', '0123456789abcdef', '0123456789abcdefg',
    'The quick brown fox jumps over the lazy dog 0123456789!@#$%^&*()-_=+[]{}|;:,.<>?/',
  ];
  log('json-static-plain', statics.map((s) => JSON.stringify(s)));

  // StaticString with escapes at various positions + Latin-1 + BMP + surrogates
  const staticSpecials = [
    '"', '\\', '\b\f\n\r\t\u0000\u0001\u001f',
    '0123456"89abcdef',
    '01234567"9abcdef',
    '012345678\\abcdef',
    '0123456789abcd\nf',
    'caf\u00e9',
    '0123456789caf\u00e9_tail',
    '\u65e5\u672c\u8a9e',
    'ascii_prefix_\u65e5\u672c\u8a9e_"quoted"',
    '\ud83d\ude00',
    '\ud800',
    '\udfff',
    '\ud800a',
    'a\udc00',
    '\udc00\ud800',
    '01234567\ud800tail',
  ];
  log('json-static-special', staticSpecials.map((s) => JSON.stringify(s)));

  // Dynamic StringBytes with escapes at every lane 0..15 + Latin-1 high bytes (0x80..0xff)
  const dynCases = [];
  for (let pos = 0; pos < 16; pos++) {
    const base = 'abcdefghijklmnop';
    const withQuote = dynBytes(base.slice(0, pos) + '"' + base.slice(pos + 1));
    const withSlash = dynBytes(base.slice(0, pos) + '\\' + base.slice(pos + 1));
    const withCtrl = dynBytes(base.slice(0, pos) + '\x07' + base.slice(pos + 1));
    dynCases.push(JSON.stringify(withQuote), JSON.stringify(withSlash), JSON.stringify(withCtrl));
  }
  log('json-dyn-lanes', dynCases);

  // Latin-1 high bytes (0x80..0xff) must NOT trigger false escape in 8-byte SWAR scanner
  let latin1 = '';
  for (let c = 128; c < 256; c++) latin1 += String.fromCharCode(c);
  const latin1Dyn = dynBytes(latin1);
  log('json-latin1', [
    JSON.stringify(latin1Dyn) === '"' + latin1Dyn + '"',
    JSON.stringify(latin1Dyn).length,
    JSON.stringify(dynBytes('abc\u0080\u009f\u00a0\u00e9\u00ff"end')),
    JSON.stringify(dynBytes('01234567\u00e9\u00ff01234567\n')),
  ]);

  // Mixed object forcing narrow -> wide promotion mid-stringify
  const mixed = {
    k1: 'plain_static_key_0123456789',
    k2: dynBytes('plain_dyn_bytes_0123456789abcdef'),
    k3: dynBytes('escaped_dyn_\t_"\\_\u0000'),
    k4: 'wide_\u65e5\u672c\u8a9e_\ud83d\ude00_\ud800',
    k5: dynBytes('after_wide_0123456789'),
    k6: 'static_after_wide_0123456789',
  };
  log('json-mixed', JSON.stringify(mixed));
})();

// =========================================================================
// 5. Built-in prototype PROPERTY_PINNED descriptor & mutability checks
// =========================================================================
(function testPinnedPrototypes() {
  const checks = [
    [Set.prototype, ['has', 'add', 'delete', 'clear']],
    [Map.prototype, ['get', 'set', 'has', 'delete', 'clear']],
    [String.prototype, ['startsWith', 'endsWith', 'includes', 'indexOf', 'slice', 'substring', 'charCodeAt', 'codePointAt', 'toLowerCase', 'toUpperCase', 'trim']],
    [Array.prototype, ['push', 'pop', 'shift', 'includes', 'indexOf', 'slice', 'join', 'map', 'forEach', 'filter']],
    [RegExp.prototype, ['test']],
  ];
  let descOk = true;
  for (const [proto, names] of checks) {
    for (const name of names) {
      const d = Object.getOwnPropertyDescriptor(proto, name);
      if (!d || d.writable !== true || d.enumerable !== false || d.configurable !== true || typeof d.value !== 'function') {
        descOk = false;
      }
    }
  }
  log('pin-descs', descOk);

  // Overwrite, observe custom behavior, and restore (verifies writable + epoch invalidation)
  const origPush = Array.prototype.push;
  const origSlice = String.prototype.slice;
  const origMapGet = Map.prototype.get;
  const origSetHas = Set.prototype.has;
  const origReTest = RegExp.prototype.test;

  const a = [1, 2];
  const m = new Map([['k', 7]]);
  const s = new Set(['k']);
  const re = /abc/;
  // Warm before mutation
  for (let i = 0; i < 4; i++) {
    a.push(i); a.pop();
    'hello'.slice(1, 3);
    m.get('k');
    s.has('k');
    re.test('abc');
  }

  Array.prototype.push = function () { return 777; };
  String.prototype.slice = function () { return 'OVERRIDDEN'; };
  Map.prototype.get = function () { return 888; };
  Set.prototype.has = function () { return 'YES'; };
  RegExp.prototype.test = function () { return 'PATCHED'; };

  const mutated = [a.push(3), 'hello'.slice(1, 3), m.get('k'), s.has('k'), re.test('abc')];

  Array.prototype.push = origPush;
  String.prototype.slice = origSlice;
  Map.prototype.get = origMapGet;
  Set.prototype.has = origSetHas;
  RegExp.prototype.test = origReTest;

  const restored = [a.push(3), 'hello'.slice(1, 3), m.get('k'), s.has('k'), re.test('abc')];
  log('pin-mutate', [mutated, restored]);
})();

console.log(out.join('\n'));
