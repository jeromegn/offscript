// Dictionary-mode objects (docs/object-model.md, "Dictionary index"): lookups
// through the hash index, deleted entries, compaction, order and reflection.
function show(label, value) { console.log(label + ': ' + value); }

// Order: integer-like keys first, then insertion order, across deletes and re-adds.
var d = {};
for (var i = 0; i < 40; i++) d['k' + i] = i;
d[5] = 'five'; d[1] = 'one';
for (var i = 0; i < 40; i += 3) delete d['k' + i];
d.k0 = 'again';
show('keys', Object.keys(d).join(','));
show('json', JSON.stringify(d));
show('lookups', ['k0' in d, 'k3' in d, 'k4' in d, d.hasOwnProperty('k7'), d.hasOwnProperty('k3'), d.k7, d.k3, d[5]].join(','));

// for-in: properties deleted before they are reached are skipped, added ones may not be visited.
var seen = [];
for (var k in d) { seen.push(k); if (k === 'k2') { delete d.k4; delete d.k5; d.zz = 1; } }
show('for-in', seen.join(','));

// Many deletions compact the entries; order and lookups survive.
var e = {};
for (var i = 0; i < 1000; i++) e['x' + i] = i;
for (var i = 0; i < 1000; i++) if (i % 10) delete e['x' + i];
show('compacted', [Object.keys(e).length, Object.keys(e).slice(0, 5).join('/'), e.x990, e.x991, 'x500' in e, 'x501' in e].join(','));
for (var i = 0; i < 100; i++) e['y' + i] = i;
show('appended', [Object.keys(e).length, Object.keys(e).slice(95, 105).join('/')].join(','));

// The same key deleted and added again many times.
var c = {};
for (var i = 0; i < 100; i++) c['c' + i] = i;
for (var i = 0; i < 5000; i++) { c.again = i; delete c.again; c['r' + (i % 7)] = i; delete c['r' + ((i + 3) % 7)]; }
show('cycles', [Object.keys(c).length, c.again, 'again' in c, Object.keys(c).slice(98).join('/')].join(','));

// Attributes, accessors and integrity on dictionaries with deleted entries.
var f = {};
for (var i = 0; i < 20; i++) Object.defineProperty(f, 'p' + i, { value: i, enumerable: i % 2 == 0, configurable: true, writable: true });
for (var i = 0; i < 20; i += 4) delete f['p' + i];
show('names', Object.getOwnPropertyNames(f).join(','));
show('enumerable', Object.keys(f).join(','));
Object.defineProperty(f, 'acc', { get: function () { return this.p1 * 10; }, enumerable: true, configurable: true });
show('getter', f.acc);
Object.freeze(f);
show('frozen', [Object.isFrozen(f), Object.isSealed(f), f.p1, f.p2, Object.getOwnPropertyDescriptor(f, 'p2').writable].join(','));
var g = {};
for (var i = 0; i < 30; i++) g['q' + i] = i;
for (var i = 0; i < 30; i += 2) delete g['q' + i];
Object.seal(g);
show('sealed', [Object.isSealed(g), Object.isFrozen(g), delete g.q1, g.q1].join(','));

// Copies and spreads.
var h = {};
for (var i = 0; i < 30; i++) h['r' + i] = { value: i, enumerable: true };
for (var i = 0; i < 30; i += 2) delete h['r' + i];
show('defineProperties', Object.keys(Object.defineProperties({}, h)).join(','));
show('assign', [Object.assign({}, g).q5, JSON.stringify(Object.entries(g).slice(0, 3)), Object.values(g).slice(0, 3).join('/')].join(','));
var { k1, ...rest } = d;
show('rest', [k1, Object.keys(rest).length, JSON.stringify({ ...g }).length].join(','));

// An Array's named properties and length truncation.
var a = [1, 2, 3, 4, 5];
for (var i = 0; i < 20; i++) a['n' + i] = i;
for (var i = 0; i < 20; i += 2) delete a['n' + i];
a[100] = 7; a.length = 3;
show('array', [a.length, Object.keys(a).join('/')].join(','));

// A function's own properties.
function F() {}
for (var i = 0; i < 20; i++) F['s' + i] = i;
for (var i = 0; i < 20; i += 2) delete F['s' + i];
show('function', [Object.keys(F).join('/'), new F() instanceof F].join(','));

// A table keyed by ids, as a cache with eviction.
var m = Object.create(null);
for (var i = 0; i < 5000; i++) { m['id' + i] = i; if (i >= 100) delete m['id' + (i - 100)]; }
show('table', [Object.keys(m).length, m.id4999, m.id4899, m.id4900, m.id50, Object.keys(m)[0]].join(','));

// Symbols next to many string keys.
var s = {}, sym = Symbol('s');
for (var i = 0; i < 40; i++) s['t' + i] = i;
s[sym] = 'sym';
delete s.t3;
show('symbols', [s[sym], Object.getOwnPropertySymbols(s).length, Reflect.ownKeys(s).length, s.t39].join(','));

// A Proxy over a dictionary target.
var target = {};
for (var i = 0; i < 30; i++) target['u' + i] = i;
delete target.u10;
var p = new Proxy(target, {});
show('proxy', [p.u11, 'u10' in p, Object.keys(p).length, p.hasOwnProperty('u29')].join(','));

// Inherited lookups through dictionary prototypes.
var proto = {};
for (var i = 0; i < 30; i++) proto['v' + i] = i;
var child = Object.create(proto);
child.own = 1;
delete proto.v5;
show('inherited', [child.v4, child.v5, 'v5' in child, 'v6' in child, child.hasOwnProperty('v6')].join(','));

// JSON with large objects and duplicate keys.
var parsed = JSON.parse('{' + Array.from({ length: 80 }, function (_, i) { return '"j' + (i % 70) + '":' + i; }).join(',') + '}');
delete parsed.j3;
show('json-large', [Object.keys(parsed).length, parsed.j0, parsed.j69, parsed.j3, Object.keys(parsed)[3]].join(','));

// instanceof with ordinary functions, classes, bound functions and @@hasInstance.
function A() {}
function B() {}
B.prototype = Object.create(A.prototype);
class K1 {}
class K2 extends K1 {}
var b = new B(), k2 = new K2();
show('instanceof', [b instanceof A, b instanceof B, k2 instanceof K1, k2 instanceof A, [] instanceof Object, A.bind(null) instanceof Function, b instanceof A.bind(null)].join(','));
class H { static [Symbol.hasInstance](x) { return x === 1; } }
show('hasInstance', [1 instanceof H, b instanceof H].join(','));
function NP() {}
NP.prototype = 3;
try { b instanceof NP; show('non-object prototype', 'no error'); } catch (error) { show('non-object prototype', error.constructor.name); }
var trapped = new Proxy(b, { getPrototypeOf: function () { show('trap', 'getPrototypeOf'); return A.prototype; } });
show('proxy instanceof', trapped instanceof A);

// Methods of Maps, Sets, Dates, RegExps and Errors through one read site, as
// their own properties change.
function readGet(receiver) { return receiver.get; }
function callGet(receiver) { return receiver.get(1); }
var map = new Map([[1, 2]]), total = 0;
for (var i = 0; i < 3; i++) total += callGet(map);
map.get = function () { return 10; };
total += callGet(map);
delete map.get;
total += callGet(map);
Map.prototype.extra = function () { return 100; };
total += map.extra();
delete Map.prototype.extra;
show('map methods', [total, typeof map.extra, readGet(map) === Map.prototype.get, readGet(new WeakMap()) === WeakMap.prototype.get, readGet({ get: 1 })].join(','));
function readFlags(receiver) { return receiver.global + ':' + receiver.source; }
show('other receivers', [new Date(0).getTime(), readFlags(/a/g), readFlags(/b/), new Error('x').message, new Set([1]).has(1), new Boolean(true).valueOf(), Object(1).toFixed(1)].join(','));
var seenObjects = new WeakSet();
for (var i = 0; i < 3; i++) seenObjects.add(d);
show('weak set', [seenObjects.has(d), seenObjects.has(e)].join(','));
