// Optional chains over private names (obj?.#x, a?.b.#x, obj?.#m()) and over
// super properties (super.method?.()).
function check(actual, expected, label) {
  if (actual !== expected) throw new Error(label + ': ' + String(actual));
}
function expectTypeError(fn, label) {
  try { fn(); } catch (e) {
    if (!(e instanceof TypeError)) throw new Error(label + ': wrong error');
    return;
  }
  throw new Error(label + ': did not throw');
}

var C = class {
  #value = 'test262';
  #method() { return this.#value; }
  static field(obj) { return obj?.#value; }
  static call(obj) { return obj?.#method(); }
  static callOptional(obj) { return obj.#method?.(); }
  static chain(o) { return o?.c.#value; }
};
var c = new C();
check(C.field(c), 'test262', 'field');
check(C.field(null), undefined, 'field null');
check(C.field(undefined), undefined, 'field undefined');
check(C.call(c), 'test262', 'method call');
check(C.call(undefined), undefined, 'method call undefined');
check(C.callOptional(c), 'test262', 'optional call of a private method');
check(C.chain({ c: c }), 'test262', 'chain');
check(C.chain(null), undefined, 'chain null');
expectTypeError(() => C.field({}), 'field on an ordinary object');
expectTypeError(() => C.chain({ c: {} }), 'chain on an ordinary object');

class Base { method() { return this; } }
class Derived extends Base {
  method() { return super.method?.(); }
  missing() { return super.missing?.(); }
  computed() { return super['method']?.(); }
}
var d = new Derived();
check(d.method(), d, 'super method receiver');
check(d.missing(), undefined, 'missing super method');
check(d.computed(), d, 'computed super method receiver');
print('optional chain private and super ok');
