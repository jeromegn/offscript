// Map and Set method calls (call-site intrinsics): SameValueZero keys,
// return values, receivers, replaced methods and user methods of the
// same names.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
var m = new Map();
show('set returns map', m.set(-0, 'zero') === m);
show('get +0', m.get(0));
show('keys after -0', [...m.keys()].map(function (k) { return Object.is(k, -0) ? '-0' : k; }));
m.set(NaN, 'nan');
show('get NaN', m.get(0 / 0));
var built = 'ab' + 'c'.repeat(2);
m.set(built, 'string');
show('get equal string', [m.get('abcc'), m.has('abcc'), m.has('abc')]);
var key = {};
m.set(key, 'object');
show('object key', [m.get(key), m.get({}), m.has(key)]);
show('missing', [m.get('nope'), m.has(undefined), m.get(undefined)]);
m.set(undefined, 'u');
show('undefined key', [m.get(undefined), m.has(undefined), m.has(null)]);
show('delete', [m.delete(key), m.delete(key), m.has(key), m.size]);
for (var i = 0; i < 40; i++) m.set(i, i * 2);
show('indexed', [m.get(39), m.get(20), m.has(40), m.size]);
for (var i = 0; i < 40; i += 2) m.delete(i);
show('after deletes', [m.get(39), m.get(20), m.size]);

var s = new Set();
show('add returns set', s.add(1) === s);
s.add('x').add(-0).add(NaN);
show('set has', [s.has(1), s.has('x'), s.has(0), s.has(NaN), s.has(2), s.size]);
show('set delete', [s.delete('x'), s.delete('x'), s.has('x'), [...s].length]);

// Wrong receivers throw as the built-ins do.
var stolen = { has: Map.prototype.has };
try { stolen.has(1); show('plain receiver', 'no error'); } catch (e) { show('plain receiver', e.constructor.name); }
s.has = Map.prototype.has;
try { s.has(1); show('Set receiver for Map has', 'no error'); } catch (e) { show('Set receiver for Map has', e.constructor.name); }
delete s.has;
var mm = new Map([[1, 'one']]);
mm.has = Set.prototype.has;
try { mm.has(1); show('Map receiver for Set has', 'no error'); } catch (e) { show('Map receiver for Set has', e.constructor.name); }
mm.get = function (k) { return 'own ' + k; };
show('own get', mm.get(1));

// Subclasses and replaced prototype methods.
class Counted extends Map {
  set(k, v) { this.sets = (this.sets || 0) + 1; return super.set(k, v); }
}
var c = new Counted();
c.set('a', 1).set('b', 2);
show('subclass', [c.get('a'), c.sets, c.has('b')]);
var originalGet = Map.prototype.get;
Map.prototype.get = function (k) { return 'patched ' + k; };
show('patched get', new Map([[1, 2]]).get(1));
Map.prototype.get = originalGet;
show('restored get', new Map([[1, 2]]).get(1));

// User methods of the same names.
var cache = { store: {}, get: function (k) { return this.store[k]; }, set: function (k, v) { this.store[k] = v; return this; } };
cache.set('k', 5);
show('user object', [cache.get('k'), cache.get('z')]);
class Bag { constructor() { this.items = []; } add(x) { this.items.push(x); return this.items.length; } has(x) { return this.items.indexOf(x) >= 0; } delete(x) { return 'deleted ' + x; } }
var bag = new Bag();
show('user class', [bag.add(3), bag.add(4), bag.has(4), bag.has(5), bag.delete(3)]);
var weak = new WeakMap(); weak.set(key, 'weak');
show('weak', [weak.get(key), weak.has(key), weak.delete(key), weak.has(key)]);
show('string has', ['abc'].map(function (x) { return typeof x.has; }));
