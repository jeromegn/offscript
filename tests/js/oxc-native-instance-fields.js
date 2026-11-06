var fieldEffects = 0;
function eq(a, b) { if (a !== b) throw new Error(a + ' !== ' + b); }
var effects = '';
function make(seed) {
  class Base {
    value = seed;
    #hidden = this.#method();
    #method() { return seed + 1; }
    get #access() { return this.#hidden; }
    set #access(v) { this.#hidden = v; }
    arrow = () => [this, new.target, seed];
    func = function () { return new.target; };
    read() { return this.#access; }
    write(v) { this.#access = v; }
    has(o) { return #hidden in o && #method in o && #access in o; }
    constructor(x = (effects += 'parameter;', seed)) {
      eq(this.value, seed); eq(this.read(), seed + 1); this.x = x;
    }
  }
  class Derived extends Base {
    child = this.value + 10;
    #extra = this.read();
    readExtra() { return this.#extra; }
    constructor() { super(); eq(this.child, seed + 10); }
  }
  class DefaultDerived extends Derived { child2 = this.child + 1; }
  class DefaultBase { value = seed; }
  var a = new Base(), b = new Derived(), c = new DefaultDerived();
  eq(c.child2, seed + 11); eq(c.readExtra(), seed + 1);
  eq(new DefaultBase().value, seed);
  eq(a.arrow()[0], a); eq(a.arrow()[1], undefined); eq(a.arrow()[2], seed);
  eq(a.arrow.name, 'arrow'); eq(a.func.name, 'func');
  eq(a.has(a), true); eq(a.has({}), false);
  a.write(42); eq(a.read(), 42); eq(b.read(), seed + 1);
  eq(Object.keys(a).join(','), 'value,arrow,func,x');
  var threw = false;
  try { Base(); } catch (e) { threw = e instanceof TypeError; }
  eq(threw, true);
  return Base;
}
for (var i = 0; i < 5; i++) make(i);
eq(effects, 'parameter;'.repeat(15));
print('oxc instance fields ok');
// An unbranded inner class must not inherit its enclosing private descriptors.
function nested() {
  class Outer {
    #method() { return 1; }
    make() { return class { x = 2; }; }
    has(o) { return #method in o; }
  }
  var o = new Outer(), Inner = o.make(), i = new Inner();
  eq(i.x, 2); eq(o.has(i), false);
}
for (var pass = 0; pass < 4; pass++) nested();
function timing() {
  var steps = '', escaped;
  class Parent {
    set x(v) { throw new Error('inherited setter'); }
    get inherited() { return 17; }
    constructor() { return {}; }
  }
  class Child extends Parent {
    #method() { return 9; }
    x = (steps += 'field;', this.#method());
    inherited = super.inherited;
    target = new.target;
    inner = class { value = 4; };
    constructor(x = (steps += 'parameter;', 0)) {
      super(); steps += 'body;'; escaped = this;
    }
  }
  var c = new Child();
  eq(c.x, 9); eq(c.inherited, 17); eq(c.target, undefined);
  eq(c.inner.name, 'inner'); eq(new c.inner().value, 4);
  eq(steps, 'parameter;field;body;'); eq(escaped, c);
  eq(Object.getOwnPropertyDescriptor(c, 'x').enumerable, true);
  class DefaultChild extends Parent { target = new.target; x = 23; }
  class Grandchild extends DefaultChild {}
  var g = new Grandchild(); eq(g.x, 23); eq(g.target, undefined);
  fieldEffects = 0;
  class Throws { value = (++fieldEffects, (() => { throw 42; })()); }
  try { Throws(); } catch (e) { eq(e instanceof TypeError, true); }
  eq(fieldEffects, 0);
  try { new Throws(); } catch (e) { eq(e, 42); }
  eq(fieldEffects, 1);
}
for (var pass = 0; pass < 4; pass++) timing();
function unicodeNames() {
  class C { '\u00e9' = function () {}; '\u03a9' = class {}; }
  var o = new C(); eq(o['\u00e9'].name, '\u00e9'); eq(o['\u03a9'].name, '\u03a9');
}
for (var pass = 0; pass < 4; pass++) unicodeNames();
