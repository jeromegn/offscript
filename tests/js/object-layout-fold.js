// Ordinary objects hold their own property map (docs/object-model.md,
// "Folded maps"): identity hashes, extensibility, symbols, exotic internal
// slots, cloning and the shapes' key filters must behave as before.
var log = [];
function show(label, value) { log.push(label + ': ' + value); }

// Map/Set identity of objects (the map's identity field is the object's).
var a = {x: 1}, b = {x: 1};
var m = new Map([[a, 'a'], [b, 'b']]);
show('map', m.get(a) + m.get(b) + m.size);
var s = new Set([a, b, a]);
show('set', s.size + ' ' + s.has(b));
var w = new WeakMap(); w.set(a, 7); show('weak', w.get(a) + ' ' + w.has(b));
Object.preventExtensions(a);
a.y = 2;
show('non-extensible', Object.isExtensible(a) + ' ' + a.y + ' ' + m.get(a) + ' ' + w.get(a));
var f = Object.freeze({p: 1, q: 2});
f.p = 3; show('frozen', f.p + ' ' + Object.isFrozen(f) + ' ' + JSON.stringify(Object.getOwnPropertyDescriptor(f, 'q')));
var sealed = Object.seal({r: 1}); delete sealed.r; sealed.r = 5; show('sealed', sealed.r + ' ' + Object.isSealed(sealed));

// Symbols, getters, deletion and order (integer-like keys first).
var sym = Symbol('k');
var o = {b: 1, 2: 'two', a: 2, 1: 'one'};
o[sym] = 's'; o.c = 3; delete o.b; o.b = 4;
Object.defineProperty(o, 'g', { get: function () { return 'got'; }, enumerable: true, configurable: true });
show('order', Object.keys(o).join(','));
show('own keys', Reflect.ownKeys(o).map(String).join(','));
show('values', o.g + ' ' + o[sym] + ' ' + JSON.stringify(o));
var seen = [];
for (var k in o) { seen.push(k); if (k === '2') delete o.c; }
show('for-in with deletion', seen.join(','));

// Objects with internal slots keep them.
var d = new Date(86400000), re = /a+/g, str = new String('abc'), num = new Number(5);
show('exotic', d.getTime() + ' ' + re.exec('caaab')[0] + ' ' + re.lastIndex + ' ' + str.length + ' ' + str[1] + ' ' + (num + 1));
var p = new Proxy({t: 1}, { get: function (t, k) { return k === 't' ? 'trapped' : t[k]; } });
show('proxy', p.t + ' ' + ('t' in p));
function args() { return arguments; }
var ar = args(1, 2); ar.extra = 3;
show('arguments', ar.length + ' ' + ar[1] + ' ' + ar.extra + ' ' + Object.keys(ar).join(','));
var ta = new Uint8Array([1, 2, 3]);
show('typed array', ta.length + ' ' + Object.keys(ta).join(','));
Object.defineProperty(ta, 'foo', { value: 1 });
show('typed array own', ta.length + ' ' + ta.foo);
class Sub extends Uint8Array {}
var sub = new Sub(4);
show('typed subclass', sub.length + ' ' + (sub instanceof Uint8Array));

// Copies: spread and assign.
var src = {x: 1, y: {z: 2}};
var spread = {...src, w: 3};
var assigned = Object.assign({}, src);
show('copies', JSON.stringify(spread) + ' ' + JSON.stringify(assigned) + ' ' + (assigned.y === src.y));

// Prototypes: null prototypes, setPrototypeOf, shadowing.
var bare = Object.create(null); bare.k = 1;
show('null prototype', Object.getPrototypeOf(bare) + ' ' + bare.k + ' ' + ('toString' in bare));
var base = {inherited: 'base'}, child = Object.create(base);
show('inherited', child.inherited + ' ' + child.hasOwnProperty('inherited'));
child.inherited = 'own'; Object.setPrototypeOf(child, {inherited: 'other', more: 1});
show('shadow', child.inherited + ' ' + child.more);

// Misses on compact objects of many shapes: the shape's key filter.
var shapes = [];
for (var i = 0; i < 40; i++) {
  var e = {};
  for (var j = 0; j <= i % 20; j++) e['k' + j] = j;
  shapes.push(e);
}
var hits = 0, misses = 0;
for (var i = 0; i < shapes.length; i++) {
  for (var j = 0; j < 25; j++) { if (('k' + j) in shapes[i]) hits++; else misses++; }
  if (shapes[i].k19 !== undefined) hits += 100;
}
show('filters', hits + ' ' + misses);
var big = {};
for (var i = 0; i < 70; i++) big['n' + i] = i;
show('wide', big.n0 + big.n69 + ' ' + ('n70' in big) + ' ' + Object.keys(big).length);
console.log(log.join('\n'));
