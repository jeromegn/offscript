// Fields initialised with expressions: defined (not assigned) in order, each
// initialiser seeing the fields before it, on every kind of `this`.
function keys(o) { return Object.keys(o).map(function (k) { var v = o[k]; return k + ':' + (typeof v === 'function' ? 'fn ' + v.name : JSON.stringify(v)); }).join(','); }
var id = 0;
function next() { return ++id; }

class Box { items = []; meta = { n: 1 }; id = next(); self = () => this; seen = Object.keys(this).join('+'); }
for (var i = 0; i < 3; i++) { var b = new Box(); console.log(keys(b), b.self() === b, b.items !== new Box().items); }

// Setters and read-only properties on the prototype are not used.
var log = [];
class Guarded { set items(v) { log.push('set'); } }
Object.defineProperty(Guarded.prototype, 'id', { value: 0, writable: false });
class Defined extends Guarded { items = [1]; id = next(); }
for (var i = 0; i < 2; i++) console.log(keys(new Defined()));
console.log(log.length);

// Base constructors returning other objects: plain, array, proxy, frozen.
var traps = [];
var handler = {
  set(t, k, v) { traps.push('set ' + String(k)); t[k] = v; return true; },
  defineProperty(t, k, d) { traps.push('define ' + String(k) + ' ' + d.writable + d.enumerable + d.configurable); return Reflect.defineProperty(t, k, d); },
};
class Returns { constructor(o) { return o; } }
class Exprs extends Returns { a = [0].length; b = next() > 0; }
class Literals extends Returns { a = 1; b = 2; }
[Exprs, Literals].forEach(function (C) {
  for (var round = 0; round < 2; round++) {
    console.log(C.name, keys(new C({ z: 0 })), Array.isArray(new C([])));
    new C(new Proxy({}, handler));
    try { new C(Object.freeze({})); } catch (e) { console.log('frozen', e.constructor.name); }
    try { new C(Object.preventExtensions({ a: 0 })); console.log('non-extensible with a: ok'); } catch (e) { console.log('non-extensible', e.constructor.name); }
  }
});
console.log(traps.join('; '));

// A throwing initialiser: earlier fields stay, later ones never run.
var leaked;
class Throws { a = []; b = next(); c = (() => { leaked = this; throw new Error('boom'); })(); d = next(); }
var before = id;
for (var i = 0; i < 2; i++) { try { new Throws(); } catch (e) { console.log(e.message, Object.keys(leaked).join(',')); } }
console.log(id - before);

// Derived: after super() returns, over the base's own properties.
class Base { constructor() { this.a = 'base'; } }
class Child extends Base { a = this.a + '!'; list = [this.a]; fn = function () {}; arrow = () => 1; }
for (var i = 0; i < 2; i++) console.log(keys(new Child()));

// Non-configurable own property in the way.
class Locked { constructor() { Object.defineProperty(this, 'a', { value: 0, writable: true }); } }
class LockedChild extends Locked { a = []; }
try { new LockedChild(); } catch (e) { console.log(e.constructor.name); }
