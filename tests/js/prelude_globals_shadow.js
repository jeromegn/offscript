// A page that declares its own globals with the names of former prelude helpers
// (var and function declarations, as a script would) must not break built-ins.
var __fsCollectionPut = function () { throw new Error('page helper called'); };
var __fsCollectionFind, __fsCollectionHash = 0, __fsCollectionState = null, __fsCollectionIterator;
var __fsEach = function () { throw new Error('page helper called'); };
var __fsObject = function () { return false; }, __fsIterator = 7, __fsIteratorPrototype = {};
var __fsStringSlice = 1, __fsStringIndexOf = 2, __fsCollection = 3, __fsCollectionNext = 4;
function __fsCollectionBind() { throw new Error('page helper called'); }
function __fsCollectionNew() { throw new Error('page helper called'); }
function __fsCollectionRehash() { throw new Error('page helper called'); }
function __fsCollectionIteratorNext() { throw new Error('page helper called'); }
function check(value, label) { if (!value) throw new Error(label); }

var m = new Map();
m.set('k', 1);
check(m.size === 1 && m.get('k') === 1 && m.has('k'), 'Map set and get');
for (var i = 0; i < 100; i++) m.set(i, i);
check(m.size === 101 && m.delete(50) && m.size === 100, 'Map growth and delete');
check([...m.keys()].length === 100 && [...m.values()][1] === 0, 'Map iteration');
var seen = [];
m.forEach(function (value, key) { seen.push(key); });
check(seen.length === 100, 'Map.prototype.forEach');
var s = new Set([1, 2, 2, 3]);
check(s.size === 3 && [...s].join() === '1,2,3', 'Set');
check(s.intersection(new Set([2, 3, 4])).size === 2, 'Set methods');
check(Array.from(new Map([[1, 2]])).length === 1, 'Array.from over a Map');
var w = new WeakMap(), key = {};
w.set(key, 1);
check(w.get(key) === 1 && new WeakSet([key]).has(key), 'WeakMap and WeakSet');
check(Iterator.from([1, 2]).toArray().length === 2, 'Iterator helpers');
check('abc'.slice(1) === 'bc' && 'abc'.indexOf('c') === 2, 'strings');
var done = false;
Promise.all(new Set([1, Promise.resolve(2)])).then(function (values) { done = values.join() === '1,2'; });
Promise.resolve().then(function () { return null; }).then(function () { return null; }).then(function () {
  check(done, 'Promise.all');
  console.log('shadowed helpers ok');
});
