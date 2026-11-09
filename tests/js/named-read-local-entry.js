// Named reads in a unit's small functions call the unit's own read entry
// (src/lookups.rs, `local_read_entry`), which Wasmtime inlines: a compact
// own data property whose shape the site recorded, or a dictionary's own
// data property at the site's entry hint. Everything else must reach the
// runtime's entry with the same answer.
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' !== ' + b); }
function readX(o) { return o.x; }
function readY(o) { return o.y; }

var plain = { x: 1, y: 2 };
for (var r = 0; r < 50; r++) eq(readX(plain), 1, 'plain ' + r);
plain.x = 3; eq(readX(plain), 3, 'write');

// Dictionary: entry hint, then the entry moves after deletes and re-adds.
var dict = { x: 10, y: 20 };
for (var k = 0; k < 64; k++) dict['k' + k] = k;
delete dict.k3;
for (var r = 0; r < 50; r++) { eq(readX(dict), 10, 'dict ' + r); eq(readY(dict), 20, 'dict y ' + r); }
delete dict.x; eq(readX(dict), undefined, 'dict deleted');
dict.x = 11; eq(readX(dict), 11, 'dict re-added');
Object.defineProperty(dict, 'y', { get: function () { return 21; }, configurable: true });
eq(readY(dict), 21, 'dict accessor at hinted entry');
Object.defineProperty(dict, 'y', { value: 22, writable: true, configurable: true });
eq(readY(dict), 22, 'dict data again');
var proto = { x: 30 }; var child = Object.create(proto);
eq(readX(child), 30, 'inherited');
var dictProto = { x: 40 }; for (var k = 0; k < 64; k++) dictProto['p' + k] = k; delete dictProto.p1;
eq(readX(Object.create(dictProto)), 40, 'dictionary prototype');

// Compact: a recorded shape turning accessor, other shapes, primitives.
var a = { x: 5 }, b = { x: 6 };
for (var r = 0; r < 50; r++) eq(readX(a) + readX(b), 11, 'compact ' + r);
Object.defineProperty(b, 'x', { get: function () { return 7; } });
eq(readX(b), 7, 'accessor after record');
eq(readX({ q: 1, x: 8 }), 8, 'other shape');
eq(readX('str'), undefined, 'primitive');
eq(readX([1]), undefined, 'array');
eq(readX(function () {}), undefined, 'function');
String.prototype.x = 9; eq(readX('s'), 9, 'string prototype'); delete String.prototype.x;
if (typeof Proxy === 'function') eq(readX(new Proxy({}, { get: function () { return 12; } })), 12, 'proxy');
var threw = null;
try { readX(undefined); } catch (e) { threw = e; }
eq(threw instanceof TypeError, true, 'undefined receiver throws');
print('named read local entry ok');
