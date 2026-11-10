// Object.assign, object spread and object rest from plain (compact) sources:
// [[Set]] semantics on the target, key order, getters that change the source,
// symbols, index keys, exclusions and independence of the copies.
var out = [];
function keys(o) { return Object.keys(o).join('/'); }

// Plain copies, then the copy and the source change independently.
var src = { id: 1, type: 'a', x: 2, y: 3 };
var a = Object.assign({}, src, { w: 4 });
var b = { ...src, w: 5 };
a.x = 20; delete a.y; b.id = 10; src.type = 'changed';
out.push(keys(a), a.x, a.w, keys(b), b.id, b.type, src.x, src.y, src.type);
var c = { ...src };
c.extra = 1;
out.push(keys(c), keys(src), 'extra' in src);

// A setter on Object.prototype runs instead of defining an own property.
var seen = [];
Object.defineProperty(Object.prototype, 'x', { set: function (v) { seen.push('set ' + v); }, get: function () { return 'inherited'; }, configurable: true });
var t = Object.assign({}, { id: 7, x: 8 });
out.push(keys(t), t.x, seen.join(';'));
// Spread defines (no setter call).
var s2 = { ...{ id: 7, x: 9 } };
out.push(keys(s2), s2.x, seen.length);
delete Object.prototype.x;

// A read-only inherited property makes assign throw, after earlier keys.
var proto = Object.defineProperty({}, 'y', { value: 1, writable: false });
var target = Object.create(proto);
try { Object.assign(target, { a: 1, y: 2, z: 3 }); out.push('no throw'); }
catch (e) { out.push(e instanceof TypeError, keys(target), target.y); }

// Non-extensible and frozen targets.
try { Object.assign(Object.preventExtensions({}), { a: 1 }); out.push('no throw'); }
catch (e) { out.push(e instanceof TypeError); }
var frozen = Object.freeze({ a: 1 });
try { Object.assign(frozen, { a: 2 }); out.push('no throw'); }
catch (e) { out.push(e instanceof TypeError, frozen.a); }

// An own setter on the target.
var log = [];
var withSetter = { set v(n) { log.push(n); } };
Object.assign(withSetter, { v: 1 }, { v: 2 });
out.push(log.join(','), Object.getOwnPropertyDescriptor(withSetter, 'v').set !== undefined);

// Getters on the source run in key order and can change later keys.
var order = [];
var live = { first: 1, get second() { order.push('second'); delete this.third; this.added = 9; return 2; }, third: 3, fourth: 4 };
var copied = Object.assign({}, live);
out.push(keys(copied), order.join(','), copied.second, 'third' in copied, 'added' in copied);
var order2 = [];
var live2 = { first: 1, get second() { order2.push('g'); this.fourth = 40; return 2; }, third: 3, fourth: 4 };
var spread2 = { ...live2 };
out.push(keys(spread2), spread2.fourth, order2.join(','));
// A setter on the target that deletes a later source key.
var source3 = { a: 1, b: 2, c: 3 };
var target3 = { set a(v) { delete source3.b; this._a = v; } };
Object.assign(target3, source3);
out.push(keys(target3), target3._a, 'b' in target3, target3.c);

// Index-like keys come first, symbols last.
var sym = Symbol('s');
var mixed = { b: 1, 2: 'two', a: 2, 1: 'one' };
mixed[sym] = 'symbol';
var m1 = Object.assign({}, mixed), m2 = { ...mixed };
out.push(keys(m1), m1[sym], keys(m2), m2[sym]);
var withSym = { p: 1 };
withSym[sym] = 2;
out.push(Object.assign({}, withSym)[sym], ({ ...withSym })[sym]);

// Rest patterns exclude the named keys, computed and symbol keys too.
var full = { id: 1, type: 'a', x: 2, y: 3, z: 4 };
var { id, type, ...rest } = full;
out.push(id, type, keys(rest));
var k = 'x';
var { [k]: picked, ...rest2 } = full;
out.push(picked, keys(rest2));
var symbolic = { q: 1, r: 2 };
symbolic[sym] = 3;
var { [sym]: sv, ...rest3 } = symbolic;
out.push(sv, keys(rest3), rest3[sym]);
var numeric = { 1: 'a', b: 2, c: 3 };
var { 1: one, ...rest4 } = numeric;
out.push(one, keys(rest4));

// A literal with its own keys, spread in the middle.
var lit = { a: 0, ...{ b: 1, a: 2 }, c: 3 };
out.push(keys(lit), lit.a);
var getterLit = { get a() { return 'g'; }, ...{ a: 1 } };
out.push(getterLit.a, typeof Object.getOwnPropertyDescriptor(getterLit, 'a').get);

// Assigning methods onto a prototype that instances already read.
function P() {}
var inst = new P();
for (var i = 0; i < 3; i++) inst.toString();
Object.assign(P.prototype, { hello: function () { return 'hi'; } });
out.push(inst.hello());
var empty = {};
var child = Object.create(empty);
out.push(child.late);
Object.assign(empty, { late: 'yes' });
out.push(child.late);

// Many keys and repeated use.
var wide = {};
for (var n = 0; n < 20; n++) wide['k' + n] = n;
var total = 0;
for (var r = 0; r < 50; r++) { var w = Object.assign({}, wide); var sp = { ...wide, k3: -1 }; total += w.k19 + sp.k3 + Object.keys(sp).length; }
out.push(total);
print(out.join(','));
