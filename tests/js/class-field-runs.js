// Runs of class fields with literal or no initialisers: defined, not
// assigned, in order with the other fields, on each kind of `this`.
function keys(o) { return Object.keys(o).map(function (k) { return k + ':' + String(o[k]); }).join(','); }

class P { a = 1; b; c = 'c'; d = -2; e = null; f = true; }
for (var i = 0; i < 3; i++) console.log(keys(new P()));

// Each instance has its own values.
var p1 = new P(), p2 = new P();
p1.a = 10;
console.log(p1.a, p2.a);

// Definitions do not call setters on the prototype chain.
var log = [];
class WithSetter { set x(v) { log.push('set ' + v); } }
class Defines extends WithSetter { x = 1; y = 2; }
for (var i = 0; i < 3; i++) console.log(keys(new Defines()), Object.getOwnPropertyDescriptor(new Defines(), 'x').writable);
console.log(log.length);

// Non-writable inherited property: still defined.
class ReadOnlyBase {}
Object.defineProperty(ReadOnlyBase.prototype, 'y', { value: 0, writable: false });
class OverReadOnly extends ReadOnlyBase { y = 5; z = 6; }
for (var i = 0; i < 2; i++) console.log(keys(new OverReadOnly()));

// Mixed with computed, private and expression fields, in order.
var counter = 0;
var name = 'k';
class Mixed {
  a = 1;
  [name + '1'] = 2;
  b = 3;
  #p = 4;
  c = this.a + this.b;
  d = 5;
  e = ++counter;
  get p() { return this.#p; }
}
for (var i = 0; i < 3; i++) { var m = new Mixed(); console.log(keys(m), m.p); }

// Derived classes define after super() returns, over what the base made.
class Base { constructor() { this.a = 'base'; this.z = 'z'; } }
class Child extends Base { a = 1; b = 2; constructor() { super(); this.c = this.a; } }
for (var i = 0; i < 3; i++) console.log(keys(new Child()));

// A base constructor returning another object: fields go on that object.
class Returns { constructor(o) { return o; } }
class OnReturned extends Returns { a = 1; b = 2; }
var targets = [{}, { a: 0 }, [], Object.preventExtensions({}), Object.freeze({ a: 0 }), Object.seal({ a: 0 })];
for (var round = 0; round < 2; round++) {
  targets.forEach(function (t, n) {
    var o = n >= 3 ? t : (Array.isArray(t) ? [] : Object.assign({}, t));
    try { var made = new OnReturned(o); console.log(n, keys(made), Array.isArray(made)); } catch (e) { console.log(n, e.constructor.name); }
  });
}
// An own non-configurable property in the way throws.
class Locked { constructor() { Object.defineProperty(this, 'b', { value: 0, writable: true }); } }
class LockedFields extends Locked { a = 1; b = 2; c = 3; }
for (var i = 0; i < 2; i++) { try { new LockedFields(); console.log('no error'); } catch (e) { console.log(e.constructor.name); } }

// A throwing initialiser after a run: the run's fields are defined, the rest not.
var leaked;
class Throws { a = 1; b = 2; c = (() => { leaked = this; throw new Error('boom'); })(); d = 4; }
for (var i = 0; i < 2; i++) { try { new Throws(); } catch (e) { console.log(e.message, keys(leaked)); } }

// Constructor stores over the fields.
class Point { x = 0; y = 0; z = 0; constructor(x, y) { this.x = x; this.y = y; } }
for (var i = 0; i < 3; i++) console.log(keys(new Point(i, -i)));

// Duplicate names: the last one wins, in the first one's position.
class Dup { a = 1; b = 2; a = 3; }
for (var i = 0; i < 2; i++) console.log(keys(new Dup()));

// Two classes from one definition share nothing.
function make(v) { return class { a = v === 1 ? 1 : 2; b = 'b'; }; }
var C1 = make(1), C2 = make(2);
console.log(keys(new C1()), keys(new C2()), keys(new C1()));
