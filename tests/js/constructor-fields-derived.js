// Field runs after super() in derived constructors, runs of field
// initialisers, and constructor stores over fields the initialisers made.
function keys(o) { return Object.keys(o).join(',') + '=' + Object.keys(o).map(function (k) { return String(o[k]); }).join(','); }

class Base { constructor() { this.base = 1; } }
class Derived extends Base { constructor(x, y) { super(); this.x = x; this.y = y; } }
for (var i = 0; i < 3; i++) console.log(keys(new Derived(i, -i)));

// Stores before super() throw a ReferenceError, every time.
class Early extends Base { constructor(x, y) { this.x = x; this.y = y; super(); } }
for (var i = 0; i < 3; i++) { try { new Early(1, 2); console.log('no error'); } catch (e) { console.log(e instanceof ReferenceError); } }

// A base constructor returning another object: the run stores to it.
class Other { constructor(o) { return o; } }
class OnOther extends Other { constructor(o, x, y) { super(o); this.x = x; this.y = y; } }
var targets = [{}, { x: 9 }, Object.freeze({}), [], new Proxy({}, { set(t, k, v) { t[k] = v * 10; return true; } })];
for (var round = 0; round < 2; round++) {
  targets.forEach(function (t, n) {
    var o = n === 2 ? t : (Array.isArray(t) ? [] : (n === 4 ? t : Object.assign({}, t)));
    try { var made = new OnOther(o, n, round); console.log(n, keys(made), Array.isArray(made)); } catch (e) { console.log(n, e.constructor.name); }
  });
}

// Field initialisers, then constructor stores over them.
class Point { x = 0; y = 0; z = 'z'; constructor(x, y) { this.x = x; this.y = y; } }
for (var i = 0; i < 3; i++) console.log(keys(new Point(i, i + 1)));
class Mixed { a = 1; b; constructor(c, a) { this.c = c; this.a = a; this.d = c; } }
for (var i = 0; i < 3; i++) console.log(keys(new Mixed(i, -i)));

// Field definitions ignore prototype setters; stores do not.
var log = [];
class Watched { constructor() {} }
Object.defineProperty(Watched.prototype, 'p', { set(v) { log.push('set ' + v); }, configurable: true });
class Fields extends Watched { p = 1; q = 2; }
class Stores extends Watched { constructor(p, q) { super(); this.p = p; this.q = q; } }
for (var i = 0; i < 3; i++) { console.log(keys(new Fields()), keys(new Stores(i, i))); }
console.log(log.join(' '));

// A setter added to the prototype after the cache was recorded.
class Late { constructor(a, b) { this.a = a; this.b = b; } }
class LateChild extends Late { constructor(a, b) { super(a, b); this.c = a; this.d = b; } }
for (var i = 0; i < 3; i++) console.log(keys(new LateChild(i, 2)));
Object.defineProperty(Late.prototype, 'd', { set(v) { log.push('late ' + v); }, configurable: true });
for (var i = 0; i < 2; i++) console.log(keys(new LateChild(i, 3)));
console.log(log.join(' '));

// Fields over an own non-configurable property throw.
class Locked { constructor() { Object.defineProperty(this, 'a', { value: 0, writable: true }); } }
class LockedFields extends Locked { a = 1; b = 2; }
for (var i = 0; i < 2; i++) { try { new LockedFields(); console.log('no error'); } catch (e) { console.log(e.constructor.name); } }

// A field initialiser reading an earlier field.
class Reads { a = 1; b = 2; c = this.a + this.b; d = 4; e = 5; }
for (var i = 0; i < 2; i++) console.log(keys(new Reads()));
// The same names stored twice: the second run overwrites.
class Twice { a = 0; b = 0; constructor() { this.a = 1; this.b = 2; this.a = 3; } }
for (var i = 0; i < 2; i++) console.log(keys(new Twice()));
