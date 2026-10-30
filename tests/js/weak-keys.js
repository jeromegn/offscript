// WeakMap and WeakSet keep their entries on the keys (docs/weak-references.md).
// Every value that can be held weakly must work as a key, whatever its kind, and
// the hidden per-key table must never be observable.
function check(value, label) { if (!value) throw new Error(label); }
function same(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual) + ' !== ' + String(expected));
}

// One key of every kind the runtime has.
function* generatorFunction() {}
async function* asyncGeneratorFunction() {}
class Derived extends Array {}
var kinds = {
  object: {},
  nullPrototype: Object.create(null),
  array: [1, 2, 3],
  derivedArray: new Derived(),
  functionDeclaration: function () {},
  arrow: () => 1,
  method: ({ m() {} }).m,
  generatorFunction: generatorFunction,
  asyncFunction: async function () {},
  asyncArrow: async () => 1,
  classConstructor: class {},
  boundFunction: function () {}.bind(null),
  builtinFunction: Math.max,
  builtinMethod: Array.prototype.push,
  proxyObject: new Proxy({}, {}),
  proxyFunction: new Proxy(function () {}, {}),
  proxyArray: new Proxy([], {}),
  revokedProxy: (function () { var r = Proxy.revocable({}, {}); r.revoke(); return r.proxy; })(),
  promise: Promise.resolve(1),
  generator: generatorFunction(),
  asyncGenerator: asyncGeneratorFunction(),
  date: new Date(0),
  regexp: /x/g,
  map: new Map(),
  set: new Set(),
  weakMap: new WeakMap(),
  weakSet: new WeakSet(),
  weakRef: new WeakRef({}),
  registry: new FinalizationRegistry(function () {}),
  numberBox: new Number(1),
  stringBox: new String('s'),
  booleanBox: new Boolean(true),
  symbolBox: Object(Symbol('boxed')),
  bigintBox: Object(1n),
  error: new TypeError('e'),
  typedArray: new Uint8Array(4),
  arrayBuffer: new ArrayBuffer(8),
  dataView: new DataView(new ArrayBuffer(8)),
  argumentsObject: (function () { return arguments; })(1, 2),
  mappedArguments: (function (a) { return arguments; })(1),
  iterator: [][Symbol.iterator](),
  mapIterator: new Map().entries(),
  globalObject: globalThis,
  math: Math,
  json: JSON,
  reflect: Reflect,
  symbol: Symbol('local'),
  describedSymbol: Symbol.iterator,
  emptySymbol: Symbol()
};
var names = Object.keys(kinds);
check(names.length > 40, 'key table built');

var map = new WeakMap(), set = new WeakSet();
names.forEach(function (name) {
  var key = kinds[name];
  same(map.has(key), false, name + ' absent before set');
  same(map.get(key), undefined, name + ' get before set');
  same(map.set(key, name), map, name + ' set returns the map');
  same(set.add(key), set, name + ' add returns the set');
});
names.forEach(function (name) {
  var key = kinds[name];
  same(map.get(key), name, name + ' stored value');
  check(map.has(key) && set.has(key), name + ' present');
});
// Keys are distinguished from one another.
same(map.get(kinds.object), 'object', 'object key is not confused');
same(map.get({}), undefined, 'a fresh object is not a key');
same(map.get(function () {}), undefined, 'a fresh function is not a key');
same(map.get(Symbol('local')), undefined, 'a fresh symbol is not a key');
// Replacement keeps one entry; delete removes exactly that entry.
map.set(kinds.object, 'replaced');
same(map.get(kinds.object), 'replaced', 'replacement');
names.forEach(function (name) {
  var key = kinds[name];
  same(map.delete(key), true, name + ' delete');
  same(map.delete(key), false, name + ' second delete');
  same(map.has(key), false, name + ' absent after delete');
  same(set.delete(key), true, name + ' set delete');
  same(set.has(key), false, name + ' set absent after delete');
});

// Registered symbols and primitives are never keys; lookups on them are false.
var registered = Symbol.for('weak-keys-registered');
[registered, Symbol.for('x'), 1, 'str', true, 1n, null, undefined].forEach(function (value, index) {
  var label = 'primitive ' + index;
  var threw = false;
  try { map.set(value, 1); } catch (e) { threw = e instanceof TypeError; }
  check(threw, label + ' map.set throws');
  threw = false;
  try { set.add(value); } catch (e) { threw = e instanceof TypeError; }
  check(threw, label + ' set.add throws');
  same(map.has(value), false, label + ' has');
  same(map.get(value), undefined, label + ' get');
  same(map.delete(value), false, label + ' delete');
  same(set.has(value), false, label + ' set has');
  same(set.delete(value), false, label + ' set delete');
});
// A symbol that is later registered by description is still a different symbol.
var local = Symbol('weak-keys-twin');
map.set(local, 'local');
var twin = Symbol.for('weak-keys-twin');
check(twin !== local, 'registry symbol is a new symbol');
same(map.has(twin), false, 'registered twin is not a key');
same(Symbol.keyFor(local), undefined, 'a keyed symbol stays unregistered');
same(local.description, 'weak-keys-twin', 'description survives being a key');
same(String(local), 'Symbol(weak-keys-twin)', 'toString survives being a key');
same(map.get(local), 'local', 'symbol key');
// Well-known symbols can be keys.
map.set(Symbol.iterator, 'iterator');
same(map.get(Symbol.iterator), 'iterator', 'well-known symbol key');

// The table is not observable on any key.
function observe(key) {
  var seen = [];
  seen.push(Reflect.ownKeys(key).length);
  seen.push(Object.getOwnPropertyNames(key).length);
  seen.push(Object.getOwnPropertySymbols(key).length);
  seen.push(Object.keys(key).length);
  var forIn = 0;
  for (var p in key) forIn++;
  seen.push(forIn);
  seen.push(JSON.stringify(key) === undefined ? 'u' : JSON.stringify(key));
  seen.push(Object.isFrozen(key) + ':' + Object.isSealed(key) + ':' + Object.isExtensible(key));
  seen.push(Object.keys(Object.assign({}, key)).length);
  seen.push(Object.keys({ ...key }).length);
  seen.push(Object.entries(key).length);
  seen.push(Object.getOwnPropertyDescriptors(key) && Reflect.ownKeys(Object.getOwnPropertyDescriptors(key)).length);
  return seen.join(',');
}
['object', 'array', 'functionDeclaration', 'arrow', 'boundFunction', 'promise', 'generator', 'error', 'typedArray',
 'map', 'regexp', 'date', 'numberBox', 'classConstructor'].forEach(function (name) {
  var key = name === 'object' ? { a: 1, [Symbol.for('s')]: 2 } : kinds[name];
  var before = observe(key);
  var privateOwner = new (class { #p = 1; })();
  map.set(key, 1); set.add(key);
  same(observe(key), before, name + ' is unchanged by being a key');
  map.delete(key); set.delete(key);
  same(observe(key), before, name + ' is unchanged after delete');
});
var empty = {};
map.set(empty, 1);
same(Reflect.ownKeys(empty).length, 0, 'no own keys');
same(JSON.stringify(empty), '{}', 'JSON');
var count = 0;
for (var q in empty) count++;
same(count, 0, 'for-in');
same(Object.getOwnPropertySymbols(empty).length, 0, 'no symbol keys');
same(Object.getOwnPropertyNames(map).length, 0, 'the collection has no own properties');
same(Reflect.ownKeys(map).length, 0, 'the collection has no own keys');
same(JSON.stringify(map), '{}', 'the collection serializes empty');

// A frozen, sealed or non-extensible key still works, before and after freezing.
var late = { a: 1 }, early = Object.freeze({ b: 1 }), sealed = Object.seal({}), closed = Object.preventExtensions({});
var arrayFrozen = Object.freeze([1]), functionFrozen = Object.freeze(function () {});
map.set(late, 'late');
Object.freeze(late);
same(map.get(late), 'late', 'entry survives freezing');
map.set(late, 'late2');
same(map.get(late), 'late2', 'frozen key accepts a new value');
[early, sealed, closed, arrayFrozen, functionFrozen].forEach(function (key, index) {
  map.set(key, index); set.add(key);
  same(map.get(key), index, 'frozen key ' + index);
  check(set.has(key), 'frozen key in set ' + index);
  same(Object.isExtensible(key), false, 'still not extensible ' + index);
  check(map.delete(key) && set.delete(key), 'delete frozen key ' + index);
});
Object.preventExtensions(empty);
same(map.get(empty), 1, 'entry survives preventExtensions');

// A Proxy key is used as itself; none of its traps runs.
var trapped = [];
var spy = new Proxy({}, new Proxy({}, { get: function (target, trap) { trapped.push(trap); return undefined; } }));
var spyFunction = new Proxy(function () {}, new Proxy({}, { get: function (target, trap) { trapped.push(trap); return undefined; } }));
[spy, spyFunction].forEach(function (key) {
  map.set(key, 'p'); set.add(key);
  same(map.get(key), 'p', 'proxy get');
  check(map.has(key) && set.has(key), 'proxy has');
  check(map.delete(key) && set.delete(key), 'proxy delete');
  same(map.has(key), false, 'proxy absent');
});
same(trapped.length, 0, 'no proxy trap runs for a key: ' + trapped.join());
var target = {}, proxy = new Proxy(target, {});
map.set(target, 'target');
same(map.has(proxy), false, 'a proxy is not its target');
map.set(proxy, 'proxy');
same(map.get(target), 'target', 'target keeps its entry');
same(map.get(proxy), 'proxy', 'proxy has its own entry');

// An object can key many collections; the table grows, shrinks and deletes correctly.
var shared = { shared: true }, collections = [], total = 300;
for (var i = 0; i < total; i++) {
  var wm = new WeakMap(), ws = new WeakSet();
  wm.set(shared, i);
  if (i % 3 === 0) ws.add(shared);
  collections.push([wm, ws]);
}
for (var i = 0; i < total; i++) {
  same(collections[i][0].get(shared), i, 'shared key map ' + i);
  same(collections[i][1].has(shared), i % 3 === 0, 'shared key set ' + i);
}
for (var i = 0; i < total; i += 2) same(collections[i][0].delete(shared), true, 'delete shared ' + i);
for (var i = 0; i < total; i++) {
  same(collections[i][0].has(shared), i % 2 === 1, 'after deleting even maps ' + i);
  if (i % 2 === 1) same(collections[i][0].get(shared), i, 'odd map keeps its value ' + i);
}
for (var i = 1; i < total; i += 2) same(collections[i][0].delete(shared), true, 'delete remaining ' + i);
for (var i = 0; i < total; i++) same(collections[i][0].has(shared), false, 'all deleted ' + i);
collections[7][0].set(shared, 'again');
same(collections[7][0].get(shared), 'again', 'table reusable after emptying');
same(collections[8][0].has(shared), false, 'other collections unaffected');

// A seeded random workload against Map and Set models.
var seed = 12345;
function random(n) { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed % n; }
var pool = [], models = [], real = [];
for (var i = 0; i < 40; i++) pool.push(i % 4 === 0 ? [] : i % 4 === 1 ? function () {} : i % 4 === 2 ? Symbol('k' + i) : {});
for (var i = 0; i < 25; i++) { models.push(new Map()); real.push(new WeakMap()); }
for (var step = 0; step < 6000; step++) {
  var c = random(models.length), k = pool[random(pool.length)], op = random(4);
  if (op === 0) { models[c].set(k, step); same(real[c].set(k, step), real[c], 'random set'); }
  else if (op === 1) same(real[c].delete(k), models[c].delete(k), 'random delete');
  else if (op === 2) same(real[c].has(k), models[c].has(k), 'random has');
  else same(real[c].get(k), models[c].get(k), 'random get');
}
for (var c = 0; c < models.length; c++) for (var j = 0; j < pool.length; j++) {
  same(real[c].get(pool[j]), models[c].get(pool[j]), 'final state ' + c + ',' + j);
}

// Receiver checks: each method accepts only its own collection kind.
function throwsType(action, label) {
  try { action(); } catch (error) { check(error instanceof TypeError, label + ' TypeError'); return; }
  throw new Error(label + ' should throw');
}
['get', 'set', 'has', 'delete', 'getOrInsert', 'getOrInsertComputed'].forEach(function (method) {
  [set, new Map(), {}, 1, undefined, Object.create(map), new Proxy(map, {})].forEach(function (receiver, index) {
    throwsType(function () { WeakMap.prototype[method].call(receiver, {}, function () {}); }, 'WeakMap.' + method + ' receiver ' + index);
  });
});
['add', 'has', 'delete'].forEach(function (method) {
  [map, new Set(), {}, 1, undefined, Object.create(set), new Proxy(set, {})].forEach(function (receiver, index) {
    throwsType(function () { WeakSet.prototype[method].call(receiver, {}); }, 'WeakSet.' + method + ' receiver ' + index);
  });
});
throwsType(function () { Map.prototype.get.call(map, {}); }, 'Map.get on a WeakMap');
throwsType(function () { Set.prototype.has.call(set, {}); }, 'Set.has on a WeakSet');

// getOrInsert and getOrInsertComputed, including re-entrancy.
var gi = new WeakMap(), gk = {};
same(gi.getOrInsert(gk, 1), 1, 'getOrInsert inserts');
same(gi.getOrInsert(gk, 2), 1, 'getOrInsert returns the present value');
var ck = {}, ran = 0;
same(gi.getOrInsertComputed(ck, function (key) { ran++; same(key, ck, 'callback key'); return 7; }), 7, 'computed insert');
same(gi.getOrInsertComputed(ck, function () { ran++; return 8; }), 7, 'computed present');
same(ran, 1, 'callback ran once');
var rk = {};
same(gi.getOrInsertComputed(rk, function (key) { gi.set(key, 'inner'); return 'outer'; }), 'outer', 'callback insertion is overwritten');
same(gi.get(rk), 'outer', 'overwritten by the computed value');

// A subclass keeps its own state and the collection stays usable when frozen.
class Tagged extends WeakMap { constructor() { super(); this.tag = 'x'; } }
var tagged = new Tagged(), tk = {};
tagged.set(tk, 1);
same(tagged.get(tk), 1, 'subclass');
Object.freeze(tagged);
tagged.set(tk, 2);
same(tagged.get(tk), 2, 'a frozen collection still stores');
check(new WeakSet(Object.freeze([tk])).has(tk), 'WeakSet constructor with a frozen iterable');

// A value that refers to its key, and keys that refer to one another, work.
var cycleA = {}, cycleB = { a: cycleA };
cycleA.b = cycleB;
var cycles = new WeakMap([[cycleA, cycleB], [cycleB, cycleA]]);
same(cycles.get(cycleA), cycleB, 'cycle a');
same(cycles.get(cycleB), cycleA, 'cycle b');

// Entries survive collections while their keys are live.
var live = [], lm = new WeakMap();
for (var i = 0; i < 2000; i++) { var lk = i % 2 ? { i: i } : [i]; live.push(lk); lm.set(lk, { back: lk, i: i }); }
for (var round = 0; round < 40; round++) {
  var garbage = [];
  for (var i = 0; i < 2000; i++) { var g = { i: i }; lm.set(g, g); garbage.push([i, i]); }
}
for (var i = 0; i < live.length; i++) { same(lm.get(live[i]).i, i, 'live entry ' + i); same(lm.get(live[i]).back, live[i], 'live back reference ' + i); }

// WeakRef and FinalizationRegistry share CanBeHeldWeakly with the collections.
same(new WeakRef(globalThis).deref(), globalThis, 'WeakRef accepts the global object');
var registry = new FinalizationRegistry(function () {}), token = {};
registry.register(globalThis, 'held', token);
same(registry.unregister(token), true, 'registry accepts the global object as a target');
throwsType(function () { new WeakRef(registered); }, 'WeakRef registered symbol');
same(new WeakRef(local).deref(), local, 'WeakRef accepts an unregistered symbol');
