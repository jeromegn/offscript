'use strict';

function eq(actual, expected, label) {
  if (actual !== expected) {
    throw new Error(label + ': expected ' + JSON.stringify(expected) + ', got ' + JSON.stringify(actual));
  }
}

function assertThrowsTypeError(fn, label, code) {
  let threw = false;
  try {
    fn();
  } catch (e) {
    threw = true;
    if (!(e instanceof TypeError)) {
      throw new Error(label + ': expected TypeError, got ' + e);
    }
    if (code && e.code !== code) {
      throw new Error(label + ': expected code ' + code + ', got ' + e.code);
    }
  }
  if (!threw) throw new Error(label + ': expected TypeError');
}

function dyn(prefix, suffix) {
  return prefix + '_' + suffix;
}

// ---------------------------------------------------------------------------
// 1. Passthrough Proxy: compact target, {} and { get: undefined } handlers
// ---------------------------------------------------------------------------
{
  const target = { a: 1, b: 'two', '0': 'zero', '42': 'forty-two', '': 'empty' };
  const symOwn = Symbol('own');
  const symMissing = Symbol('missing');
  target[symOwn] = 'sym-val';

  const pEmpty = new Proxy(target, {});
  const pUndef0 = new Proxy(target, { get: undefined, set: undefined });
  const pUndefLater = new Proxy(target, { has: undefined, a: 1, get: undefined });
  const pNullGet = new Proxy(target, { get: null });

  for (const [name, p] of [['{}', pEmpty], ['{get:undef}', pUndef0], ['{..,get:undef}', pUndefLater], ['{get:null}', pNullGet]]) {
    eq(p['a'], 1, name + ' static own');
    eq(p[dyn('a', '').slice(0, 1)], 1, name + ' dyn own');
    eq(p['b'], 'two', name + ' b');
    eq(p['0'], 'zero', name + ' str 0');
    eq(p[0], 'zero', name + ' num 0');
    eq(p['42'], 'forty-two', name + ' str 42');
    eq(p[''], 'empty', name + ' empty str');
    eq(p[symOwn], 'sym-val', name + ' sym own');
    eq(p[symMissing], undefined, name + ' sym missing');
    eq(p['missingStatic'], undefined, name + ' absent static');
    eq(p[dyn('NITRO', 'ABSENT_' + name)], undefined, name + ' absent dyn');
    eq(p['toString'], Object.prototype.toString, name + ' inherited toString');
  }
}

// ---------------------------------------------------------------------------
// 2. Passthrough Proxy: >64-prop dictionary target & deleted keys
// ---------------------------------------------------------------------------
{
  const dict = {};
  for (let i = 0; i < 80; i++) {
    dict[dyn('NITRO_KEY', i)] = 'v' + i;
  }
  dict['0'] = 'dict-zero';
  dict['42'] = 'dict-42';
  dict[''] = 'dict-empty';
  delete dict[dyn('NITRO_KEY', 10)];

  const p = new Proxy(dict, { get: undefined, set() { return true; } });
  for (let i = 0; i < 80; i++) {
    const k = dyn('NITRO_KEY', i);
    eq(p[k], i === 10 ? undefined : 'v' + i, 'proxy dict key ' + i);
  }
  eq(p['0'], 'dict-zero', 'proxy dict "0"');
  eq(p[0], 'dict-zero', 'proxy dict 0');
  eq(p['42'], 'dict-42', 'proxy dict "42"');
  eq(p[''], 'dict-empty', 'proxy dict ""');
  for (let i = 0; i < 20; i++) {
    eq(p[dyn('NITRO_MISSING', i)], undefined, 'proxy dict absent ' + i);
  }
  eq(p['toString'], Object.prototype.toString, 'proxy dict inherited');
}

// ---------------------------------------------------------------------------
// 3. Proxy receiver preservation: own & inherited getters (compact + dict)
// ---------------------------------------------------------------------------
{
  // Compact target with own getter + inherited getter
  const proto = {};
  Object.defineProperty(proto, 'inheritedGetter', {
    get() { return this; },
    configurable: true,
  });
  const compactTarget = Object.create(proto);
  compactTarget.plain = 7;
  Object.defineProperty(compactTarget, 'ownGetter', {
    get() { return this; },
    configurable: true,
  });
  const pCompact = new Proxy(compactTarget, { get: undefined });
  eq(pCompact['plain'], 7, 'compact plain');
  eq(pCompact['ownGetter'], pCompact, 'compact ownGetter receiver === proxy');
  eq(pCompact['inheritedGetter'], pCompact, 'compact inheritedGetter receiver === proxy');

  // Dictionary target (>64 keys) with own dynamic getter + inherited dynamic getter
  const dictProto = {};
  const dynProtoGetter = dyn('NITRO_PROTO_G', 1);
  Object.defineProperty(dictProto, dynProtoGetter, {
    get() { return this; },
    configurable: true,
  });
  const dictTarget = Object.create(dictProto);
  for (let i = 0; i < 70; i++) dictTarget[dyn('D_KEY', i)] = i;
  const dynOwnGetter = dyn('NITRO_OWN_G', 1);
  Object.defineProperty(dictTarget, dynOwnGetter, {
    get() { return this; },
    configurable: true,
  });
  const pDict = new Proxy(dictTarget, {});
  eq(pDict[dynOwnGetter], pDict, 'dict ownGetter receiver === proxy');
  eq(pDict[dynProtoGetter], pDict, 'dict inheritedGetter receiver === proxy');
  eq(pDict[dyn('NITRO_ABSENT', 99)], undefined, 'dict absent with interner proto');

  // Target whose prototype is itself a Proxy
  let protoSeenReceiver = null;
  const protoProxy = new Proxy({}, {
    get(t, k, r) {
      protoSeenReceiver = r;
      return 'from-proto-proxy:' + String(k);
    },
  });
  const innerWithProxyProto = Object.create(protoProxy);
  innerWithProxyProto.own = 'yes';
  const outerProxy = new Proxy(innerWithProxyProto, { get: undefined });
  eq(outerProxy['own'], 'yes', 'outerProxy own');
  eq(outerProxy['missingOnInner'], 'from-proto-proxy:missingOnInner', 'outerProxy delegates to protoProxy');
  eq(protoSeenReceiver, outerProxy, 'protoProxy sees outerProxy as receiver');
  protoSeenReceiver = null;
  eq(outerProxy[dyn('NITRO_PROTO_P', 5)], 'from-proto-proxy:NITRO_PROTO_P_5', 'outerProxy dyn delegates to protoProxy');
  eq(protoSeenReceiver, outerProxy, 'protoProxy dyn sees outerProxy as receiver');
}

// ---------------------------------------------------------------------------
// 4. Revoked Proxy, non-callable trap, handler accessor, inherited Object.prototype.get
// ---------------------------------------------------------------------------
{
  // Revoked Proxy throws TypeError
  const { proxy: rev, revoke } = Proxy.revocable({ a: 1 }, { get: undefined });
  eq(rev['a'], 1, 'revocable before revoke');
  eq(rev[dyn('NITRO', 'BEFORE')], undefined, 'revocable absent before revoke');
  revoke();
  assertThrowsTypeError(() => rev['a'], 'revoked static key');
  assertThrowsTypeError(() => rev[dyn('NITRO', 'AFTER')], 'revoked dyn key');
  assertThrowsTypeError(() => rev[Symbol('s')], 'revoked symbol key');

  // ToPropertyKey runs before Proxy revoked check when key is an object
  const { proxy: rev2, revoke: revoke2 } = Proxy.revocable({ a: 1 }, {});
  assertThrowsTypeError(() => rev2[{ toString() { revoke2(); return 'a'; } }], 'revoked during toString');

  // Non-callable get trap throws TypeError
  const badTrap = new Proxy({ a: 1 }, { get: 42 });
  assertThrowsTypeError(() => badTrap['a'], 'non-callable get trap');

  // Handler with getter for 'get'
  let handlerGetterCalls = 0;
  const accessorHandler = {};
  Object.defineProperty(accessorHandler, 'get', {
    get() {
      handlerGetterCalls++;
      return (t, k) => 'trapped:' + String(k);
    },
    configurable: true,
  });
  const pAcc = new Proxy({ a: 1 }, accessorHandler);
  eq(pAcc['a'], 'trapped:a', 'handler accessor get trap');
  eq(handlerGetterCalls, 1, 'handler accessor called once');

  // Handler with custom prototype providing 'get'
  const customProtoHandler = Object.create({
    get(t, k) { return 'proto-trap:' + String(k); },
  });
  const pCustomProto = new Proxy({ a: 1 }, customProtoHandler);
  eq(pCustomProto['a'], 'proto-trap:a', 'custom handler proto get trap');

  // Mutating Object.prototype.get invalidates fs_chain_lacks for {},
  // while own { get: undefined } still shadows Object.prototype.get!
  const pBlank = new Proxy({ a: 1 }, {});
  const pShadow = new Proxy({ a: 1 }, { get: undefined });
  // Warm caches first
  eq(pBlank['a'], 1, 'pBlank before Object.prototype.get');
  eq(pShadow['a'], 1, 'pShadow before Object.prototype.get');
  Object.prototype.get = function (t, k) { return 'op-trap:' + String(k); };
  try {
    eq(pBlank['a'], 'op-trap:a', 'pBlank sees Object.prototype.get');
    eq(pBlank[dyn('NITRO', 'OP')], 'op-trap:NITRO_OP', 'pBlank dyn sees Object.prototype.get');
    eq(pShadow['a'], 1, 'pShadow own undefined shadows Object.prototype.get');
    eq(pShadow[dyn('NITRO', 'OP')], undefined, 'pShadow dyn shadows Object.prototype.get');
  } finally {
    delete Object.prototype.get;
  }
  eq(pBlank['a'], 1, 'pBlank restored after delete Object.prototype.get');
}

// ---------------------------------------------------------------------------
// 5. Nested Proxy-of-Proxy & Exotic Targets wrapped in Passthrough Proxy
// ---------------------------------------------------------------------------
{
  const core = { x: 10 };
  Object.defineProperty(core, 'who', {
    get() { return this; },
    configurable: true,
  });
  const inner = new Proxy(core, {});
  const outer = new Proxy(inner, { get: undefined });
  eq(outer['x'], 10, 'nested proxy data');
  eq(outer[dyn('NITRO', 'NESTED')], undefined, 'nested proxy absent');
  eq(outer['who'], outer, 'nested proxy getter receiver === outer');

  const innerTrapped = new Proxy(core, { get(t, k, r) { return [k, r === outer2]; } });
  const outer2 = new Proxy(innerTrapped, {});
  const res = outer2['x'];
  eq(res[0], 'x', 'nested inner trap key');
  eq(res[1], true, 'nested inner trap receiver === outer2');

  // Exotic targets: Array, Function, Uint8Array, String object
  const pArr = new Proxy([10, 20], {});
  eq(pArr[0], 10, 'proxy array [0]');
  eq(pArr['1'], 20, 'proxy array ["1"]');
  eq(pArr['length'], 2, 'proxy array length');

  const fn = function myFn() { return 1; };
  fn.extra = 99;
  const pFn = new Proxy(fn, {});
  eq(pFn['extra'], 99, 'proxy fn extra');
  eq(pFn['name'], 'myFn', 'proxy fn name');

  const pU8 = new Proxy(new Uint8Array([5, 6, 7]), {});
  eq(pU8['1'], 6, 'proxy u8 ["1"]');
  eq(pU8[2], 7, 'proxy u8 [2]');

  const pStrObj = new Proxy(new String('abc'), {});
  eq(pStrObj['0'], 'a', 'proxy String obj ["0"]');
  eq(pStrObj['length'], 3, 'proxy String obj length');
}

// ---------------------------------------------------------------------------
// 6. Plain Dictionary Absent-Key Short-Circuit & Prototype Mutation Invalidation
// ---------------------------------------------------------------------------
{
  const d = {};
  for (let i = 0; i < 75; i++) d[dyn('DICT_P', i)] = i * 2;
  d['0'] = 'z0';
  d['42'] = 'z42';
  d[''] = 'zempty';
  delete d[dyn('DICT_P', 5)];

  // Present, deleted, absent, numeric, empty
  eq(d[dyn('DICT_P', 0)], 0, 'dict present 0');
  eq(d[dyn('DICT_P', 74)], 148, 'dict present 74');
  eq(d[dyn('DICT_P', 5)], undefined, 'dict deleted 5');
  eq(d['0'], 'z0', 'dict "0"');
  eq(d['42'], 'z42', 'dict "42"');
  eq(d[''], 'zempty', 'dict ""');
  for (let i = 0; i < 30; i++) {
    eq(d[dyn('NITRO_DICT_MISS', i)], undefined, 'dict absent ' + i);
  }

  // Null-prototype dictionary
  const nullDict = Object.create(null);
  for (let i = 0; i < 70; i++) nullDict[dyn('ND', i)] = i;
  eq(nullDict[dyn('ND', 33)], 33, 'nullDict present');
  eq(nullDict[dyn('NITRO_ND_MISS', 1)], undefined, 'nullDict absent');
  eq(nullDict['toString'], undefined, 'nullDict no toString');

  // Prototype dynamic property added AFTER warming absent lookups
  const baseProto = {};
  const childDict = Object.create(baseProto);
  for (let i = 0; i < 70; i++) childDict[dyn('CD', i)] = i;
  const lateKey = dyn('NITRO_LATE_PROTO', 77);
  // Warm absent-key short-circuit (fs_chain_has_no_interners === 1)
  eq(childDict[lateKey], undefined, 'childDict absent before proto mutation');
  eq(childDict[dyn('NITRO_LATE_PROTO', 77)], undefined, 'childDict absent fresh string');
  // Now add dynamic key to prototype -> must invalidate fs_chain_has_no_interners!
  baseProto[lateKey] = 'from-proto';
  eq(childDict[lateKey], 'from-proto', 'childDict sees late proto dynamic prop');
  eq(childDict[dyn('NITRO_LATE_PROTO', 77)], 'from-proto', 'childDict fresh string sees late proto prop');
  eq(childDict[dyn('NITRO_STILL_MISS', 1)], undefined, 'childDict still absent');
}

// ---------------------------------------------------------------------------
// 7. process.env (runs in Node mode and Node.js)
// ---------------------------------------------------------------------------
if (typeof process !== 'undefined' && process && process.env) {
  const K1 = dyn('WAVE7_ENV', 'A');
  const K2 = dyn('WAVE7_ENV', 'B');
  delete process.env[K1];
  delete process.env[K2];

  // Absent dynamic keys (Nitro getEnv pattern)
  for (let i = 0; i < 40; i++) {
    eq(process.env[dyn('NITRO_WAVE7_MISS', i)], undefined, 'env absent ' + i);
  }

  // Writes, reads, coercion, in, Object.keys, getOwnPropertyDescriptor
  process.env[K1] = 'hello';
  eq(process.env[K1], 'hello', 'env write/read');
  eq(process.env[dyn('WAVE7_ENV', 'A')], 'hello', 'env fresh str read');
  eq(K1 in process.env, true, 'env in present');
  eq(dyn('NITRO_WAVE7_MISS', 0) in process.env, false, 'env in absent');
  eq(Object.keys(process.env).includes(K1), true, 'env Object.keys');
  const desc = Object.getOwnPropertyDescriptor(process.env, K1);
  eq(desc.value, 'hello', 'env desc.value');
  eq(desc.writable && desc.enumerable && desc.configurable, true, 'env desc flags');

  process.env[K2] = 42;
  eq(process.env[K2], '42', 'env coerce number');
  Object.defineProperty(process.env, K2, { value: false, writable: true, enumerable: true, configurable: true });
  eq(process.env[K2], 'false', 'env defineProperty coerce');

  // __proto__ and Object.prototype property shadowing safety
  const envProto = Object.getPrototypeOf(process.env);
  process.env['__proto__'] = 'proto-val';
  eq(process.env['__proto__'], 'proto-val', 'env __proto__ own data');
  eq(Object.getPrototypeOf(process.env), envProto, 'env prototype intact');
  delete process.env['__proto__'];
  eq(process.env['__proto__'], envProto, 'env __proto__ restored');

  let protoSetterCalled = false;
  const protoKey = dyn('WAVE7_OP_SETTER', 1);
  Object.defineProperty(Object.prototype, protoKey, {
    set() { protoSetterCalled = true; },
    get() { return 'inherited'; },
    configurable: true,
  });
  try {
    process.env[protoKey] = 'own-override';
    eq(protoSetterCalled, false, 'env set does not invoke Object.prototype setter');
    eq(process.env[protoKey], 'own-override', 'env own overrides Object.prototype accessor');
    delete process.env[protoKey];
  } finally {
    delete Object.prototype[protoKey];
  }

  // Symbol errors and invalid defineProperty
  const s = Symbol('wave7');
  eq(process.env[s], undefined, 'env sym read');
  assertThrowsTypeError(() => { process.env[s] = 'x'; }, 'env sym write');
  assertThrowsTypeError(() => {
    Object.defineProperty(process.env, s, { value: 'x', writable: true, enumerable: true, configurable: true });
  }, 'env sym defineProperty');
  assertThrowsTypeError(() => {
    Object.defineProperty(process.env, K1, { get() { return 'x'; } });
  }, 'env accessor defineProperty', 'ERR_INVALID_OBJECT_DEFINE_PROPERTY');
  assertThrowsTypeError(() => {
    Object.defineProperty(process.env, K1, { value: 'x', writable: false, enumerable: true, configurable: true });
  }, 'env non-writable defineProperty', 'ERR_INVALID_OBJECT_DEFINE_PROPERTY');

  delete process.env[K1];
  delete process.env[K2];
  eq(process.env[K1], undefined, 'env deleted');
}

console.log('PASS');
