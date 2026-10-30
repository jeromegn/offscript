// The async generator driver and %AsyncFromSyncIteratorPrototype% keep their
// helpers and state out of reach: no global helpers, no own or inherited
// properties written on generator or wrapper objects, and overwriting the old
// helper names changes nothing.
var names = Object.getOwnPropertyNames(globalThis).filter(function (name) {
  return /^__fs(AG|AFS|CreateAsyncFromSyncIterator|AsyncIteratorDispose)/.test(name);
});
if (names.length !== 0) throw new Error('driver globals: ' + names.join(','));
['__fsAGNext', '__fsAGResume', '__fsAGComplete', '__fsAFSNext', '__fsAFSThen',
 '__fsCreateAsyncFromSyncIterator', '__fsAsyncIteratorDispose'].forEach(function (name) {
  globalThis[name] = function () { throw new Error('called ' + name); };
});
// Any internal state written as an ordinary property would hit these setters
// (the async-from-sync wrapper inherits from Object.prototype).
var touched = [];
['_s', '_q', '_h', '_y', '_ok', '_no', '_i', '_n'].forEach(function (key) {
  Object.defineProperty(Object.prototype, key, {
    configurable: true,
    get: function () { touched.push('get ' + key); return undefined; },
    set: function () { touched.push('set ' + key); }
  });
});
var log = [];
async function* numbers() {
  try { yield 1; yield await Promise.resolve(2); yield* [3]; return 4; }
  finally { log.push('finally'); }
}
async function main() {
  for await (var n of numbers()) log.push(n);
  for await (var m of [Promise.resolve(5), 6]) log.push(m);
  var it = numbers();
  await it.next();
  log.push(JSON.stringify(await it.return(7)));
  var generator = numbers();
  if (Object.getOwnPropertyNames(generator).length !== 0) throw new Error('generator own properties');
  log.push(touched.length === 0 ? 'untouched' : touched.join(','));
  console.log(log.join(' '));
}
main().catch(function (error) { console.log('failed', error && error.message); });
