// Map and Set constructors, prototype methods, and the upsert methods must have
// their specified descriptors, names, lengths, and non-constructor methods.
function check(ok, label) { if (!ok) throw new Error(label); }
function descriptorOf(object, key) { return Object.getOwnPropertyDescriptor(object, key); }
function isConstructor(value) {
  try { Reflect.construct(function () {}, [], value); return true; } catch (error) { return false; }
}
function throwsTypeError(callback, label) {
  var error;
  try { callback(); } catch (caught) { error = caught; }
  check(error instanceof TypeError, label);
}

['Map', 'Set'].forEach(function (name) {
  var constructor = globalThis[name];
  var global = descriptorOf(globalThis, name);
  check(global.writable && !global.enumerable && global.configurable, name + ' global descriptor');
  check(constructor.name === name && constructor.length === 0, name + ' name and length');
  var prototype = descriptorOf(constructor, 'prototype');
  check(!prototype.writable && !prototype.enumerable && !prototype.configurable,
    name + ' prototype descriptor');
  var species = descriptorOf(constructor, Symbol.species);
  check(species.get.name === 'get [Symbol.species]' && species.set === undefined,
    name + ' species getter name');
  check(species.get.call(constructor) === constructor, name + ' species getter result');
  var sizeGetter = descriptorOf(constructor.prototype, 'size').get;
  check(sizeGetter.name === 'get size' && sizeGetter.length === 0, name + ' size getter metadata');
  throwsTypeError(function () { new sizeGetter(); }, name + ' size getter is not a constructor');
});

var mapMethods = ['set', 'get', 'has', 'delete', 'clear', 'keys', 'values', 'entries', 'forEach',
  'getOrInsert', 'getOrInsertComputed'];
mapMethods.forEach(function (method) {
  var fn = Map.prototype[method];
  check(typeof fn === 'function' && fn.name === method, 'Map.prototype.' + method + ' name');
  check(!isConstructor(fn), 'Map.prototype.' + method + ' is not a constructor');
  check(!descriptorOf(Map.prototype, method).enumerable, 'Map.prototype.' + method + ' is not enumerable');
});
check(Map.prototype.forEach.length === 1, 'Map forEach length');
check(Map.prototype.getOrInsert.length === 2, 'Map getOrInsert length');
check(Map.prototype.getOrInsertComputed.length === 2, 'Map getOrInsertComputed length');
check(Map.prototype[Symbol.iterator] === Map.prototype.entries, 'Map @@iterator is entries');
check(!isConstructor(Map.prototype[Symbol.iterator]), 'Map @@iterator is not a constructor');
check(Set.prototype.forEach.length === 1, 'Set forEach length');
check(Set.prototype.keys === Set.prototype.values, 'Set keys is values');
check(Set.prototype.values.name === 'values', 'Set values name');
check(!isConstructor(Set.prototype.add), 'Set add is not a constructor');
check(Set.prototype.add.name === 'add', 'Set add name');

// Constructing with an unset argument behaves the same as with undefined.
check(new Map().size === 0 && new Map(undefined).size === 0 && new Set().size === 0, 'empty construction');
check(new Map([[1, 'a']]).get(1) === 'a' && new Set([1, 2]).size === 2, 'iterable construction');

// getOrInsert returns an existing value without touching it.
var map = new Map([[0, 'zero']]);
check(map.getOrInsert(-0, 'other') === 'zero', 'getOrInsert returns existing value for -0');
check(map.getOrInsert(1, 'one') === 'one' && map.get(1) === 'one', 'getOrInsert inserts a missing key');
check(map.getOrInsert(1, 'again') === 'one' && map.size === 2, 'getOrInsert keeps the existing value');

// getOrInsertComputed passes the canonical key, calls with an undefined receiver,
// does not run when the key exists, and overwrites an insertion made by the callback.
var seen;
var computed = new Map();
check(computed.getOrInsertComputed(-0, function (key) {
  'use strict';
  seen = [key, arguments.length, this];
  return 'value';
}) === 'value', 'getOrInsertComputed returns the computed value');
check(Object.is(seen[0], 0) && seen[1] === 1 && seen[2] === undefined, 'callback receives canonical key');
var calls = 0;
computed.getOrInsertComputed(0, function () { calls++; return 'unused'; });
check(calls === 0, 'callback is not called for an existing key');
computed.getOrInsertComputed(5, function () { computed.set(5, 'mutated'); return 'final'; });
check(computed.get(5) === 'final', 'callback insertion is overwritten');
throwsTypeError(function () { computed.getOrInsertComputed(1, 1); }, 'non-callable callback throws TypeError');
throwsTypeError(function () { computed.getOrInsertComputed(1, undefined); }, 'undefined callback throws TypeError');
var threw = false;
try { computed.getOrInsertComputed(9, function () { throw new RangeError('stop'); }); }
catch (error) { threw = error instanceof RangeError; }
check(threw && !computed.has(9), 'throwing callback leaves the map unchanged');

// Methods reject receivers that lack the collection's internal data.
throwsTypeError(function () { Map.prototype.get.call(new Set(), 1); }, 'Map get rejects a Set receiver');
throwsTypeError(function () { Set.prototype.add.call(new Map(), 1); }, 'Set add rejects a Map receiver');
throwsTypeError(function () { Map.prototype.getOrInsert.call({}, 1, 1); }, 'getOrInsert rejects a plain object');
