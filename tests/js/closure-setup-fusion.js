// A closure's allocation and setup are one step in compiled code. Every
// property that the separate steps gave it must stay, in promoted code too.
function check(a, b, label) {
  if (!Object.is(a, b)) throw new Error(label + ': ' + String(a) + ' instead of ' + String(b));
}
function throws(type, f, label) {
  try { f(); } catch (e) { check(e instanceof type, true, label); return; }
  throw new Error(label + ': did not throw');
}
function plain(f, name, length, label) {
  check(f.name, name, label + ' name');
  check(f.length, length, label + ' length');
  check('prototype' in f, false, label + ' prototype');
  check(Object.getOwnPropertyNames(f).join(), 'length,name', label + ' own properties');
  throws(TypeError, () => new f(), label + ' construct');
  throws(TypeError, () => Reflect.construct(Object, [], f), label + ' new.target');
}

// Arrows: identity, captures and the creator's receiver.
function arrows(n) {
  let count = n;
  const add = (a, b = 1) => (count += a + b, this);
  const read = () => count;
  return [add, read];
}
function strictArrow() { 'use strict'; return () => this; }
function sloppyArrow() { return () => this; }
function nested() { return () => () => () => this; }
function branch(flag) { return flag ? () => 1 : x => x; }
function guarded(f) { try { return [1].map(v => f(v))[0]; } catch (e) { return (() => e.message)(); } }

// Methods and accessors, which are not arrows but have no prototype either.
function literal(n) {
  return { method(a) { return n + a + this.k; }, get value() { return n; }, set value(v) { n = v; }, ['c' + n](x, y) {}, k: 1 };
}
function klass(n) {
  return class Named { method(a) { return [n, a, this.k]; } static make() { return new this(); } get g() { return n; } k = n; f = () => this.k; };
}
// Functions that keep their prototype and [[Construct]], or only the former.
function others() {
  return [function named(a) { this.a = a; }, { *gen() { yield 1; } }.gen, async function later() {}, async a => a, async function* both() {}];
}

const base = { name() { return 'base:' + this.id; } };
const home = {
  __proto__: base, id: 1,
  arrow() { return () => super.name(); },
  deep() { return () => { const unrelated = () => 2; return () => super.name() + unrelated(); }; },
  async later() { await 0; const f = () => super.name() + this.id; await 0; return f(); },
};
class Derived extends Array {
  constructor(n) { const init = () => super(n); init(); this.get = () => this; this.target = () => new.target; }
}
function lexical() { return () => arguments.length + ':' + (new.target === lexical); }

for (let i = 0; i < 4000; i++) {
  const [add, read] = arrows.call(home, i), [other] = arrows.call(base, i);
  check(add === other, false, 'identity');
  check(add.call(base, 2), home, 'arrow receiver');
  check(other(5), base, 'other receiver');
  check(read(), i + 3, 'captured binding');
  check(strictArrow.call(5).call(6), 5, 'strict receiver');
  check(strictArrow()(), undefined, 'missing strict receiver');
  check(sloppyArrow()(), globalThis, 'missing sloppy receiver');
  check(nested.call(home)()()(), home, 'nested receiver');
  check(branch(i & 1)(i), i & 1 ? 1 : i, 'branch');
  check(guarded(v => { if (i & 1) throw new Error('e' + v); return v; }), i & 1 ? 'e1' : 1, 'handler');

  const o = literal(i);
  check(o.method(2), i + 3, 'method');
  o.value = 7;
  check(o.value, 7, 'accessors');
  const C = klass(i), c = C.make();
  check(c.method(2).join(), [i, 2, i].join(), 'class method');
  check(c.f.call(null), i, 'field arrow');

  check(home.arrow().call(base), 'base:1', 'arrow home object');
  check(home.deep()()(), 'base:12', 'deep home object');
  const d = new Derived(2);
  check(d.get.call(null), d, 'derived receiver');
  check(d.target(), Derived, 'derived new.target');
  check(lexical(1, 2)() + new (function () { this.f = lexical(); })().f(), '2:false0:false', 'lexical');

  // Reflection materializes properties: check it across the promotion, too.
  if (i % 500 === 0 || i === 3999) {
    plain(add, 'add', 1, 'arrow');
    plain(read, 'read', 0, 'getter arrow');
    plain(branch(0), '', 1, 'anonymous arrow');
    plain(o.method, 'method', 1, 'method');
    plain(o['c' + i], 'c' + i, 2, 'computed method');
    plain(Object.getOwnPropertyDescriptor(o, 'value').get, 'get value', 0, 'getter');
    plain(Object.getOwnPropertyDescriptor(o, 'value').set, 'set value', 1, 'setter');
    plain(C.prototype.method, 'method', 1, 'class method');
    plain(C.make, 'make', 0, 'static method');
    plain(c.f, 'f', 0, 'field arrow');
    check(Object.getPrototypeOf(add), Function.prototype, 'arrow parent');
    add.extra = 1;
    check(add.extra + ':' + other.extra, '1:undefined', 'separate properties');
    check(add.toString(), '(a, b = 1) => (count += a + b, this)', 'source');

    const [named, gen, later, laterArrow, both] = others();
    check(new named(3).a, 3, 'constructor');
    check(named.prototype.constructor, named, 'constructor prototype');
    check('prototype' in gen && 'prototype' in both, true, 'generator prototypes');
    check(gen().next().value, 1, 'generator');
    throws(TypeError, () => new gen(), 'generator construct');
    plain(later, 'later', 0, 'async');
    plain(laterArrow, '', 1, 'async arrow');
    check(Object.getPrototypeOf(laterArrow), Object.getPrototypeOf(later), 'async parent');
    check(Object.getPrototypeOf(later) === Function.prototype, false, 'async intrinsic');
  }
}

// Arrows created after a suspension take their receiver from its frame.
async function suspended(i) {
  await 0;
  const f = () => this, g = async x => [this, x + i];
  await 0;
  check(f.call(null), this, 'suspended receiver');
  const [receiver, sum] = await g.call(null, 1);
  check(receiver, this, 'async arrow receiver');
  return sum;
}
(async () => {
  for (let i = 0; i < 2000; i++) check(await suspended.call(home, i), i + 1, 'suspended');
  check(await home.later(), 'base:11', 'async home object');
  console.log('closure setup ok');
})().catch(e => { console.log(String(e && e.stack)); });
