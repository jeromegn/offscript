// Runtime prelude helpers must not be properties of globalThis, where scripts
// can see, enumerate and replace them. promises.js and the async iteration
// prelude keep theirs as script-level bindings or in closures. The names
// below still leak from preludes owned by other lanes; remove an entry when
// its file is fixed. Any other __fs name fails this test.
var allowed = {
  // src/ecmascript/strings.js
  __fsStringSlice: 1, __fsStringIndexOf: 1,
  // src/iterables.js
  __fsIteratorPrototype: 1, __fsObject: 1, __fsEach: 1, __fsIterator: 1,
  // src/collections.js
  __fsCollectionHash: 1, __fsCollectionEqual: 1, __fsCollectionBind: 1,
  __fsCollectionState: 1, __fsCollectionObjectCreate: 1, __fsCollectionTrunc: 1,
  __fsCollectionDefineProperty: 1, __fsCollectionSetArraySlot: 1,
  __fsCollectionFreshBuckets: 1, __fsMapCollectionIteratorNext: 1,
  __fsSetCollectionIteratorNext: 1, __fsCollectionIteratorPrototype: 1,
  __fsMapCollectionIteratorPrototype: 1, __fsSetCollectionIteratorPrototype: 1,
  __fsCollectionIntrinsics: 1, __fsCollection: 1, __fsCollectionFreshState: 1,
  __fsCollectionNew: 1, __fsCollectionFind: 1, __fsCollectionRehash: 1,
  __fsCollectionPut: 1, __fsCollectionDelete: 1, __fsCollectionClear: 1,
  __fsCollectionNext: 1, __fsCollectionIteratorNext: 1, __fsCollectionIterator: 1,
  __fsCollectionEachIterator: 1
};
function leaked() {
  return Object.getOwnPropertyNames(globalThis).filter(function (name) {
    return name.indexOf('__fs') === 0 && !Object.prototype.hasOwnProperty.call(allowed, name);
  });
}
var names = leaked();
if (names.length !== 0) throw new Error('prelude globals: ' + names.join(' '));
// Programs using async iteration, Array.fromAsync and async disposal load
// further preludes; they must not leak either.
async function* values() { yield 1; }
async function main() {
  var items = [];
  for await (var value of values()) items.push(value);
  items.push((await Array.fromAsync([2]))[0]);
  var stack = new AsyncDisposableStack();
  await stack.disposeAsync();
  names = leaked();
  if (names.length !== 0) throw new Error('prelude globals: ' + names.join(' '));
  // Replacing old helper names on globalThis has no effect on promises.
  ['__fsThen', '__fsDrain', '__fsNewPromise', '__fsAsyncAwait', '__fsPromiseCapability'].forEach(function (name) {
    globalThis[name] = function () { throw new Error('called ' + name); };
  });
  items.push(await Promise.resolve(3).then(function (v) { return v; }));
  items.push(await Promise.all([4]).then(function (v) { return v[0]; }));
  console.log(items.join(','));
}
main().catch(function (error) { console.log('failed: ' + (error && error.message)); });
