// Implementation-defined diagnostics: original expected output, not a Node golden.
function same(a, b) { if (a !== b) throw new Error('console safety ' + a + ' != ' + b); }
var hits = 0;
var hostile = {
  toString() { hits++; throw 1; }, valueOf() { hits++; throw 2; },
  [Symbol.toPrimitive]() { hits++; throw 3; },
  get x() { hits++; throw 4; }, set y(value) { hits++; }
};
console.log(hostile); console.info('%s %d %i %f', hostile, hostile, hostile, hostile);
console.warn('%o', hostile); console.error('%O', hostile); console.debug(hostile);
var traps = { get() { hits++; throw 5; }, ownKeys() { hits++; throw 6; }, getPrototypeOf() { hits++; throw 7; }, getOwnPropertyDescriptor() { hits++; throw 8; } };
console.log(new Proxy({}, traps), new Proxy(function () {}, traps));
var revoked = Proxy.revocable({}, traps); revoked.revoke(); console.log(revoked.proxy);
var proto = new Proxy({}, traps); console.log(Object.create(proto));
var named = function original() {}; Object.defineProperty(named, 'name', { get() { hits++; throw 9; } }); console.log(named);
var map = new Map([[1, 'one']]); map[Symbol.iterator] = function () { hits++; throw 10; };
var set = new Set([2]); set.values = function () { hits++; throw 11; }; console.log(map, set);
var date = new Date(0); date.toISOString = function () { hits++; throw 12; }; console.log(date);
var circular = {}; circular.self = circular; console.log(circular);
console.log(new ArrayBuffer(3));
var error = new Error('failure', { cause: 1 }); error.stack = 'Error: failure\n    at diagnostic'; error.extra = 2; console.log(error);
var accessorError = new Error('hidden'); accessorError.stack = 'Error: hidden';
Object.defineProperty(accessorError, 'name', { get() { hits++; throw 13; } });
Object.defineProperty(accessorError, 'message', { get() { hits++; throw 14; } }); console.log(accessorError);
var nested = {}; var cursor = nested; for (var i = 0; i < 10000; ++i) cursor = cursor.next = {};
console.log(nested);
console.log({ data: 'x'.repeat(5000) });
console.log({ rope: 'prefix:' + 'r'.repeat(5000) });
console.log(Object('prefix:' + 'b'.repeat(5000)));

var wide = []; for (var i = 0; i < 105; ++i) wide.push(i); console.log(wide);
console.log('%s %d', Symbol('safe'), Symbol('safe'));
var array = [1, 2]; Object.defineProperty(array, '1', {get() { hits++; throw 16; }}); console.log(array);
console.table({ get row() { hits++; throw 17; } });
var oldPush = Array.prototype.push, oldMapEntries = Map.prototype.entries;
Array.prototype.push = function () { hits++; throw 18; }; Map.prototype.entries = function () { hits++; throw 19; };
console.log({ captured: [1, 2] }, map);
Array.prototype.push = oldPush; Map.prototype.entries = oldMapEntries;
console.dir(hostile, { get depth() { hits++; throw 15; } });
same(hits, 0);
console.countReset('missing'); console.timeEnd('missing'); console.time('duplicate'); console.time('duplicate');
if (typeof JAWSM !== 'undefined') {
  void performance; var ticks = 0; JAWSM.setPerformanceClock({now: function () { return ++ticks; }, timeOrigin: 0});
  console.time('clock'); console.timeLog('clock', 'extra'); console.timeEnd('clock');
  console.time('%s'); console.timeLog('%s', 'literal'); console.timeEnd('%s');
}
console.log('safe', hits);
