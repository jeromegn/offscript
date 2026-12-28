// Wave 4 Track C regression tests:
// 1. fs_symbol_store (own/missing/non-writable/accessor/frozen/proxy/pinned)
// 2. fs_call_getter (CJS interop, this binding, sloppy primitive boxing,
//    intrinsic getters + wrong-receiver throws, stack-depth RangeError, Error.stack)
// 3. fs_text_scan_pair (StaticString SIMD, flat/sliced/rope StringBytes,
//    wide StringChars, boundary & rare-byte anchor cases)
// 4. HTTP / Fetch Headers & Response header name/value validation
// 5. fs_equal_literal / fs_literal_rest (0..32 chars, slices, ropes, wide strings)

function eq(actual, expected, label) {
  if (!Object.is(actual, expected)) {
    throw new Error(label + ': expected ' + String(expected) + ', got ' + String(actual));
  }
}

function errName(fn) {
  try {
    fn();
    return 'none';
  } catch (e) {
    return e && e.name ? e.name : String(e);
  }
}

// ---------------------------------------------------------------------------
// 1. Symbol store semantics
// ---------------------------------------------------------------------------
const kPad = Symbol('pad');
const kMeta = Symbol('meta');
const kExtra = Symbol('extra');

function storeStrict(o, v) {
  'use strict';
  return (o[kMeta] = v);
}
function storeSloppy(o, v) {
  return (o[kMeta] = v);
}

(function testSymbolStore() {
  // Own writable overwrite (at index > 0 in sym_entries) and first-time insert.
  const o = { [kPad]: 'p', [kMeta]: 1 };
  for (let i = 0; i < 40; i++) {
    eq(storeStrict(o, i), i, 'strict overwrite ret');
    eq(o[kMeta], i, 'strict overwrite val');
    eq(storeSloppy(o, i + 100), i + 100, 'sloppy overwrite ret');
    eq(o[kMeta], i + 100, 'sloppy overwrite val');
  }
  eq(o[kPad], 'p', 'sibling symbol untouched');

  const fresh = {};
  eq(storeStrict(fresh, 'init'), 'init', 'first-time write ret');
  eq(fresh[kMeta], 'init', 'first-time write val');
  eq(Object.getOwnPropertySymbols(fresh)[0], kMeta, 'first-time symbol key');

  // Non-writable own symbol: strict throws TypeError, sloppy silently ignores.
  const nw = {};
  Object.defineProperty(nw, kMeta, { value: 42, writable: false, configurable: true });
  eq(errName(() => storeStrict(nw, 99)), 'TypeError', 'non-writable strict');
  eq(nw[kMeta], 42, 'non-writable strict unchanged');
  eq(storeSloppy(nw, 99), 99, 'non-writable sloppy returns rhs');
  eq(nw[kMeta], 42, 'non-writable sloppy unchanged');

  // Frozen object with symbol.
  const frozen = Object.freeze({ [kPad]: 1, [kMeta]: 7 });
  eq(errName(() => storeStrict(frozen, 8)), 'TypeError', 'frozen strict');
  eq(storeSloppy(frozen, 8), 8, 'frozen sloppy ret');
  eq(frozen[kMeta], 7, 'frozen unchanged');

  // Sealed object with writable symbol succeeds.
  const sealed = Object.seal({ [kPad]: 1, [kMeta]: 7 });
  eq(storeStrict(sealed, 12), 12, 'sealed writable');
  eq(sealed[kMeta], 12, 'sealed updated');

  // Own accessor & prototype accessor.
  const log = [];
  const ownAcc = {
    tag: 'own',
    get [kMeta]() { return this._v; },
    set [kMeta](v) { log.push(this.tag + ':' + v); this._v = v * 2; },
  };
  eq(storeStrict(ownAcc, 5), 5, 'own setter ret');
  eq(ownAcc[kMeta], 10, 'own setter val');

  const proto = {};
  Object.defineProperty(proto, kMeta, {
    get() { return this._p; },
    set(v) { log.push('proto:' + this.tag + ':' + v); this._p = v + 1; },
  });
  const child = Object.create(proto);
  child.tag = 'child';
  eq(storeStrict(child, 20), 20, 'proto setter ret');
  eq(child[kMeta], 21, 'proto setter val');
  eq(log.join(','), 'own:5,proto:child:20', 'setter log');

  // Proxy set trap (true and false).
  const proxyLog = [];
  const pTrue = new Proxy({ [kMeta]: 1 }, {
    set(t, k, v, r) { proxyLog.push(String(k) + '=' + v); return Reflect.set(t, k, v, r); },
  });
  eq(storeStrict(pTrue, 33), 33, 'proxy true ret');
  eq(pTrue[kMeta], 33, 'proxy true val');
  eq(proxyLog.join(','), 'Symbol(meta)=33', 'proxy trap called');

  const pFalse = new Proxy({}, { set() { return false; } });
  eq(errName(() => storeStrict(pFalse, 1)), 'TypeError', 'proxy false strict');
  eq(storeSloppy(pFalse, 1), 1, 'proxy false sloppy');

  // Evaluation order: receiver evaluated before rhs.
  const order = [];
  const tgt = { [kMeta]: 0 };
  const ret = ((order.push('lhs'), tgt)[kMeta] = (order.push('rhs'), 'ok'));
  eq(ret, 'ok', 'eval order ret');
  eq(order.join(','), 'lhs,rhs', 'eval order');

  // PROPERTY_PINNED built-in symbol mutation mid-loop invalidates fast guards.
  const origArrayIter = Array.prototype[Symbol.iterator];
  const origRegExpReplace = RegExp.prototype[Symbol.replace];
  try {
    let spreadSum = 0;
    for (let i = 0; i < 6; i++) {
      if (i === 3) {
        Array.prototype[Symbol.iterator] = function* () { yield 10; yield 20; };
      }
      const arr = [...[1, 2]];
      spreadSum += arr[0] + arr[1];
    }
    // 3 * (1+2) + 3 * (10+20) = 9 + 90 = 99
    eq(spreadSum, 99, 'Array.prototype[Symbol.iterator] pin invalidation');

    let repOut = [];
    for (let i = 0; i < 6; i++) {
      if (i === 3) {
        RegExp.prototype[Symbol.replace] = function (s) { return 'HOOK:' + s; };
      }
      repOut.push('ab'.replace(/a/, 'x'));
    }
    eq(repOut.join(','), 'xb,xb,xb,HOOK:ab,HOOK:ab,HOOK:ab', 'RegExp.prototype[Symbol.replace] pin invalidation');
  } finally {
    Array.prototype[Symbol.iterator] = origArrayIter;
    RegExp.prototype[Symbol.replace] = origRegExpReplace;
  }

  // Compound & logical assignment on symbol key.
  const c = { [kExtra]: 10 };
  c[kExtra] += 5;
  eq(c[kExtra], 15, 'symbol +=');
  c[kExtra] ??= 99;
  eq(c[kExtra], 15, 'symbol ??= keep');
  c[kExtra] = undefined;
  c[kExtra] ??= 77;
  eq(c[kExtra], 77, 'symbol ??= assign');
})();

// ---------------------------------------------------------------------------
// 2. fs_call_getter
// ---------------------------------------------------------------------------
(function testCallGetter() {
  // Babel/SWC/Webpack CJS-ESM interop getter (`() => _mod.default`) and captured binding getter.
  let live = 10;
  const mod = { default: 'alpha' };
  const exportsObj = {};
  Object.defineProperty(exportsObj, 'default', { enumerable: true, get: function () { return mod.default; } });
  Object.defineProperty(exportsObj, 'live', { enumerable: true, get: function () { return live; } });

  for (let i = 0; i < 50; i++) {
    mod.default = 'v' + i;
    live = i * 3;
    eq(exportsObj.default, 'v' + i, 'interop getter');
    eq(exportsObj.live, i * 3, 'captured binding getter');
  }

  // Getter reading `this` on object and prototype.
  const proto = { get doubled() { return this.n * 2; } };
  const inst = Object.create(proto);
  inst.n = 21;
  eq(inst.doubled, 42, 'proto getter this');

  // Sloppy vs strict getter on primitive receiver (boxing check).
  Object.defineProperty(Number.prototype, '__w4Sloppy', {
    get: function () { return typeof this + ':' + (this instanceof Number) + ':' + this.valueOf(); },
    configurable: true,
  });
  Object.defineProperty(Number.prototype, '__w4Strict', {
    get: function () { 'use strict'; return typeof this + ':' + this; },
    configurable: true,
  });
  try {
    eq((7).__w4Sloppy, 'object:true:7', 'sloppy primitive getter boxing');
    eq((7).__w4Strict, 'number:7', 'strict primitive getter unboxed');
  } finally {
    delete Number.prototype.__w4Sloppy;
    delete Number.prototype.__w4Strict;
  }

  // Intrinsic getters & wrong-receiver TypeErrors.
  const m = new Map([['a', 1], ['b', 2]]);
  const s = new Set([10, 20, 30]);
  const u = new Uint8Array(5);
  const sym = Symbol('desc');
  eq(m.size, 2, 'Map.size');
  eq(s.size, 3, 'Set.size');
  eq(u.length, 5, 'Uint8Array.length');
  eq(sym.description, 'desc', 'Symbol.description');

  const mapSizeGet = Object.getOwnPropertyDescriptor(Map.prototype, 'size').get;
  const setSizeGet = Object.getOwnPropertyDescriptor(Set.prototype, 'size').get;
  const badObj = {};
  Object.defineProperty(badObj, 'ms', { get: mapSizeGet });
  Object.defineProperty(badObj, 'ss', { get: setSizeGet });
  Object.defineProperty(s, 'ms', { get: mapSizeGet, configurable: true });
  Object.defineProperty(m, 'ss', { get: setSizeGet, configurable: true });
  eq(errName(() => badObj.ms), 'TypeError', 'Map.size on plain object');
  eq(errName(() => badObj.ss), 'TypeError', 'Set.size on plain object');
  eq(errName(() => s.ms), 'TypeError', 'Map.size on Set');
  eq(errName(() => m.ss), 'TypeError', 'Set.size on Map');
  delete s.ms;
  delete m.ss;

  // Infinite getter recursion must throw RangeError.
  const rec = { get x() { return this.x; } };
  eq(errName(() => rec.x), 'RangeError', 'recursive getter RangeError');

  // Throwing getter preserves Error.stack with getter name.
  const boom = {
    get explodeHere() {
      throw new Error('boom');
    },
  };
  let stackOk = false;
  try {
    void boom.explodeHere;
  } catch (e) {
    stackOk = typeof e.stack === 'string' && e.stack.indexOf('explodeHere') !== -1;
  }
  eq(stackOk, true, 'throwing getter Error.stack');
})();

// ---------------------------------------------------------------------------
// 3. fs_text_scan_pair
// ---------------------------------------------------------------------------
(function testTextScanPair() {
  // StaticString lengths: < 8, 8, 9, long > 64, matches at 0, middle, length - 2, miss, fromIndex.
  eq('ab'.indexOf('ab'), 0, 'static len 2 match');
  eq('abcdefg'.indexOf('fg'), 5, 'static len 7 end');
  eq('abcdefgh'.indexOf('gh'), 6, 'static len 8 end');
  eq('abcdefghi'.indexOf('hi'), 7, 'static len 9 SIMD end');
  eq('abcdefghi'.indexOf('ab'), 0, 'static len 9 SIMD start');
  eq('abcdefghi'.indexOf('de'), 3, 'static len 9 SIMD mid');
  eq('abcdefghi'.indexOf('ij'), -1, 'static len 9 SIMD miss');
  const longStatic = '0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ__://end<!--comment-->\r\n"k":"v"/api/v1';
  eq(longStatic.indexOf('01'), 0, 'long static start');
  eq(longStatic.indexOf('://'), 64, 'long static ://');
  eq(longStatic.indexOf('<!--'), 70, 'long static <!--');
  eq(longStatic.indexOf('\r\n'), 84, 'long static crlf');
  eq(longStatic.indexOf('":"'), 88, 'long static ":"');
  eq(longStatic.indexOf('/api'), 93, 'long static /api');
  eq(longStatic.indexOf('v1'), longStatic.length - 2, 'long static end');
  eq(longStatic.indexOf('v1', longStatic.length - 1), -1, 'long static past end');
  eq(longStatic.indexOf('://', 65), -1, 'long static after match');
  eq(longStatic.indexOf('ZZ'), -1, 'long static miss');

  // Flat StringBytes (dynamic, with frequent-first rare-second needles).
  const dyn = ' '.repeat(40) + '<' + 'a'.repeat(30) + '<!--hi-->' + '"'.repeat(30) + '":"' + '/'.repeat(30) + '/v2' + '\r\n';
  eq(dyn.indexOf('<!--'), 71, 'dyn <!--');
  eq(dyn.indexOf('":"'), 110, 'dyn ":"');
  eq(dyn.indexOf('/v2'), 143, 'dyn /v2');
  eq(dyn.indexOf('\r\n'), dyn.length - 2, 'dyn crlf at end');
  eq(dyn.indexOf('//'), 113, 'dyn //');
  eq(dyn.indexOf('!@'), -1, 'dyn miss');

  // Pathological haystack full of rare second byte.
  const bangs = '!'.repeat(120) + '<!' + '!'.repeat(20);
  eq(bangs.indexOf('<!'), 120, 'pathological second-byte needle');
  eq('!'.repeat(120).indexOf('<!'), -1, 'pathological second-byte miss');

  // Sliced StringBytes: decoy matches just before slice start and straddling slice end!
  const backing = '<!' + 'x'.repeat(35) + '<!' + 'y'.repeat(35) + '<!';
  // backing[0..2] = '<!', backing[37..39] = '<!', backing[74..76] = '<!'
  const s1 = backing.slice(1, 75); // starts at '!' (index 1), ends at '<' (index 74)
  eq(s1.indexOf('<!'), 36, 'slice skips leading decoy and finds middle');
  eq(s1.indexOf('<!', 37), -1, 'slice must NOT match straddling end decoy');
  const s2 = backing.slice(1, 38); // ends right at '<' of middle '<!'
  eq(s2.indexOf('<!'), -1, 'slice straddling end must not match');
  const s3 = backing.slice(37, 39); // exact 2-char slice '<!'
  eq(s3.indexOf('<!'), 0, 'exact 2-char slice match');
  const s4 = backing.slice(0, 76);
  eq(s4.indexOf('<!', 38), 74, 'slice match at length - 2');

  // Rope String (multi-part concat).
  let rope = '';
  for (let i = 0; i < 20; i++) rope += 'aaaa/bbbb/';
  rope += '<!--ok-->';
  eq(rope.indexOf('<!--'), 200, 'rope <!--');
  eq(rope.indexOf('-->'), 206, 'rope -->');
  eq(rope.indexOf('nope'), -1, 'rope miss');

  // Wide UTF-16 StringChars.
  const wide = '\u0100'.repeat(25) + 'a\u0100' + 'z'.repeat(25) + '<!--' + '\u0100b';
  eq(wide.indexOf('a\u0100'), 25, 'wide a\\u0100');
  eq(wide.indexOf('<!--'), 52, 'wide ascii needle');
  eq(wide.indexOf('\u0100b'), wide.length - 2, 'wide end match');
  eq(wide.indexOf('\u0100b', wide.length - 1), -1, 'wide past end');
  eq(wide.indexOf('a\u0101'), -1, 'wide miss');
})();

// ---------------------------------------------------------------------------
// 4. HTTP / Fetch Headers & Response header validation
// ---------------------------------------------------------------------------
(function testHeadersValidation() {
  // All valid RFC 9110 tchars + uppercase folding.
  const allTchar = "!#$%&'*+-.^_`|~09AZaz";
  const h = new Headers();
  h.set(allTchar, '  \t value-1 \t ');
  eq(h.get(allTchar), 'value-1', 'all tchars + trim');
  eq(h.has(allTchar.toLowerCase()), true, 'lowercased key');

  // Leading/trailing CR/LF trimmed by Fetch Headers value normalization, interior rejected.
  h.set('X-Trim', '\r\n\t hello world \t\r\n');
  eq(h.get('x-trim'), 'hello world', 'fetch value trim');

  // Single-header plain object fast path in `new Response(..., { headers: { ... } })`.
  const r1 = new Response('ok', { headers: { 'X-Custom-Header': '  abc\tdef  ' } });
  eq(r1.headers.get('x-custom-header'), 'abc\tdef', 'response single header');

  const r2 = new Response('ok', { headers: { 'content-type': 'application/json' } });
  eq(r2.headers.get('content-type'), 'application/json', 'response fast ct');

  // Rope and wide-backed ASCII slices as header name/value.
  const ropeName = ('X-' + 'Test-') + ('Header-' + 'Name');
  const wideSliceName = ('\u0100X-Wide-Name').slice(1);
  const wideSliceVal = ('\u0100  trimmed-val  ').slice(1);
  const r3 = new Response('ok', { headers: { [ropeName]: wideSliceVal } });
  eq(r3.headers.get('x-test-header-name'), 'trimmed-val', 'rope name + wide slice value');
  const r4 = new Response('ok', { headers: { [wideSliceName]: 'ok' } });
  eq(r4.headers.get('x-wide-name'), 'ok', 'wide slice name');

  // Invalid header names must throw TypeError.
  for (const badName of ['', 'bad name', 'a:b', 'a\tb', 'a\nb', 'x-\u0080', 'x-\u0100', 'a(b)']) {
    eq(errName(() => new Headers([[badName, 'v']])), 'TypeError', 'Headers bad name ' + JSON.stringify(badName));
    eq(errName(() => new Response('x', { headers: { [badName]: 'v' } })), 'TypeError', 'Response bad name ' + JSON.stringify(badName));
  }

  // Invalid header values must throw TypeError.
  for (const badVal of ['a\0b', 'a\nb', 'a\rb', 'ok\u0100', '\u0100']) {
    eq(errName(() => new Headers([['x-a', badVal]])), 'TypeError', 'Headers bad val ' + JSON.stringify(badVal));
    eq(errName(() => new Response('x', { headers: { 'x-a': badVal } })), 'TypeError', 'Response bad val ' + JSON.stringify(badVal));
  }

  // Headers sorted comparison & append/get/delete.
  const h2 = new Headers([['Z-Key', '1'], ['A-Key', '2'], ['M-Key', '3'], ['A-Key', '4']]);
  eq(h2.get('a-key'), '2, 4', 'headers append join');
  eq(Array.from(h2.keys()).join(','), 'a-key,m-key,z-key', 'headers sorted keys');
  h2.delete('m-key');
  eq(h2.has('m-key'), false, 'headers delete');
})();

// ---------------------------------------------------------------------------
// 5. Literal string comparisons (fs_equal_literal / fs_literal_rest)
// ---------------------------------------------------------------------------
(function testLiteralComparisons() {
  function dynStr(s) {
    // Force a dynamic non-atomized StringBytes (concat + slice).
    return ('_' + s + '_').slice(1, s.length + 1);
  }
  function ropeStr(s) {
    if (s.length < 2) return dynStr(s);
    const mid = s.length >> 1;
    return dynStr(s.slice(0, mid)) + dynStr(s.slice(mid));
  }
  function wideAsciiStr(s) {
    return ('\u0100' + s).slice(1);
  }

  function matchTag(v) {
    if (v === '') return 'empty';
    if (v === 'a') return '1a';
    if (v === 'id') return '2id';
    if (v === 'div') return '3div';
    if (v === 'img') return '3img';
    if (v === 'span') return '4span';
    if (v === 'content-type') return '12ct';
    if (v === '0123456789abcdef0123456789abcdef') return '32hex';
    if (v === '\u0100\u0101') return '2wide';
    return 'none';
  }

  const cases = [
    ['', 'empty'],
    ['a', '1a'],
    ['b', 'none'],
    ['id', '2id'],
    ['in', 'none'],
    ['xd', 'none'],
    ['div', '3div'],
    ['dir', 'none'],
    ['dxv', 'none'],
    ['xiv', 'none'],
    ['img', '3img'],
    ['span', '4span'],
    ['spax', 'none'],
    ['spxn', 'none'],
    ['xpan', 'none'],
    ['content-type', '12ct'],
    ['content-typx', 'none'],
    ['contentXtype', 'none'],
    ['0123456789abcdef0123456789abcdef', '32hex'],
    ['0123456789abcdef0123456789abcdeX', 'none'],
    ['0123456789abcdeX0123456789abcdef', 'none'],
  ];

  for (const [input, expected] of cases) {
    eq(matchTag(input), expected, 'static ' + input);
    eq(matchTag(dynStr(input)), expected, 'dyn ' + input);
    eq(matchTag(ropeStr(input)), expected, 'rope ' + input);
    eq(matchTag(wideAsciiStr(input)), expected, 'wideAscii ' + input);
  }
  eq(matchTag('\u0100' + '\u0101'), '2wide', 'wide match');
  eq(matchTag('\u0100' + '\u0102'), 'none', 'wide mismatch');
  for (const nonStr of [null, undefined, 0, 123, true, {}, [], Symbol('div')]) {
    eq(matchTag(nonStr), 'none', 'non-string ' + String(nonStr));
  }
})();

console.log('wave4-runtime-hotspots ok');
