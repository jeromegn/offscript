// Native Map and Set tables (docs/collections.md): SameValueZero keys, live
// iteration across deletion, compaction and clear(), the constructors' Array
// fast path, and agreement with a reference model under random operations.
function check(value, message) { if (!value) throw new Error('map-set-native: ' + message); }
function keysOf(collection) { var out = []; collection.forEach(function (v, k) { out.push(k); }); return out; }
function throwsType(f) { try { f(); } catch (e) { return e instanceof TypeError; } return false; }

// Keys.
var m = new Map();
var obj = {}, arr = [], fn = function () {}, sym = Symbol('s'), big = 12345678901234567890n;
m.set(-0, 'zero').set(NaN, 'nan').set('ab', 'string').set(obj, 'obj').set(arr, 'arr').set(fn, 'fn');
m.set(sym, 'sym').set(big, 'big').set(true, 'true').set(null, 'null').set(undefined, 'undefined');
check(Object.is(m.keys().next().value, 0), '-0 is stored as +0');
check(m.get(0) === 'zero' && m.get(-0) === 'zero' && m.get(0 / 0) === 'nan', 'number keys');
check(m.get('a' + 'b') === 'string' && m.get(['a', 'b'].join('')) === 'string', 'string keys of any representation');
check(m.get(obj) === 'obj' && m.get({}) === undefined && m.get(arr) === 'arr' && m.get(fn) === 'fn', 'object keys');
check(m.get(sym) === 'sym' && m.get(Symbol('s')) === undefined, 'symbol keys');
check(m.get(BigInt('12345678901234567890')) === 'big' && m.get(1n) === undefined, 'BigInt keys');
check(m.get(true) === 'true' && m.get(false) === undefined && m.get(null) === 'null' && m.get(undefined) === 'undefined', 'immediates');
check(m.has(undefined) && !m.has(1) && m.size === 11, 'has and size');
var s = new Set([1, 1, '1', -0, 0, NaN, NaN]);
check(s.size === 4 && s.has(0) && s.has(NaN) && s.has('1'), 'Set SameValueZero');

// Iteration order and live iteration.
var map = new Map();
for (var i = 0; i < 100; i++) map.set(i, i * 2);
var it = map.entries(), first = it.next().value;
check(first[0] === 0 && first[1] === 0, 'first entry');
for (var i = 1; i < 90; i++) map.delete(i); // compacts while the iterator waits
map.set('late', 1);
var rest = [];
for (var entry of it) rest.push(entry[0]);
check(rest.join() === '90,91,92,93,94,95,96,97,98,99,late', 'iterator survives compaction: ' + rest.join());
check(it.next().done && (map.set('after', 1), it.next().done), 'a finished iterator stays finished');

var cleared = new Map([[1, 1], [2, 2], [3, 3]]), ci = cleared.keys();
ci.next();
cleared.clear();
cleared.set(4, 4);
var afterClear = [];
for (var k of ci) afterClear.push(k);
check(afterClear.join() === '4' && cleared.size === 1, 'iterator continues after clear: ' + afterClear.join());

// Several waiting iterators, at different places, over repeated compactions.
var shared = new Set();
for (var i = 0; i < 64; i++) shared.add(i);
var a = shared.values(), b = shared.values();
for (var i = 0; i < 10; i++) a.next();
for (var i = 0; i < 40; i++) b.next();
for (var i = 0; i < 60; i += 2) shared.delete(i);
for (var i = 64; i < 200; i++) shared.add(i);
for (var i = 64; i < 190; i++) shared.delete(i);
var fromA = a.next().value, fromB = b.next().value;
check(fromA === 11 && fromB === 41, 'cursors find their places: ' + fromA + ' ' + fromB);

// forEach sees additions and skips deletions made by its callback.
var each = new Set([1, 2, 3]), visited = [];
each.forEach(function (v) {
  visited.push(v);
  if (v === 1) { each.delete(2); each.add(4); }
  if (v === 4) for (var i = 10; i < 60; i++) { each.add(i); each.delete(i); }
});
check(visited.join() === '1,3,4', 'forEach live: ' + visited.join());
var mapEach = new Map([['a', 1]]), args;
mapEach.forEach(function (v, k, self) { args = [v, k, self === mapEach, this]; }, 'this');
check(args[0] === 1 && args[1] === 'a' && args[2] && String(args[3]) === 'this', 'forEach arguments');

// Large tables against a model, with deletions, overwrites and clears.
var seed = 7;
function random(n) { seed = (seed * 1103515245 + 12345) % 2147483648; return seed % n; }
var model = Object.create(null), modelKeys = [], table = new Map();
for (var step = 0; step < 60000; step++) {
  var key = 'k' + random(4000), op = random(10);
  if (op < 6) {
    if (!(key in model)) modelKeys.push(key);
    model[key] = step; table.set(key, step);
  } else if (op < 9) {
    var had = key in model;
    check(table.delete(key) === had, 'delete result at ' + step);
    if (had) { delete model[key]; modelKeys.splice(modelKeys.indexOf(key), 1); }
  } else if (random(500) === 0) {
    table.clear(); model = Object.create(null); modelKeys = [];
  } else {
    check(table.get(key) === model[key], 'get at ' + step);
  }
}
check(table.size === modelKeys.length, 'size ' + table.size + ' ' + modelKeys.length);
check(Array.from(table.keys()).join() === modelKeys.join(), 'insertion order of the model');

// Map and Set constructors: the Array fast path keeps the iteration's
// observable behavior.
var proto = Object.getPrototypeOf([][Symbol.iterator]());
var holes = [1, , 3];
Object.defineProperty(Array.prototype, 1, { get: function () { holes.push(9); return 2; }, configurable: true });
var filled = new Set(holes);
delete Array.prototype[1];
check(Array.from(filled).join() === '1,2,3,9', 'holes read through the prototype, length re-read');
var entries = [[1, 'a'], { get 0() { entries.push([3, 'c']); return 2; }, 1: 'b' }];
check(Array.from(new Map(entries).keys()).join() === '1,2,3', 'entry getters run in order');
var closed = 0;
proto.return = function () { closed++; return {}; };
check(throwsType(function () { new Map([[1, 1], 5]); }) && closed === 1, 'a bad entry closes the iterator');
check(throwsType(function () { new Set({}); }) && closed === 1, 'a non-iterable throws');
delete proto.return;
var originalNext = proto.next, nextCalls = 0;
proto.next = function () { nextCalls++; return originalNext.call(this); };
check(new Set([1, 2]).size === 2 && nextCalls === 3, 'a replaced next is called');
proto.next = originalNext;
var originalIterator = Array.prototype[Symbol.iterator], iteratorCalls = 0;
Array.prototype[Symbol.iterator] = function () { iteratorCalls++; return originalIterator.call(this); };
check(new Map([[1, 2]]).get(1) === 2 && iteratorCalls === 1, 'a replaced @@iterator is called');
Array.prototype[Symbol.iterator] = originalIterator;
var adds = [];
class LoggingSet extends Set { add(v) { adds.push(v); return super.add(v); } }
var logged = new LoggingSet([5, 6]);
check(adds.join() === '5,6' && logged.has(6) && logged instanceof Set, 'subclass adder is called');

// Upserts and brand checks.
var upsert = new Map();
for (var i = 0; i < 40; i++) upsert.set(i, i);
var computed = upsert.getOrInsertComputed('x', function (key) {
  for (var i = 0; i < 40; i++) upsert.delete(i);
  upsert.set('x', 'inner');
  return 'outer:' + key;
});
check(computed === 'outer:x' && upsert.get('x') === 'outer:x' && upsert.size === 1, 'getOrInsertComputed after compaction');
check(upsert.getOrInsert(-0, 'z') === 'z' && Object.is(Array.from(upsert.keys())[1], 0), 'getOrInsert canonicalizes');
check(throwsType(function () { Map.prototype.get.call(new Set(), 1); }), 'Map method on a Set');
check(throwsType(function () { Set.prototype.add.call(new Map(), 1); }), 'Set method on a Map');
check(throwsType(function () { new Map().keys().next.call(new Set().values()); }), 'Map Iterator next on a Set iterator');
check(throwsType(function () { Map.prototype.clear.call(1); }), 'clear on a primitive');
check(throwsType(function () { new Map.prototype.get(); }), 'methods are not constructors');
check(Set.prototype.keys === Set.prototype.values && Set.prototype[Symbol.iterator] === Set.prototype.values, 'Set aliases');
check(Map.prototype[Symbol.iterator] === Map.prototype.entries, 'Map alias');

// Set methods over live receivers.
var live = new Set([1, 2, 3]);
var seenHas = [];
var result = live.intersection({ size: 10, has: function (v) {
  seenHas.push(v);
  if (v === 1) { live.delete(2); live.add(2); }
  return true;
}, keys: function () { throw new Error('keys'); } });
check(seenHas.join() === '1,3,2' && Array.from(result).join() === '1,3,2', 'intersection re-visits a re-added element');
check(Array.from(new Set([1, 2]).union(new Set([2, 3]))).join() === '1,2,3', 'union');
check(Array.from(new Set([1, 2, 3]).difference(new Set([2]))).join() === '1,3', 'difference');
check(Array.from(new Set([1, 2]).symmetricDifference(new Set([2, 3]))).join() === '1,3', 'symmetricDifference');
check(new Set([1]).isSubsetOf(new Set([1, 2])) && new Set([1, 2]).isSupersetOf(new Set([2])) &&
  new Set([1]).isDisjointFrom(new Set([2])), 'predicates');

var grouped = Map.groupBy([1, 2, 3, 4, 5], function (v) { return v % 2 ? 'odd' : -0; });
check(grouped.get('odd').join() === '1,3,5' && grouped.get(0).join() === '2,4', 'Map.groupBy');
// for-of, spread and Array.from take Map and Set entries without result
// objects only while next is the intrinsic one.
var mapIteratorPrototype = Object.getPrototypeOf(new Map().entries());
var intrinsicNext = mapIteratorPrototype.next, calls = 0;
var stepped = new Map([[1, 'a'], [2, 'b']]);
check([...stepped].join('|') === '1,a|2,b' && Array.from(stepped.values()).join() === 'a,b', 'spread and Array.from');
mapIteratorPrototype.next = function () { calls++; return intrinsicNext.call(this); };
var viaNext = [];
for (var e of stepped) viaNext.push(e[0]);
check(viaNext.join() === '1,2' && calls === 3, 'for-of calls a replaced next: ' + calls);
check([...stepped.keys()].length === 2 && calls === 6, 'spread calls a replaced next');
mapIteratorPrototype.next = intrinsicNext;
var own = stepped.keys(), ownCalls = 0;
own.next = function () { ownCalls++; return ownCalls > 1 ? { done: true } : { value: 'own', done: false }; };
var fromOwn = [];
for (var k of own) fromOwn.push(k);
check(fromOwn.join() === 'own' && ownCalls === 2, 'an own next on the iterator');
var growing = new Set([1]), grown = [];
for (var v of growing) { grown.push(v); if (v < 5) growing.add(v + 1); }
check(grown.join() === '1,2,3,4,5', 'for-of sees additions');
var stopped = new Set([1, 2, 3]).values(), firstOnly;
for (var v of stopped) { firstOnly = v; break; }
check(firstOnly === 1 && stopped.next().value === 2, 'break leaves the iterator where it was');
// Array destructuring and for-of over Arrays step the intrinsic Array
// iterator without result objects, and still observe a replaced next,
// return or @@iterator.
var pairs = [];
for (const [k, v] of new Map([[1, 'a'], [2, 'b']])) pairs.push(k + v);
var [d1, , d3 = 9, ...dRest] = [1, 2, undefined, 4, 5];
check(pairs.join() === '1a,2b' && d1 === 1 && d3 === 9 && dRest.join() === '4,5', 'destructuring');
var arrayIteratorPrototype = Object.getPrototypeOf([][Symbol.iterator]()), returns = 0;
arrayIteratorPrototype.return = function () { returns++; return {}; };
var [only] = [1, 2];
delete arrayIteratorPrototype.return;
check(only === 1 && returns === 1, 'destructuring closes through an inherited return');
var arrayNext = arrayIteratorPrototype.next, nexts = 0;
arrayIteratorPrototype.next = function () { nexts++; return arrayNext.call(this); };
var [n1, n2] = [7, 8];
for (var item of [1, 2]) {}
arrayIteratorPrototype.next = arrayNext;
check(n1 === 7 && n2 === 8 && nexts === 5, 'a replaced Array iterator next: ' + nexts);
var arrayValues = Array.prototype[Symbol.iterator];
Array.prototype[Symbol.iterator] = function* () { yield 'generated'; };
var [generated] = [1];
Array.prototype[Symbol.iterator] = arrayValues;
check(generated === 'generated', 'a replaced Array @@iterator');
var holes = [];
for (var h of [1, , 3]) holes.push(h);
check(holes.length === 3 && holes[1] === undefined, 'holes iterate as undefined');
console.log('map-set-native ok');
