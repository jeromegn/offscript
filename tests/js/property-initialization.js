// Object literals with methods, accessors, `__proto__`, spreads or many keys
// (the leading properties are made at once, from a cached layout), and class
// fields that hold a new `{}` or `[]`.
function same(actual, expected, what) {
  if (!Object.is(actual, expected)) throw new Error(what + ': ' + String(actual) + ' is not ' + String(expected));
}
function flags(o, k) {
  const d = Object.getOwnPropertyDescriptor(o, k);
  return ('value' in d ? 'v' + (d.writable ? 'w' : '') : (d.get ? 'g' : '') + (d.set ? 's' : '')) + (d.enumerable ? 'e' : '') + (d.configurable ? 'c' : '');
}
const shape = (o) => Object.keys(o).map((k) => k + ':' + flags(o, k)).join(' ');
const parent = { hello() { return 'parent ' + this.id; } };

function mixed(id) {
  let hidden = id;
  return {
    id, nothing: null,
    hello() { return 'child, ' + super.hello(); },
    get value() { return hidden; },
    arrow: () => id,
    set value(v) { hidden = v; },
    get only() { return this.id + 1; },
    set sink(v) { hidden = -v; },
    fn: function () {}, klass: class {}, async later() {}, *many() { yield id; }, 7: 'seven', __proto__: parent,
  };
}
// The first object makes the layout, the others use it.
for (let i = 0; i < 4; i++) {
  const o = mixed(i);
  same(shape(o), '7:vwec id:vwec nothing:vwec hello:vwec value:gsec arrow:vwec only:gec sink:sec fn:vwec klass:vwec later:vwec many:vwec', 'layout');
  same(Object.getPrototypeOf(o), parent, 'prototype');
  same(o.hello(), 'child, parent ' + i, 'home object');
  same(o.value, i, 'getter'); o.value = 10 + i; same(o.value, 10 + i, 'setter');
  o.sink = 3; same(o.value, -3, 'setter only'); same(o.sink, undefined, 'no getter'); same(o.only, i + 1, 'getter only');
  same([o.hello, o.arrow, o.fn, o.klass, o.later, o.many].map((f) => f.name).join(), 'hello,arrow,fn,klass,later,many', 'names');
  const pair = Object.getOwnPropertyDescriptor(o, 'value');
  same(pair.get.name + ',' + pair.set.name, 'get value,set value', 'accessor names');
  same(flags(o.hello, 'name'), 'vc', 'name attributes');
  same('prototype' in o.hello, false, 'method prototype');
  let refused = false; try { new o.hello(); } catch (e) { refused = e instanceof TypeError; }
  same(refused, true, 'methods do not construct');
  same([...o.many()].join(), String(i), 'generator');
  // Objects from one layout stay independent.
  delete o.nothing; o.extra = 1; Object.defineProperty(o, 'id', { value: 'x', writable: false });
}

function cases() {
  // Repeated names keep the first position and take the last definition.
  for (let i = 0; i < 3; i++) {
    same(shape({ a: 1, get b() { return 2; }, b: i, c: 3 }), 'a:vwec b:vwec c:vwec', 'data over accessor');
    const over = { a: 1, b: 2, get a() { return i; }, m() {} };
    same(shape(over), 'a:gec b:vwec m:vwec', 'accessor over data'); same(over.a, i, 'accessor over data value');
    const twice = { get a() { return 1; }, get a() { return 2; }, set a(v) {}, z: 0 };
    same(shape(twice), 'a:gsec z:vwec', 'getter twice'); same(twice.a, 2, 'last getter');
  }

  // Order of evaluation, and a value that throws.
  const log = []; const note = (v) => { log.push(v); return v; };
  for (let i = 0; i < 2; i++) {
    log.length = 0;
    const o = { a: note('a'), m() {}, b: 1, c: note('c'), ...note({ s: 1, a: 'spread' }), [note('k')]: note('v'), d: note('d') };
    same(log.map(String).join(), 'a,c,[object Object],k,v,d', 'order');
    same(shape(o), 'a:vwec m:vwec b:vwec c:vwec s:vwec k:vwec d:vwec', 'spread and computed'); same(o.a, 'spread', 'spread wins');
    log.length = 0; let caught;
    try { ({ a: note(1), m() {}, b: (() => { throw 5; })(), c: note(2) }); } catch (e) { caught = e; }
    same(caught + ':' + log.join(), '5:1', 'throw stops');
  }
  // A value changed by a later property keeps what it was.
  for (let i = 0; i < 2; i++) { let n = 1; const o = { a: n, b: ++n, m() {}, c: n++, d: n }; same([o.a, o.b, o.c, o.d].join(), '1,2,2,3', 'snapshots'); }

  // Definitions ignore inherited setters and read-only properties.
  let calls = 0;
  Object.defineProperty(Object.prototype, 'trap', { set() { calls++; }, configurable: true });
  Object.defineProperty(Object.prototype, 'fixed', { value: 0, writable: false, configurable: true });
  class Fields { trap = {}; fixed = []; }
  for (let i = 0; i < 3; i++) {
    same(shape({ trap: i, fixed: i, m() {} }), 'trap:vwec fixed:vwec m:vwec', 'literal defines');
    same(shape(new Fields()), 'trap:vwec fixed:vwec', 'fields define');
  }
  delete Object.prototype.trap; delete Object.prototype.fixed; same(calls, 0, 'no setter ran');

  // `__proto__` forms.
  const __proto__ = 9;
  for (let i = 0; i < 2; i++) {
    same(Object.getPrototypeOf({ __proto__: null, a: 1, b: i }), null, 'null prototype');
    same(Object.getPrototypeOf({ a: 1, __proto__: 5, b: i }), Object.prototype, 'ignored prototype');
    same(shape({ __proto__, a: 1, m() {} }), '__proto__:vwec a:vwec m:vwec', 'shorthand');
    same(shape({ __proto__() {}, a: 1 }), '__proto__:vwec a:vwec', 'method');
  }

  // More keys than one shape holds, and the largest ones that fit.
  function wide(n) {
    if(n === 33) return v => ({k0:v,k1:1,k2:2,k3:v,k4:4,k5:5,k6:v,k7:7,k8:8,k9:v,k10:10,k11:11,k12:v,k13:13,k14:14,k15:v,k16:16,k17:17,k18:v,k19:19,k20:20,k21:v,k22:22,k23:23,k24:v,k25:25,k26:26,k27:v,k28:28,k29:29,k30:v,k31:31,k32:32});
    if(n === 34) return v => ({k0:v,k1:1,k2:2,k3:v,k4:4,k5:5,k6:v,k7:7,k8:8,k9:v,k10:10,k11:11,k12:v,k13:13,k14:14,k15:v,k16:16,k17:17,k18:v,k19:19,k20:20,k21:v,k22:22,k23:23,k24:v,k25:25,k26:26,k27:v,k28:28,k29:29,k30:v,k31:31,k32:32,get k33() { return v; }});
    if(n === 40) return v => ({k0:v,k1:1,k2:2,k3:v,k4:4,k5:5,k6:v,k7:7,k8:8,k9:v,k10:10,k11:11,k12:v,k13:13,k14:14,k15:v,k16:16,k17:17,k18:v,k19:19,k20:20,k21:v,k22:22,k23:23,k24:v,k25:25,k26:26,k27:v,k28:28,k29:29,k30:v,k31:31,k32:32,get k33() { return v; },k34:34,k35:35,k36:v,k37:37,k38:38,k39:v});
    if(n === 63) return v => ({k0:v,k1:1,k2:2,k3:v,k4:4,k5:5,k6:v,k7:7,k8:8,k9:v,k10:10,k11:11,k12:v,k13:13,k14:14,k15:v,k16:16,k17:17,k18:v,k19:19,k20:20,k21:v,k22:22,k23:23,k24:v,k25:25,k26:26,k27:v,k28:28,k29:29,k30:v,k31:31,k32:32,get k33() { return v; },k34:34,k35:35,k36:v,k37:37,k38:38,k39:v,k40:40,k41:41,k42:v,k43:43,k44:44,k45:v,k46:46,k47:47,k48:v,k49:49,k50:50,k51:v,k52:52,k53:53,k54:v,k55:55,k56:56,k57:v,k58:58,k59:59,k60:v,k61:61,k62:62});
    if(n === 64) return v => ({k0:v,k1:1,k2:2,k3:v,k4:4,k5:5,k6:v,k7:7,k8:8,k9:v,k10:10,k11:11,k12:v,k13:13,k14:14,k15:v,k16:16,k17:17,k18:v,k19:19,k20:20,k21:v,k22:22,k23:23,k24:v,k25:25,k26:26,k27:v,k28:28,k29:29,k30:v,k31:31,k32:32,get k33() { return v; },k34:34,k35:35,k36:v,k37:37,k38:38,k39:v,k40:40,k41:41,k42:v,k43:43,k44:44,k45:v,k46:46,k47:47,k48:v,k49:49,k50:50,k51:v,k52:52,k53:53,k54:v,k55:55,k56:56,k57:v,k58:58,k59:59,k60:v,k61:61,k62:62,get k63() { return super.extra ?? this.k0; }});
    if(n === 65) return v => ({k0:v,k1:1,k2:2,k3:v,k4:4,k5:5,k6:v,k7:7,k8:8,k9:v,k10:10,k11:11,k12:v,k13:13,k14:14,k15:v,k16:16,k17:17,k18:v,k19:19,k20:20,k21:v,k22:22,k23:23,k24:v,k25:25,k26:26,k27:v,k28:28,k29:29,k30:v,k31:31,k32:32,get k33() { return v; },k34:34,k35:35,k36:v,k37:37,k38:38,k39:v,k40:40,k41:41,k42:v,k43:43,k44:44,k45:v,k46:46,k47:47,k48:v,k49:49,k50:50,k51:v,k52:52,k53:53,k54:v,k55:55,k56:56,k57:v,k58:58,k59:59,k60:v,k61:61,k62:62,k63:v,k64:64});
    if(n === 80) return v => ({k0:v,k1:1,k2:2,k3:v,k4:4,k5:5,k6:v,k7:7,k8:8,k9:v,k10:10,k11:11,k12:v,k13:13,k14:14,k15:v,k16:16,k17:17,k18:v,k19:19,k20:20,k21:v,k22:22,k23:23,k24:v,k25:25,k26:26,k27:v,k28:28,k29:29,k30:v,k31:31,k32:32,get k33() { return v; },k34:34,k35:35,k36:v,k37:37,k38:38,k39:v,k40:40,k41:41,k42:v,k43:43,k44:44,k45:v,k46:46,k47:47,k48:v,k49:49,k50:50,k51:v,k52:52,k53:53,k54:v,k55:55,k56:56,k57:v,k58:58,k59:59,k60:v,k61:61,k62:62,k63:v,k64:64,k65:65,k66:v,k67:67,k68:68,k69:v,k70:70,k71:71,k72:v,k73:73,k74:74,k75:v,k76:76,k77:77,k78:v,k79:79});
  }
  for (const n of [33, 34, 40, 63, 64, 65, 80]) {
    const make = wide(n);
    for (let round = 0; round < 2; round++) {
      const o = make(round), k = Object.keys(o);
      same(k.length, n, 'count'); k.forEach((name, i) => same(o[name], i === 33 || i % 3 === 0 ? round : i, name));
      if (n === 64) {
        // The high bit marks both an accessor and a function with a home object.
        same(flags(o, 'k63'), 'gec', 'last accessor');
        Object.setPrototypeOf(o, { extra: 42 });
        same(o.k63, 42, 'last accessor home');
      }
      o.more = 1; same(Object.keys(o).pop(), 'more', 'grows');
    }
  }

  // Numeric names are spelled as JavaScript spells them.
  for (let i = 0; i < 2; i++) {
    const o = { 1e21() {}, 0x10: i, get 0.5() { return i; } };
    same(Object.keys(o).join(), '16,1e+21,0.5', 'numeric names'); same(o['1e+21'].name, '1e+21', 'numeric method');
    same(Object.getOwnPropertyDescriptor(o, '0.5').get.name, 'get 0.5', 'numeric getter');
  }
}
cases();

// Values held across yield.
function* gen() { const o = { a: yield 1, m() { return super.toString; }, get g() { return this.a; }, b: yield 2, n: null }; return o; }
for (let i = 0; i < 2; i++) {
  const it = gen(); it.next(); it.next('A'); const o = it.next('B').value;
  same(shape(o) + o.g + o.b, 'a:vwec m:vwec g:gec b:vwec n:vwecAB', 'yield'); same(o.m(), Object.prototype.toString, 'super');
}

// Fields: a new object for each instance, in order, with literal ones.
class Event {
  tag = true; node; context = {}; list = []; done = false; last = {};
  constructor(node) { this.node = node; this.context.seen = node; this.list.push(node); }
}
const events = [1, 2, 3, 4].map((n) => new Event(n));
events.forEach((e, i) => {
  same(shape(e), 'tag:vwec node:vwec context:vwec list:vwec done:vwec last:vwec', 'fields');
  same(e.context.seen, i + 1, 'own context'); same(e.list.join(), String(i + 1), 'own list');
  same(Object.keys(e.last).length, 0, 'own last'); same(Array.isArray(e.list), true, 'array');
  same(Object.getPrototypeOf(e.context), Object.prototype, 'field prototype');
  same(events.every((o) => o === e || (o.context !== e.context && o.list !== e.list && o.last !== e.last)), true, 'not shared');
});
// Repeated names, inherited names and other kinds of `this`.
class Twice { a = {}; b = 1; a = 2; c = 3; c = []; }
for (let i = 0; i < 3; i++) { const t = new Twice(); same(shape(t), 'a:vwec b:vwec c:vwec', 'twice'); same(t.a, 2, 'last a'); same(t.c.length, 0, 'last c'); }
class Base { constructor() { this.b = 'base'; this.z = 1; } }
class Child extends Base { a = {}; b = []; }
for (let i = 0; i < 3; i++) { const c = new Child(); same(shape(c), 'b:vwec z:vwec a:vwec', 'child'); same(c.b.length, 0, 'child b'); c.b.push(1); c.a.x = 1; same(Object.keys(new Child().a).length, 0, 'fresh a'); }
class Returns { constructor(o) { return o; } }
class On extends Returns { a = {}; b = []; }
const seen = [];
const proxy = new Proxy({}, { defineProperty(t, k, d) { seen.push(k); return Reflect.defineProperty(t, k, d); }, set() { throw new Error('set'); } });
for (let i = 0; i < 2; i++) { new On(proxy); let threw = false; try { new On(Object.freeze({})); } catch (e) { threw = e instanceof TypeError; } same(threw, true, 'frozen'); }
same(seen.join(), 'a,b,a,b', 'proxy');

// Many evaluated values.
const many = (v) => ({ f0: v,f1: v,f2: v,f3: v,f4: v,f5: v,f6: v,f7: v,f8: v,f9: v,f10: v,f11: v,f12: v,f13: v,f14: v,f15: v,f16: v,f17: v,f18: v,f19: v,f20: v,f21: v,f22: v,f23: v,f24: v,f25: v,f26: v,f27: v,f28: v,f29: v,f30: v,f31: v,f32: v,f33: v,f34: v,f35: v, get g() { return v; }, m() { return v; }, end: v });
for (let i = 0; i < 2; i++) {
  const o = many(i), k = Object.keys(o);
  same(k.join(), [...Array.from({ length: 36 }, (_, n) => 'f' + n), 'g', 'm', 'end'].join(), 'many order');
  same(k.every((name) => name === 'm' || o[name] === i), true, 'many values'); same(o.m(), i, 'many method');
}

// An accessor's function name is not a method's property name.
const reads = (n) => ({ get x() { return n; }, set x(v) { n = v; }, y: 1 });
const named = (n) => ({ 'get x'() { return 'method ' + n; }, y: 1, z: 2 });
for (let i = 0; i < 4; i++) {
  same(named(i)['get x'](), 'method ' + i, 'method named as a getter');
  const o = reads(i); o.x = i + 5; same(o.x, i + 5, 'accessor');
  same(Object.getOwnPropertyDescriptor(o, 'x').get.name, 'get x', 'accessor name');
}

// `__proto__` in the middle, and `super` in accessors and later properties.
const base = { get id() { return 'base ' + this.n; }, set id(v) { this.n = v; } };
const middle = (n) => ({ n, get id() { return super.id; }, set id(v) { super.id = v; }, __proto__: base, m() { return super.id; }, o: { m() { return super.id; }, k: 1 } });
for (let i = 0; i < 3; i++) {
  const o = middle(i); same(Object.keys(o).join(), 'n,id,m,o', 'middle keys'); same(o.id, 'base ' + i, 'super getter');
  o.id = 7; same(o.m(), 'base 7', 'super setter'); same(o.o.m(), undefined, 'inner home object');
}

// Halves of one accessor next to each other or apart, in either order.
function halves(n) {
  const log = []; const at = (v) => { log.push(v); return v; };
  const o = {
    set a(v) { n = v; }, get a() { return [super.toString === Object.prototype.toString, n].join(); },
    get b() { return super.valueOf; }, x: at('x'), set c(v) { n = -v; }, m() { return super.valueOf; }, set b(v) { this.seen = [v, super.valueOf]; }, y: at('y'), get c() { return n; },
  };
  same(shape(o), 'a:gsec b:gsec x:vwec c:gsec m:vwec y:vwec', 'halves'); same(log.join(), 'x,y', 'halves order');
  const of = (k) => Object.getOwnPropertyDescriptor(o, k);
  for (const k of ['a', 'b', 'c']) same(of(k).get.name + of(k).set.name, 'get ' + k + 'set ' + k, 'halves names');
  o.a = 4; same(o.a, 'true,4', 'reversed halves'); o.c = 4; same(o.c, -4, 'halves apart');
  o.b = 5; same(o.b, Object.prototype.valueOf, 'super in a getter'); same(o.seen[1], Object.prototype.valueOf, 'super in a setter');
  return o;
}
for (let i = 0; i < 3; i++) {
  const one = halves(i), two = halves(i), of = (o, k) => Object.getOwnPropertyDescriptor(o, k);
  same(one.m === two.m, false, 'own methods');
  for (const k of ['a', 'b', 'c']) { same(of(one, k).get === of(two, k).get, false, 'own getters'); same(of(one, k).set === of(two, k).set, false, 'own setters'); }
}

// Values are held while later ones loop, catch, throw, recurse or make literals.
function nested(n) {
  return {
    n, m() { return n; }, inner: { n: n + 1, m() { return super.toString; }, get g() { return this.n; } },
    k: class { static total = 0; static { for (let i = 0; i < 3; i++) { try { if (i === n) throw i; this.total += i; } catch (e) { this.total += 10; } } } },
    below: n > 0 ? nested(n - 1) : null, get g() { return this.inner.g; }, f: function () { return this.n; },
  };
}
for (let i = 0; i < 3; i++) {
  const o = nested(i); same(o.inner.g, i + 1, 'inner getter'); same(o.g, i + 1, 'outer getter'); same(o.f(), i, 'function value'); same(o.f.name + o.k.name, 'fk', 'value names');
  same(o.k.total, 13 - i, 'static block'); same(o.inner.m(), Object.prototype.toString, 'inner super');
  let depth = 0; for (let p = o; p; p = p.below) { same(p.m(), i - depth, 'recursion'); depth++; } same(depth, i + 1, 'depth');
}
// A function in a value that the literal did not create keeps its home.
const lender = { __proto__: { who() { return 'lender'; } }, who() { return super.who(); } };
for (let i = 0; i < 2; i++) same({ who: lender.who, m() {}, get g() { return i; } }.who(), 'lender', 'borrowed method');

// Values held across await, in async functions and generators.
const later = (v) => Promise.resolve(v);
async function waits(n) {
  const order = []; const at = (v) => { order.push(v); return v; };
  const o = { a: at(n), m() { return super.toString; }, b: await later(at('b')), get g() { return this.a + this.b; }, c: at('c'), ...await later({ s: at('s') }), d: null };
  same(shape(o) + ' ' + o.g + ' ' + order.join(), 'a:vwec m:vwec b:vwec g:gec c:vwec s:vwec d:vwec ' + n + 'b ' + n + ',b,c,s', 'await');
  same(o.m(), Object.prototype.toString, 'await super');
  let caught; try { ({ a: at(1), m() {}, b: await Promise.reject(6), c: at('never') }); } catch (e) { caught = e; }
  same(caught + ' ' + order.includes('never'), '6 false', 'rejected value');
}
async function* yields(n) { yield { a: await later(n), m() {}, get g() { return n; }, b: yield 0 }; }
(async () => {
  for (let i = 0; i < 3; i++) {
    await waits(i);
    const it = yields(i); await it.next(); const o = (await it.next('B')).value;
    same(shape(o) + o.a + o.g + o.b, 'a:vwec m:vwec g:gec b:vwec' + i + i + 'B', 'async generator');
  }
  console.log('done');
})();
