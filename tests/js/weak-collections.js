function check(value, label) { if (!value) throw new Error(label); }
function throwsType(action, label) {
  try { action(); } catch (error) { check(error instanceof TypeError, label + ' TypeError'); return; }
  throw new Error(label + ' should throw');
}

var key = {}, other = {}, unregistered = Symbol('local'), registered = Symbol.for('shared');

// WeakMap: object and unregistered symbol keys; registered symbols and primitives are rejected.
var map = new WeakMap([[key, 1]]);
check(map.get(key) === 1 && map.has(key), 'WeakMap constructor entries');
check(map.set(unregistered, 2) === map && map.get(unregistered) === 2, 'WeakMap symbol key');
check(map.delete(key) === true && map.has(key) === false && map.delete(key) === false, 'WeakMap delete');
check(map.get(1) === undefined && map.has('x') === false && map.delete(null) === false, 'WeakMap primitive lookups');
throwsType(function () { map.set(1, 1); }, 'WeakMap primitive key');
throwsType(function () { map.set(registered, 1); }, 'WeakMap registered symbol key');
throwsType(function () { new WeakMap([[1, 1]]); }, 'WeakMap constructor primitive key');
throwsType(function () { WeakMap(); }, 'WeakMap call without new');
check(Object.prototype.toString.call(map) === '[object WeakMap]', 'WeakMap toStringTag');
check(WeakMap.length === 0 && WeakSet.length === 0 && WeakRef.length === 1, 'constructor lengths');

// getOrInsert and getOrInsertComputed.
var calls = 0;
check(map.getOrInsert(other, 5) === 5 && map.getOrInsert(other, 6) === 5, 'getOrInsert');
check(map.getOrInsertComputed(key, function () { calls++; return 9; }) === 9 && calls === 1, 'getOrInsertComputed insert');
check(map.getOrInsertComputed(key, function () { calls++; return 10; }) === 9 && calls === 1, 'getOrInsertComputed present');
throwsType(function () { map.getOrInsertComputed(1, function () {}); }, 'getOrInsertComputed key');
throwsType(function () { map.getOrInsertComputed({}, 1); }, 'getOrInsertComputed callback');
var fresh = new WeakMap();
fresh.getOrInsertComputed(other, function () { fresh.set(other, 'replaced'); return 'computed'; });
check(fresh.get(other) === 'computed', 'getOrInsertComputed overwrites callback mutation');

// Receiver checks: WeakMap methods reject Map and iterator receivers.
throwsType(function () { WeakMap.prototype.get.call(new Map(), key); }, 'WeakMap receiver check');
throwsType(function () { WeakMap.prototype.get.call(new Map().entries(), key); }, 'WeakMap iterator receiver check');

// WeakSet
var set = new WeakSet([key, unregistered]);
check(set.has(key) && set.has(unregistered) && !set.has(other), 'WeakSet constructor and has');
check(set.add(other) === set && set.delete(other) === true && set.delete(other) === false, 'WeakSet add and delete');
check(set.has(1) === false && set.delete('x') === false, 'WeakSet primitive lookups');
throwsType(function () { set.add(registered); }, 'WeakSet registered symbol');
throwsType(function () { new WeakSet([1]); }, 'WeakSet constructor primitive');
throwsType(function () { WeakSet.prototype.add.call(new Set(), key); }, 'WeakSet receiver check');
check(Object.prototype.toString.call(set) === '[object WeakSet]', 'WeakSet toStringTag');

// WeakRef
var ref = new WeakRef(key);
check(ref.deref() === key, 'WeakRef deref');
check(new WeakRef(unregistered).deref() === unregistered, 'WeakRef symbol target');
throwsType(function () { new WeakRef(registered); }, 'WeakRef registered symbol');
throwsType(function () { new WeakRef(1); }, 'WeakRef primitive');
throwsType(function () { WeakRef.prototype.deref.call({}); }, 'WeakRef receiver check');
check(Object.prototype.toString.call(ref) === '[object WeakRef]', 'WeakRef toStringTag');

// FinalizationRegistry with live targets: no callback runs, and unregister observes the registrations.
var registry = new FinalizationRegistry(function () { throw new Error('cleanup must not run here'); });
var token = {};
check(registry.register(key, 'held', token) === undefined, 'register returns undefined');
registry.register(other, 'held', token);
check(registry.unregister(token) === true, 'unregister removes registrations with the token');
check(registry.unregister(token) === false, 'unregister reports missing token');
registry.register(key, 'held');
throwsType(function () { registry.unregister(undefined); }, 'unregister undefined token');
throwsType(function () { registry.register(key, key); }, 'register target equal to held value');
throwsType(function () { registry.register(1, 'held'); }, 'register primitive target');
throwsType(function () { registry.register(key, 'held', 1); }, 'register primitive token');
throwsType(function () { registry.unregister(1); }, 'unregister primitive token');
throwsType(function () { new FinalizationRegistry(1); }, 'FinalizationRegistry callback');
check(FinalizationRegistry.prototype.register.length === 2, 'register length');
check(FinalizationRegistry.prototype.unregister.length === 1, 'unregister length');
check(Object.prototype.toString.call(registry) === '[object FinalizationRegistry]', 'FinalizationRegistry toStringTag');

// Subclassing keeps the subclass prototype.
class Tagged extends WeakMap { constructor() { super(); this.tag = 'x'; } }
var tagged = new Tagged();
check(tagged instanceof Tagged && tagged instanceof WeakMap && tagged.tag === 'x', 'WeakMap subclass');
check(tagged.set(key, 1) === tagged && tagged.get(key) === 1, 'WeakMap subclass methods');
