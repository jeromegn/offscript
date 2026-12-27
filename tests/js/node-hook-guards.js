// Tests:
// 1. Epoch-validated built-in protectors (Array iteration, Array species,
//    Promise, TypedArray species) see every mutation immediately.
// 2. When running under Node compat (`run --node`), Node hook guards
//    (node_guard/node_intact, HTTP open/end plans) and slot-indexed
//    AsyncLocalStorage (dense < 64, sparse >= 64, undefined vs defaultValue,
//    disable/reenable, snapshot, withScope) are exercised exhaustively.
const guard = typeof __es === 'object' && __es && __es.node_guard;
const intact = guard && __es.node_intact;
const builtin = typeof process === 'object' && process && process.getBuiltinModule;

function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}

// ---- Part 1: Built-in protectors (runs in plain JS AND --node) ----
function testBuiltinProtectors() {
  // Warm Array iteration, Array species, TypedArray species, and Promise protectors.
  for (let i = 0; i < 20; i++) {
    const a = [1, 2, 3];
    let sum = 0;
    for (const x of a) sum += x;
    check(sum, 6, 'for-of warm');
    check(a.map((x) => x * 2).join(','), '2,4,6', 'array species warm');
    const u = new Uint8Array([1, 2, 3]);
    check(u.slice(1).length, 2, 'typedarray species warm');
  }

  // Mutating Array.prototype[Symbol.iterator] must immediately take effect.
  const origIter = Array.prototype[Symbol.iterator];
  try {
    Array.prototype[Symbol.iterator] = function* () { yield 10; yield 20; };
    const out = [];
    for (const x of [1, 2, 3]) out.push(x);
    check(out.join(','), '10,20', 'Array.prototype[@@iterator] mutated');
  } finally {
    Array.prototype[Symbol.iterator] = origIter;
  }

  // Mutating Array.prototype.constructor must immediately take effect on species.
  const origCtor = Array.prototype.constructor;
  try {
    function CustomArr(n) { const a = []; a.custom = true; return a; }
    Array.prototype.constructor = { [Symbol.species]: CustomArr };
    const mapped = [1, 2].map((x) => x + 1);
    check(mapped.custom, true, 'Array.prototype.constructor mutated');
  } finally {
    Array.prototype.constructor = origCtor;
  }

  // Mutating TypedArray[Symbol.species] must immediately take effect.
  const TypedArray = Object.getPrototypeOf(Uint8Array);
  const origTaSpecies = Object.getOwnPropertyDescriptor(TypedArray, Symbol.species);
  try {
    let seen = 0;
    Object.defineProperty(TypedArray, Symbol.species, {
      get() { seen++; return Uint16Array; },
      configurable: true,
    });
    const sliced = new Uint8Array([1, 2, 3]).slice(1);
    check(seen > 0, true, 'TypedArray[@@species] getter called');
    check(sliced instanceof Uint16Array, true, 'TypedArray[@@species] mutated');
  } finally {
    Object.defineProperty(TypedArray, Symbol.species, origTaSpecies);
  }

  // Mutating ArrayIteratorPrototype.next must immediately take effect.
  const arrayIterProto = Object.getPrototypeOf([][Symbol.iterator]());
  const origNext = arrayIterProto.next;
  try {
    let calls = 0;
    arrayIterProto.next = function () {
      calls++;
      return origNext.call(this);
    };
    let total = 0;
    for (const x of [4, 5]) total += x;
    check(total, 9, 'ArrayIteratorPrototype.next mutated sum');
    check(calls, 3, 'ArrayIteratorPrototype.next mutated calls');
  } finally {
    arrayIterProto.next = origNext;
  }

  // Mutating Promise.prototype.then must immediately take effect.
  const origThen = Promise.prototype.then;
  try {
    let thenCalls = 0;
    Promise.prototype.then = function (...args) {
      thenCalls++;
      return origThen.apply(this, args);
    };
    const p = Promise.resolve(1).then((x) => x + 1);
    check(thenCalls >= 1, true, 'Promise.prototype.then mutated');
    check(typeof p.then, 'function', 'Promise.prototype.then returned promise');
  } finally {
    Promise.prototype.then = origThen;
  }
}

testBuiltinProtectors();

// ---- Part 2: Node hook guards + ALS slots (runs under `run --node`) ----
const f = () => 'f', g = () => 'g';
const sym = Symbol('sym'), other = Symbol('other');

function warm(tokens, label) {
  for (let i = 0; i < 40; i++) for (const token of tokens) check(intact(token), true, label + ' while stable');
}

function describe(object) {
  const inherited = [];
  for (const key in object) inherited.push(key);
  return Reflect.ownKeys(object).map((key) => {
    const d = Object.getOwnPropertyDescriptor(object, key);
    const kind = 'value' in d ? 'w' + d.writable : typeof d.get + typeof d.set;
    return [String(key), kind, d.enumerable, d.configurable, object.propertyIsEnumerable(key), Object.hasOwn(object, key)].join();
  }).join('|') + '/' + Object.keys(object).join() + '/' + inherited.join() + '/' +
    [Object.isExtensible(object), Object.isSealed(object), Object.isFrozen(object)].join();
}

const compact = () => ({ a: f, m: f, z: f });
const dictionary = () => {
  const object = {};
  for (let i = 0; i < 100; i++) object['k' + i] = f;
  object.a = object.m = object.z = f;
  delete object.k50;
  return object;
};
const symbols = () => ({ a: f, m: f, z: f, [sym]: f });
const accessors = () => ({ a: f, get m() { return 1; }, set m(value) {}, z: f });
const callable = () => { function h() {} h.a = h.m = h.z = f; return h; };
const method = () => class { static a() {} static m() {} a() {} m() {} }.prototype;
const all = { compact, dictionary, symbols, accessors, callable };

const stores = {
  named: (o, v) => { o.m = v; },
  first: (o, v) => { o.a = v; },
  computed: (o, v) => { const key = ['m', 'a'][0]; o[key] = v; },
  dynamic: (o, v) => { o[String.fromCharCode(109)] = v; },
  reflect: (o, v) => { Reflect.set(o, 'm', v); },
  receiver: (o, v) => { Reflect.set({}, 'm', v, o); },
  assign: (o, v) => { Object.assign(o, { m: v }); },
  strict: (o, v) => { 'use strict'; o.m = v; },
  define: (o, v) => { Object.defineProperty(o, 'm', { value: v }); },
  full: (o, v) => { Object.defineProperty(o, 'm', { value: v, writable: true, enumerable: true, configurable: true }); },
  destructured: (o, v) => { ({ v: o.m } = { v }); },
  logical: (o, v) => { o.m &&= v; },
};

function testHookGuards() {
  for (const kind of ['compact', 'dictionary', 'symbols', 'callable']) {
    for (const name of Object.keys(stores)) {
      const store = stores[name], label = kind + ' ' + name;
      for (let i = 0; i < 20; i++) store(all[kind](), g);
      const object = all[kind](), twin = all[kind]();
      const tokens = [guard([object]), guard([twin, object])];
      warm(tokens, label);
      store(object, g);
      for (const token of tokens) check(intact(token), false, label + ' changed');
      check((name === 'first' ? object.a : object.m), g, label + ' value');
      store(object, f);
      const plain = all[kind]();
      store(plain, g);
      check(plain.m === g || plain.a === g, true, label + ' ordinary object');
      const again = guard([object]);
      warm([again], label + ' again');
      store(object, g);
      check(intact(again), false, label + ' changed again');
    }
  }

  for (const kind of Object.keys(all)) {
    const object = all[kind](), token = guard([object]);
    warm([token], kind);
    object.z = g;
    check(intact(token), false, kind + ' overwritten');
    object.z = f;
    warm([token], kind + ' restored');
    object.z = g;
    check(intact(token), false, kind + ' overwritten twice');
  }

  const changes = {
    add: (o) => { o.extra = 1; },
    remove: (o) => { delete o.m; },
    removeLast: (o) => { delete o.z; },
    readonly: (o) => { Object.defineProperty(o, 'a', { writable: false }); },
    hidden: (o) => { Object.defineProperty(o, 'a', { enumerable: false }); },
    getter: (o) => { Object.defineProperty(o, 'a', { get: g }); },
    seal: Object.seal,
    freeze: Object.freeze,
    prototype: (o) => { Object.setPrototypeOf(o, { __proto__: Object.getPrototypeOf(o) }); },
    addSymbol: (o) => { o[other] = 1; },
    defineSymbol: (o) => { Object.defineProperty(o, other, { value: 1 }); },
  };
  for (const kind of Object.keys(all)) {
    for (const name of Object.keys(changes)) {
      const object = all[kind](), token = guard([object]);
      const before = describe(object);
      warm([token], kind + ' ' + name);
      check(describe(object), before, kind + ' ' + name + ' looks the same');
      check(intact(token), true, kind + ' ' + name + ' after reflection');
      changes[name](object);
      check(intact(token), false, kind + ' ' + name);
      const plain = all[kind]();
      changes[name](plain);
      check(describe(object), describe(plain), kind + ' ' + name + ' result');
    }
  }

  const symbolChanges = {
    write: (o) => { o[sym] = g; },
    define: (o) => { Object.defineProperty(o, sym, { value: g }); },
    attributes: (o) => { Object.defineProperty(o, sym, { enumerable: false }); },
    remove: (o) => { delete o[sym]; },
    reflect: (o) => { Reflect.set(o, sym, g); },
  };
  for (const name of Object.keys(symbolChanges)) {
    const object = symbols(), token = guard([object]);
    warm([token], 'symbol ' + name);
    symbolChanges[name](object);
    check(intact(token), false, 'symbol ' + name);
  }

  // Symbol bitwise flag update (src/symbol_flags.rs) on a pinned numeric symbol.
  const flagSym = Symbol('flagSym');
  const flagObj = { [flagSym]: 1 };
  const flagToken = guard([flagObj]);
  warm([flagToken], 'symbol flag');
  flagObj[flagSym] |= 2;
  check(flagObj[flagSym], 3, 'symbol flag value');
  check(intact(flagToken), false, 'symbol flag |= invalidated');

  const pairs = {
    get: (o) => { Object.defineProperty(o, 'm', { get: g }); },
    set: (o) => { Object.defineProperty(o, 'm', { set: g }); },
    legacyGet: (o) => { o.__defineGetter__('m', g); },
    legacySet: (o) => { o.__defineSetter__('m', g); },
    data: (o) => { Object.defineProperty(o, 'm', { value: g }); },
  };
  for (const name of Object.keys(pairs)) {
    const object = accessors(), token = guard([object]);
    warm([token], 'accessor ' + name);
    object.m = 5;
    check(intact(token), true, 'a setter call changes nothing');
    pairs[name](object);
    check(intact(token), false, 'accessor ' + name);
  }

  const klass = method(), classToken = guard([klass, klass.constructor]);
  warm([classToken], 'class');
  klass.constructor.m = g;
  check(intact(classToken), false, 'static method');
  const proto = method(), protoToken = guard([proto]);
  warm([protoToken], 'class prototype');
  proto.m = g;
  check(intact(protoToken), false, 'method');
  for (const change of [
    (h) => { h.prototype = {}; },
    (h) => { Object.defineProperty(h, 'name', { value: 'renamed' }); },
    (h) => { Object.setPrototypeOf(h, null); },
  ]) {
    const h = callable(), token = guard([h]);
    warm([token], 'function');
    change(h);
    check(intact(token), false, 'function ' + change);
  }

  // Empty object (now pinnable too!) must still see add/symbol/proto/freeze.
  for (const mut of [
    (o) => { o.a = 1; },
    (o) => { o[other] = 1; },
    (o) => { Object.setPrototypeOf(o, null); },
  ]) {
    const empty = {}, emptyToken = guard([empty, compact()]);
    warm([emptyToken], 'empty');
    mut(empty);
    check(intact(emptyToken), false, 'empty object mutated');
  }

  const regexp = /x/g, regexpToken = guard([regexp]);
  warm([regexpToken], 'RegExp');
  regexp.lastIndex = 1;
  check(intact(regexpToken), false, 'RegExp lastIndex');
  const realm = guard([globalThis]);
  warm([realm], 'global object');
  globalThis.hookGuardGlobal = 1;
  check(intact(realm), false, 'global object');
  delete globalThis.hookGuardGlobal;

  const intrinsics = guard([Object.prototype, Function.prototype, String.prototype]);
  warm([intrinsics], 'intrinsics');
  const trim = String.prototype.trim;
  String.prototype.trim = g;
  const changed = intact(intrinsics);
  const called = ' x '.trim();
  String.prototype.trim = trim;
  check(changed, false, 'String.prototype.trim');
  check(called, 'g', 'replaced method');
  check(' x '.trim(), 'x', 'restored method');
}

function testAlsSlots() {
  const { AsyncLocalStorage } = builtin('node:async_hooks');
  // Explicit undefined vs defaultValue, disable, re-enable, exit, withScope.
  const def = new AsyncLocalStorage({ defaultValue: 'DEF' });
  check(def.getStore(), 'DEF', 'default outside');
  def.run(undefined, () => {
    check(def.getStore(), undefined, 'explicit undefined overrides default');
    def.run('val', () => {
      check(def.getStore(), 'val', 'nested val');
      def.exit(() => {
        check(def.getStore(), undefined, 'exit overrides default');
      });
      check(def.getStore(), 'val', 'restored after exit');
    });
    check(def.getStore(), undefined, 'restored to explicit undefined');
  });
  check(def.getStore(), 'DEF', 'restored to default');

  def.disable();
  check(def.getStore(), undefined, 'disabled returns undefined even with defaultValue');
  def.run('back', () => check(def.getStore(), 'back', 'run re-enables'));
  check(def.getStore(), 'DEF', 'default back after re-enable');

  // withScope
  const sc = new AsyncLocalStorage({ defaultValue: 'D' });
  const s1 = sc.withScope('S1');
  check(sc.getStore(), 'S1', 'withScope 1');
  const s2 = sc.withScope(undefined);
  check(sc.getStore(), undefined, 'withScope undefined');
  s2.dispose();
  check(sc.getStore(), 'S1', 'withScope dispose 2');
  s1.dispose();
  check(sc.getStore(), 'D', 'withScope dispose 1');

  // Sparse overflow (> 64 instances) interleaved with dense (< 64).
  const dense = new AsyncLocalStorage();
  const many = [];
  for (let i = 0; i < 80; i++) many.push(new AsyncLocalStorage({ defaultValue: 'd' + i }));
  const sparse1 = many[70];
  const sparse2 = many[75];
  dense.run('D0', () => {
    sparse1.run('SP1', () => {
      check(dense.getStore(), 'D0', 'dense alongside sparse');
      check(sparse1.getStore(), 'SP1', 'sparse1');
      check(sparse2.getStore(), 'd75', 'sparse2 default');
      sparse2.run(undefined, () => {
        check(sparse2.getStore(), undefined, 'sparse2 explicit undefined');
        sparse1.run('SP1-inner', () => {
          check(sparse1.getStore(), 'SP1-inner', 'sparse1 overwrite');
          check(sparse2.getStore(), undefined, 'sparse2 intact');
          check(dense.getStore(), 'D0', 'dense intact');
        });
        check(sparse1.getStore(), 'SP1', 'sparse1 restored');
      });
      check(sparse2.getStore(), 'd75', 'sparse2 restored');
      const snap = AsyncLocalStorage.snapshot();
      sparse1.disable();
      check(sparse1.getStore(), undefined, 'sparse1 disabled');
      sparse1.run('after', () => {
        check(snap(() => [dense.getStore(), sparse1.getStore()]).join(','), 'D0,SP1', 'snapshot keeps sparse');
      });
    });
    check(sparse1.getStore(), 'd70', 'sparse1 exited');
    check(dense.getStore(), 'D0', 'dense still active');
  });
  check(dense.getStore(), undefined, 'all exited');
}

async function testWarmHttpInvalidation() {
  const http = builtin('node:http');
  const EventEmitter = builtin('node:events');
  const server = http.createServer((req, res) => { res.write('a'); res.end('b'); });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const origInit = EventEmitter.init;
  const origWriteHead = http.ServerResponse.prototype.writeHead;
  try {
    const url = 'http://127.0.0.1:' + server.address().port + '/';
    const load = async () => {
      for (let i = 0; i < 15; i++) check(await (await fetch(url)).text(), 'ab', 'response');
    };
    await load();
    // 1. Mutate EventEmitter.init in place.
    let seen = 0;
    EventEmitter.init = function (options) {
      if (this instanceof http.ServerResponse) seen++;
      return origInit.call(this, options);
    };
    await load();
    EventEmitter.init = origInit;
    check(seen, 15, 'replaced EventEmitter.init');
    await load();
    // 2. Mutate ServerResponse.prototype.writeHead in place (exercises open/end plans).
    let wh = 0;
    http.ServerResponse.prototype.writeHead = function (...args) {
      wh++;
      return origWriteHead.apply(this, args);
    };
    await load();
    http.ServerResponse.prototype.writeHead = origWriteHead;
    check(wh, 15, 'replaced ServerResponse.prototype.writeHead');
    await load();

    // 3. Mutate Date.prototype.toUTCString via Object.defineProperty.
    const origUtc = Object.getOwnPropertyDescriptor(Date.prototype, 'toUTCString');
    let utcSeen = 0;
    try {
      Object.defineProperty(Date.prototype, 'toUTCString', {
        value() { utcSeen++; return origUtc.value.call(this); },
        writable: true, enumerable: false, configurable: true,
      });
      await load();
      check(utcSeen > 0, true, 'Date.prototype.toUTCString observed');
    } finally {
      Object.defineProperty(Date.prototype, 'toUTCString', origUtc);
    }
    await load();

    // 4. Mutate Object.create in place (exercises FSNodeOpenPlan pinned global/Object).
    const origCreate = Object.create;
    let createSeen = 0;
    try {
      Object.create = function (...args) { createSeen++; return origCreate.apply(this, args); };
      await load();
      check(createSeen > 0, true, 'Object.create observed');
    } finally {
      Object.create = origCreate;
    }
    await load();

    // 5. Mutate Object.prototype and IncomingMessage.prototype via add/delete/defineProperty.
    Object.prototype.__hookGuardProbe = 1;
    try {
      await load();
    } finally {
      delete Object.prototype.__hookGuardProbe;
    }
    const origReqProto = Object.getPrototypeOf(http.IncomingMessage.prototype);
    const wrappedProto = Object.create(origReqProto);
    try {
      Object.setPrototypeOf(http.IncomingMessage.prototype, wrappedProto);
      await load();
    } finally {
      Object.setPrototypeOf(http.IncomingMessage.prototype, origReqProto);
    }
    await load();
  } finally {
    EventEmitter.init = origInit;
    http.ServerResponse.prototype.writeHead = origWriteHead;
    server.close();
  }
}

if (guard && builtin) {
  testHookGuards();
  testAlsSlots();
  testWarmHttpInvalidation().then(
    () => console.log('hook guards ok'),
    (error) => { console.log(String(error)); process.exitCode = 1; },
  );
} else {
  console.log('hook guards ok');
}
