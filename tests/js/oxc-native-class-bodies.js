function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
function throws(f, type) { try { f(); } catch (e) { eq(e instanceof type, true); return; } throw new Error('expected throw'); }
var events = '';
class Base {
  field = (events += 'f', 10);
  constructor(a = (events += 'p', 2)) { this.a = a; events += 'c'; }
  method(n) { return this.a + n; }
  get value() { return this.a; }
  set value(n) { this.a = n; }
}
class Child extends Base {
  method(n) { return super.method(n) + super.value; }
  get value() { return super.value + 1; }
  set value(n) { super.value = n + 1; }
  computed(key) { return super[key]; }
  computedCall(key, n) { return super[key](n); }
  update() { return super.value++; }
  computedUpdate() { return ++super['value']; }
  nested(n) { return (() => super.method(n))(); }
}
class ExplicitChild extends Base {
  own = (events += 'd', 12);
  constructor(a = (events += 'q', 4)) { events += 'b'; super(a); events += 'a'; this.extra = 7; this.target = new.target; }
}
class EarlyThis extends Base { constructor() { this.a = 1; super(); } }
class Twice extends Base { constructor() { super(1); super(2); } }
class NoSuper extends Base { constructor() {} }
class BadReturn extends Base { constructor() { return 3; } }
class GoodReturn extends Base { constructor(value) { return value; } }
class ParamThis extends Base { constructor(a = this) { super(a); } }
class NoFields { constructor(a = 3) { this.a = a; } }
class Strict { constructor() { missingClassBinding = 1; } }
class Private {
  #x = 2;
  #method(n) { return this.#x + n; }
  constructor(n = 3) { this.#x = n; }
  get value() { return this.#x; }
  set value(n) { this.#x = n; }
  update() { return this.#x++; }
  call(n) { return this.#method(n); }
  has(other) { return #x in other; }
  closure() { return () => this.#x; }
}
class StaticPrivate {
  static #x = 10;
  static get() { return this.#x; }
  static set(n) { this.#x = n; }
}
for (var i = 0; i < 4; i++) {
  var p = new Private(4); eq(p.value, 4); eq(p.update(), 4); eq(p.call(2), 7);
  p.value = 8; eq(p.closure()(), 8); eq(p.has(p), true); eq(p.has({}), false);
  throws(() => p.call.call({}), TypeError); StaticPrivate.set(11); eq(StaticPrivate.get(), 11);
  events = ''; var d = new ExplicitChild(); eq(events, 'qbfcda'); eq(d.a, 4); eq(d.own, 12); eq(d.extra, 7); eq(d.target, ExplicitChild);
  throws(() => new EarlyThis(), ReferenceError); throws(() => new Twice(), ReferenceError);
  throws(() => new NoSuper(), ReferenceError); throws(() => new BadReturn(), TypeError);
  throws(() => new ParamThis(), ReferenceError); var returned = {}; eq(new GoodReturn(returned), returned);
  events = ''; var b = new Base(); eq(events, 'fpc'); eq(b.field, 10); eq(b.a, 2);
  eq(new NoFields().a, 3); throws(() => Base(), TypeError); throws(() => new Strict(), ReferenceError);
  events = ''; var c = new Child(5); eq(events, 'fc'); eq(c.method(2), 12); eq(c.value, 6);
  c.value = 8; eq(c.a, 9); eq(c.computed('value'), 9); eq(c.computedCall('method', 2), 11);
  eq(c.update(), 9); eq(c.a, 10); eq(c.computedUpdate(), 11); eq(c.a, 11); eq(c.nested(2), 13);
  var target = {a: 20}; eq(c.method.call(target, 1), 41); c.value = 2; eq(c.value, 4);
}
print('oxc native class bodies ok');
