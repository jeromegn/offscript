// Repeat through both sides of threshold 2. Class creation remains an island;
// super method bodies must retain their home object after native promotion.
function check(value, expected) {
  if (value !== expected) throw new Error(value + ' !== ' + expected);
}
var events = [];
var symbol = Symbol('key');
var parent = {
  get value() { return this.n + 1; },
  set value(v) { this.n = v + 2; },
  method(x) { return this.n + x; },
  [symbol](x) { return this.n * x; }
};
var alternate = { value: 99, method(x) { return this.n - x; } };
var object = {
  __proto__: parent,
  n: 4,
  read() { return super.value; },
  computed(key) { return super[key]; },
  call(x) { return super.method(x); },
  grouped(x) { return (super.method)(x); },
  optional(x) { return super.method?.(x); },
  symbolCall(x) { return super[symbol](...x); },
  write(v) { return super.value = v; },
  compound(v) { return super.value += v; },
  update() { return super.value++; },
  computedWrite(key, v) { return super[key] = v; },
  computedCompound(key, v) { return super[key] += v; },
  rebound(v) { return super.method(v); },
  // GetSuperBase is captured before RHS side effects; key conversion occurs
  // before RHS for read/modify/write, and after RHS for simple assignment.
  order(key, rhs) { return super[key] = rhs(); },
  compoundOrder(key, rhs) { return super[key] += rhs(); },
  expressionOrder(v) { return super[(Object.setPrototypeOf(object, alternate), 'value')] = v; },
  expressionRead() { return super[(Object.setPrototypeOf(object, alternate), 'value')]; },
  factory() { return function() { return object.read(); }; }
};
function rhs() { events.push('rhs'); Object.setPrototypeOf(object, alternate); return 3; }
var key = { toString() { events.push('key'); return 'value'; } };
for (var i = 0; i < 4; ++i) {
  Object.setPrototypeOf(object, parent); object.n = 4;
  check(object.read(), 5); check(object.computed('value'), 5);
  check(object.call(3), 7); check(object.grouped(3), 7); check(object.optional(3), 7);
  check(object.symbolCall([3]), 12); check(object.rebound.call({n: 10}, 2), 12);
  check(object.write(8), 8); check(object.n, 10);
  check(object.compound(4), 15); check(object.n, 17);
  check(object.update(), 18); check(object.n, 21);
  check(object.computedWrite('value', 2), 2); check(object.n, 4);
  check(object.computedCompound('value', 3), 8); check(object.n, 10);
  events = []; check(object.order(key, rhs), 3); check(object.n, 5);
  check(events.join(','), 'rhs,key'); check(object.read(), 99);
  Object.setPrototypeOf(object, parent); object.n = 4;
  events = []; check(object.compoundOrder(key, rhs), 8); check(object.n, 10);
  check(events.join(','), 'key,rhs');
  Object.setPrototypeOf(object, parent); check(object.factory()(), 11);
  object.n = 4;
  check(object.expressionRead(), 99);
  Object.setPrototypeOf(object, parent);
  check(object.expressionOrder(12), 12); check(object.value, 12); check(object.n, 4);
  delete object.value;
}
function define(value) {
  class Base {
    constructor(v) { this.n = v; }
    get value() { return this.n + 1; }
    method(v) { return this.n + v; }
    static method(v) { return this.n + v; }
  }
  Base.n = 100;
  class Derived extends Base {
    #private = value;
    field = this.n + 2;
    static n = 200;
    static { this.ready = true; }
    constructor(v) { super(v); this.after = this.field; }
    method(v) { return super.method(v) + super.value; }
    static method(v) { return super.method(v) + 1; }
    get privateValue() { return this.#private; }
    get superValue() { return super.value; }
    set superValue(v) { super.other = v; }
    computed(v) { return super['method'](v); }
  }
  return Derived;
}
for (var j = 0; j < 4; ++j) {
  var C = define(j); var c = new C(3);
  check(c.method(5), 12); check(C.method(5), 206); check(C.ready, true);
  check(c.computed(2), 5); check(c.superValue, 4);
  c.superValue = 9; check(c.other, 9);
  check(c.field, 5); check(c.after, 5); check(c.privateValue, j);
  try { C(); throw 0; } catch (e) { check(e instanceof TypeError, true); }
}
print('tier0 class super ok');
