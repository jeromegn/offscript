// Creating an arrow must not cost its creator the plain-call path, and
// super must still find the home object wherever an arrow can read it.
function check(a, b, label) { if (a !== b) throw new Error(label + ': ' + String(a)); }

// Ordinary creators, strict and sloppy, with this and a throw.
function creator(xs, k) { return xs.map(x => x + k); }
function strictThis() { 'use strict'; return (() => this)(); }
function sloppyThis() { return (() => this)(); }
function thrower(x) { const f = () => { throw new RangeError('r' + x); }; return f(); }
for (let i = 0; i < 3000; i++) {
  check(creator([1, 2], i)[1], i + 2, 'map');
  check(strictThis(), undefined, 'strict missing receiver');
  check(strictThis.call(5), 5, 'strict primitive receiver');
  check(sloppyThis(), globalThis, 'sloppy missing receiver');
  check(typeof sloppyThis.call(5), 'object', 'sloppy boxed receiver');
  try { thrower(i); check(0, 1, 'no throw'); } catch (e) { check(e.message, 'r' + i, 'throw'); }
}

// super through nested arrows, called later from another method's frame.
const base = { name() { return 'base:' + this.id; } };
const other = { __proto__: { name() { return 'WRONG'; } }, run(f) { return super.name() + '|' + f(); } };
const o = {
  __proto__: base, id: 1,
  plain() { return [1].map(x => x + this.id)[0]; },
  nested() { const unrelated = () => 1; return () => () => super.name() + unrelated(); },
  set(v) { (() => { super.stored = v; })(); return this.stored; },
  async later() { const f = async () => { await 0; return super.name(); }; await 0; return f(); },
  *gen() { yield (() => super.name())(); },
};
for (let i = 0; i < 3000; i++) {
  check(o.plain(), 2, 'super-free method');
  check(other.run(o.nested()()), 'WRONG|base:11', 'nested arrow super');
}
check(o.set(7), 7, 'super set');
check(o.gen().next().value, 'base:1', 'generator super');

class A { hi() { return 'A' + this.n; } static s() { return 'As'; } }
class B extends A {
  constructor() { super(); this.n = 3; }
  field = () => super.hi();
  static label = (() => super.s())();
}
check(new B().field(), 'A3', 'field arrow super');
check(B.label, 'As', 'static initializer arrow super');

// These two forms need the dynamic compiler, which the standalone
// script backend doesn't include. Exercise them when it is installed.
if (typeof eval === 'function') {
  const evaluate = eval;
  check(evaluate(`(() => {
    class Parent { name() { return 'parent'; } }
    class Child extends Parent {
      constructor() { const init = () => super(); init(); }
      read() { return () => eval('super.name()'); }
    }
    return new Child().read()();
  })()`), 'parent', 'eval and constructor super');
}

// arguments and new.target still come from the creator.
function lexical() { return (() => arguments.length + ':' + (new.target === lexical))(); }
check(lexical(1, 2), '2:false', 'lexical arguments');

// One level per call, given back after the overflow is caught.
function deep(n) { return (() => deep(n + 1))(); }
for (let i = 0; i < 3; i++) {
  let caught; try { deep(0); } catch (e) { caught = e; }
  check(caught instanceof RangeError, true, 'overflow');
  check(creator([1], 1)[0], 2, 'budget restored');
}

o.later().then(v => { check(v, 'base:1', 'async arrow super'); console.log('arrow home objects ok'); });
