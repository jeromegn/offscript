// Runtime prelude helpers must not be visible to scripts: no __fs name is a
// property of globalThis or a binding of the global scope, and a page that
// defines or overwrites a global of the same name cannot change a built-in.
var helperNames = [
  // src/iterables.js
  '__fsObject', '__fsIteratorPrototype', '__fsIteratorSymbol', '__fsEach', '__fsIterator',
  // src/ecmascript/strings.js
  '__fsStringSlice', '__fsStringIndexOf',
  // src/collections.js
  '__fsCollectionHash', '__fsCollectionEqual', '__fsCollectionBind', '__fsCollectionState',
  '__fsCollectionObjectCreate', '__fsCollectionTrunc', '__fsCollectionDefineProperty',
  '__fsCollectionSetArraySlot', '__fsCollectionFreshBuckets', '__fsMapCollectionIteratorNext',
  '__fsSetCollectionIteratorNext', '__fsCollectionIteratorPrototype',
  '__fsMapCollectionIteratorPrototype', '__fsSetCollectionIteratorPrototype',
  '__fsCollectionIntrinsics', '__fsCollection', '__fsCollectionFreshState', '__fsCollectionNew',
  '__fsCollectionFind', '__fsCollectionRehash', '__fsCollectionPut', '__fsCollectionDelete',
  '__fsCollectionClear', '__fsCollectionNext', '__fsCollectionIteratorNext',
  '__fsCollectionIterator', '__fsCollectionEachIterator', '__fsSetPrototype',
  // promises.js and the async preludes
  '__fsThen', '__fsNewPromise', '__fsAsyncAwait', '__fsPromiseCapability', '__fsIntrinsicPromise',
  '__fsFinalizing', '__fsFinalizationPoll'
];
function leaked() {
  var names = Object.getOwnPropertyNames(globalThis).filter(function (name) { return name.indexOf('__fs') === 0; });
  helperNames.forEach(function (name) {
    if (typeof globalThis[name] !== 'undefined') names.push(name);
  });
  // A lexical (const) binding is not a property of globalThis.
  if (typeof __fsIteratorSymbol !== 'undefined') names.push('__fsIteratorSymbol');
  return names;
}
function fail(message) { throw new Error(message); }
var names = leaked();
if (names.length !== 0) fail('prelude globals: ' + names.join(' '));

// Replacing the old helper names on globalThis has no effect on any built-in.
helperNames.forEach(function (name) {
  globalThis[name] = function () { throw new Error('called ' + name); };
});
function same(actual, expected, label) {
  if (actual !== expected) fail(label + ': ' + String(actual) + ' !== ' + String(expected));
}
var map = new Map([[1, 'a'], [2, 'b']]);
map.set('k', 3).delete(1);
same(map.size, 2, 'Map size');
same(map.get('k'), 3, 'Map get');
same([...map.keys()].join(), '2,k', 'Map keys');
same(Array.from(map.entries()).length, 2, 'Map entries');
var set = new Set([1, 2, 3]);
same(set.union(new Set([4])).size, 4, 'Set union');
same([...set].join(), '1,2,3', 'Set iteration');
var groups = Map.groupBy([1, 2, 3], function (v) { return v % 2; });
same(groups.get(1).join(), '1,3', 'Map.groupBy');
var key = {};
var weak = new WeakMap([[key, 1]]), weakSet = new WeakSet([key]);
same(weak.get(key), 1, 'WeakMap');
same(weakSet.has(key), true, 'WeakSet');
var registry = new FinalizationRegistry(function () {});
registry.register({}, 'held', key);
same(registry.unregister(key), true, 'FinalizationRegistry');
same(new WeakRef(key).deref(), key, 'WeakRef');
// Iterators and Iterator helpers.
same(Iterator.from([1, 2, 3]).map(function (v) { return v * 2; }).toArray().join(), '2,4,6', 'Iterator helpers');
same([[1], [2, [3]]].flat(2).join(), '1,2,3', 'Array.prototype.flat');
same(Array.from('abc').join(), 'a,b,c', 'Array.from over a string');
// Strings.
same('abcdef'.slice(1, 3), 'bc', 'slice');
same('abcabc'.indexOf('c', 3), 5, 'indexOf');
same('a-b-c'.split('-').join(''), 'abc', 'split');
same(String([1, 2]), '1,2', 'array to string');
// Promise combinators consume iterables.
var results = [];
Promise.all(new Set([Promise.resolve(1), 2])).then(function (values) { results.push('all:' + values.join()); });
Promise.race(new Set([Promise.resolve(3)])).then(function (value) { results.push('race:' + value); });
Promise.allSettled(new Set([4])).then(function (values) { results.push('settled:' + values[0].value); });

// Programs using async iteration, Array.fromAsync and async disposal load
// further preludes; they must not leak either.
async function* values() { yield 1; }
async function main() {
  var items = [];
  for await (var value of values()) items.push(value);
  items.push((await Array.fromAsync([2]))[0]);
  var stack = new AsyncDisposableStack();
  await stack.disposeAsync();
  var after = Object.getOwnPropertyNames(globalThis).filter(function (name) {
    return name.indexOf('__fs') === 0 && helperNames.indexOf(name) < 0;
  });
  if (after.length !== 0) fail('prelude globals: ' + after.join(' '));
  items.push(await Promise.resolve(3).then(function (v) { return v; }));
  items.push(await Promise.all([4]).then(function (v) { return v[0]; }));
  console.log(items.join(',') + ' ' + results.sort().join(' '));
}
main().catch(function (error) { console.log('failed: ' + (error && error.message)); });
