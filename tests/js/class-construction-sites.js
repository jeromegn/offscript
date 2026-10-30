// A `new` of a class through its name remembers the constructor's
// prototype and construction metadata (src/construction.rs). Every other
// constructor reaching the same site, and every constructor whose
// prototype could change, must still construct exactly as before.
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual));
}
const log = [];

// One site, the class binding reassigned between constructions.
let Point = class { constructor(x) { this.x = x; this.target = new.target; } };
const First = Point;
const made = [];
for (let i = 0; i < 4; i++) {
  if (i === 2) Point = class Second { constructor(x) { this.y = x; this.target = new.target; } };
  made.push(new Point(i));
}
check(made.map((p) => Object.getPrototypeOf(p) === (p.target === First ? First.prototype : Point.prototype)).join(), 'true,true,true,true', 'prototype follows the binding');
check(made.map((p) => p.target === First ? 'F' : 'S').join(''), 'FFSS', 'new.target follows the binding');
check(made[3].y + made[1].x, 4, 'constructor bodies');

// Methods added to the prototype later are seen; the prototype property
// itself cannot change.
class Counter { constructor() { this.n = 0; } }
const c1 = new Counter();
Counter.prototype.bump = function () { return ++this.n; };
check(new Counter().bump() + c1.bump(), 2, 'prototype mutation');
let threw = false;
try { Object.defineProperty(Counter, 'prototype', { value: {} }); } catch (e) { threw = e instanceof TypeError; }
check(threw, true, 'prototype is non-configurable');
check(Object.getPrototypeOf(new Counter()), Counter.prototype, 'prototype unchanged');

// A function constructor with a class's name keeps a writable prototype.
function makeFunctionNamedLikeAClass() {
  function Counter() { this.f = 1; }
  const instances = [];
  for (let i = 0; i < 3; i++) {
    if (i === 1) Counter.prototype = { tag: 'replaced' };
    instances.push(new Counter());
  }
  return instances.map((o) => o.tag || 'original').join();
}
check(makeFunctionNamedLikeAClass(), 'original,replaced,replaced', 'function constructor prototype');

// A bound class and a Proxy reached through the same name.
class Shape { constructor(k) { this.k = k; this.target = new.target; } }
let Box = Shape;
const kinds = [];
for (let i = 0; i < 4; i++) {
  if (i === 1) Box = Shape.bind(null, 'bound');
  if (i === 2) Box = new Proxy(Shape, { construct(target, args, newTarget) { log.push('trap'); return Reflect.construct(target, ['proxied'], newTarget); } });
  if (i === 3) Box = Shape;
  const box = new Box('plain');
  kinds.push(box.k + ':' + (Object.getPrototypeOf(box) === Shape.prototype) + ':' + (box.target === Shape));
}
check(kinds.join(' '), 'plain:true:true bound:true:true proxied:true:false plain:true:true', 'bound and proxied constructors');
check(log.splice(0).join(), 'trap', 'construct trap');

// Derived classes, and a base class constructing itself recursively at
// the same site.
class Base { constructor() { this.base = new.target.name; } }
class Derived extends Base { constructor() { super(); this.derived = true; } }
let Either = Base;
const both = [];
for (let i = 0; i < 4; i++) {
  Either = i % 2 ? Derived : Base;
  const value = new Either();
  both.push(value.base + (value.derived ? '+' : '') + (Object.getPrototypeOf(value) === Either.prototype));
}
check(both.join(), 'Basetrue,Derived+true,Basetrue,Derived+true', 'base and derived at one site');
class Tree {
  constructor(depth) {
    this.child = depth > 0 ? new Tree(depth - 1) : null;
    this.target = new.target === Tree;
  }
}
let tree = new Tree(3), nodes = 0;
for (let t = tree; t; t = t.child) { if (t.target && Object.getPrototypeOf(t) === Tree.prototype) nodes++; }
check(nodes, 4, 'recursive construction');

// A class created anew by every call, and a constructor that throws.
function fresh(i) { class Fresh { constructor() { this.i = i; } } return [new Fresh(), Fresh]; }
const [a, A] = fresh(1), [b, B] = fresh(2);
check(Object.getPrototypeOf(a) === A.prototype && Object.getPrototypeOf(b) === B.prototype && A !== B, true, 'per-call classes');
class Fails { constructor(ok) { if (!ok) throw new RangeError('no'); this.ok = ok; } }
let failures = 0;
for (let i = 0; i < 3; i++) { try { new Fails(i === 1); } catch (e) { failures += e instanceof RangeError; } }
check(failures + new Fails(true).ok, 3, 'throwing constructor');

// Built-in constructors under a class's name.
class Map2 {}
const Map2Builtin = Map;
let M = Map2;
const maps = [];
for (let i = 0; i < 3; i++) { M = i === 1 ? Map2Builtin : Map2; maps.push(new M() instanceof Map); }
check(maps.join(), 'false,true,false', 'built-in constructor at a class site');
console.log('class construction sites ok');
