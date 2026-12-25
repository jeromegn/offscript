// Computed, symbol and reflected stores: each update or append must still see
// the live receiver, prototype chain, attributes and Proxy traps.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function attempt(f) { try { return f(); } catch (e) { return e.name; } }
function put(target, key, value) { 'use strict'; target[key] = value; return value; }
const names = ['alpha', 'beta', 'gamma', 'delta', 'epsilon', 'zeta'];

// Null-prototype receivers: appends, updates, order and integrity.
function dictionary() {
  const out = Object.create(null);
  for (let i = 0; i < names.length; i++) put(out, names[i], i);
  return out;
}
let made;
for (let i = 0; i < 8; i++) made = dictionary();
show('null prototype', [Object.keys(made), Object.values(made), 'toString' in made, Object.getPrototypeOf(made)]);
const literal = { __proto__: null, first: 1 };
for (const name of names) put(literal, name, name.length);
put(literal, 'toString', 'own'); put(literal, '__proto__', 'plain'); put(literal, '3', 'index');
show('null literal', [Object.keys(literal), literal.toString, literal.__proto__]);
const closed = Object.preventExtensions(Object.create(null));
show('closed', [attempt(() => put(closed, 'alpha', 1)), Object.keys(closed)]);
const frozen = Object.freeze(dictionary());
show('frozen', [attempt(() => put(frozen, 'alpha', 9)), attempt(() => put(frozen, 'fresh', 9)), frozen.alpha]);

// A chain that ends in an explicit null, then gains a setter or a constant.
const log = [];
const root = Object.create(null), middle = Object.create(root);
function child(key, value) { const o = Object.create(middle); put(o, key, value); return Object.keys(o); }
show('null-ended chain', [child('alpha', 1), child('alpha', 2)]);
Object.defineProperty(root, 'alpha', { configurable: true, set(v) { log.push(v); } });
show('setter below', [child('alpha', 3), child('beta', 4), log]);
Object.defineProperty(root, 'alpha', { configurable: true, writable: false, value: 0 });
show('constant below', [attempt(() => child('alpha', 5)), child('beta', 6)]);
delete root.alpha;
show('deleted below', child('alpha', 7));

// The same store site before and after a receiver gets another prototype.
const moved = Object.create(null);
put(moved, 'alpha', 1);
Object.setPrototypeOf(moved, { set beta(v) { log.push('beta ' + v); } });
put(moved, 'beta', 2); put(moved, 'gamma', 3);
show('moved', [Object.keys(moved), log]);
const behind = Object.create(new Proxy({}, { set(t, k, v, r) { log.push('trap ' + String(k)); return Reflect.defineProperty(r, k, { value: v, enumerable: true, configurable: true, writable: true }); } }));
put(behind, 'alpha', 1);
show('proxy prototype', [Object.keys(behind), log.slice(-1)]);

// Symbols: update, append, inherited setter, constant and accessor.
const s = [Symbol('a'), Symbol('b'), Symbol('c'), Symbol('d'), Symbol('e')];
class Base { constructor() { this[s[0]] = 0; this[s[1]] = 1; } }
class Derived extends Base { constructor() { super(); this[s[2]] = 2; this[s[0]] += 5; } }
Base.prototype[s[4]] = 'default';
let derived;
for (let i = 0; i < 8; i++) derived = new Derived();
put(derived, s[4], 'own');
show('symbols', [s.map(k => derived[k] ?? null), Object.getOwnPropertySymbols(derived).map(k => k.description), Base.prototype[s[4]]]);
let stored;
Object.defineProperty(Base.prototype, s[3], { configurable: true, set(v) { stored = [v, this === derived]; } });
put(derived, s[3], 'x');
show('symbol setter', [stored, Object.hasOwn(derived, s[3])]);
Object.defineProperty(Base.prototype, s[3], { value: 1, writable: false });
show('symbol constant', [attempt(() => put(derived, s[3], 2)), Object.hasOwn(derived, s[3])]);
Object.defineProperty(derived, s[2], { get() { return 'got'; }, configurable: true });
show('symbol accessor', [attempt(() => put(derived, s[2], 2)), derived[s[2]]]);
Object.defineProperty(derived, s[1], { writable: false });
show('symbol own constant', [attempt(() => put(derived, s[1], 2)), derived[s[1]]]);
show('symbol closed', attempt(() => put(Object.preventExtensions({}), s[0], 1)));
const keyed = new WeakMap(), holder = {};
keyed.set(holder, 'weak'); put(holder, s[0], 1);
show('weak key', [keyed.get(holder), holder[s[0]]]);
const array = [1], fn = function () {}, nullish = Object.create(null);
put(array, s[0], 'array'); put(fn, s[0], 'function'); put(nullish, s[0], 'null');
show('symbol receivers', [array[s[0]], fn[s[0]], nullish[s[0]], array.length, attempt(() => put(null, s[0], 1)), attempt(() => put(1, s[0], 1))]);

// Named stores on functions, also when an intrinsic prototype interferes.
function tag(value) { const f = function () {}; f.kind = value; f.kind += 1; return f; }
show('function store', [tag(1).kind, Object.keys(tag(1))]);
Object.defineProperty(Function.prototype, 'kind', { configurable: true, get() { return 10; }, set(v) { log.push('kind ' + v); } });
show('function setter', [tag(2).kind, Object.keys(tag(2)), log.slice(-2)]);
delete Function.prototype.kind;
Object.defineProperty(Object.prototype, 'kind', { configurable: true, writable: false, value: 'fixed' });
show('object constant', [attempt(() => { 'use strict'; tag(3); }), Object.keys(function () {})]);
delete Object.prototype.kind;
show('function restored', Object.keys(tag(4)));

// Appends at length, with and without spare cells.
function fill(n) { const a = []; for (let i = 0; i < n; i++) put(a, a.length, i % 2 ? 'v' + i : i); return a; }
const filled = fill(23);
show('append', [filled.length, filled[0], filled[21], filled[22], 23 in filled]);
filled.length = 5; put(filled, 5, undefined);
show('append after truncation', [filled.length, 5 in filled, 6 in filled, filled[6] === undefined]);
const sealed = Object.seal(fill(5)), fixed = Object.defineProperty(fill(5), 'length', { writable: false });
show('append rejected', [attempt(() => put(sealed, 5, 1)), attempt(() => put(fixed, 5, 1)), sealed.length, fixed.length]);
const sparse = fill(5); sparse.length = 5000000; put(sparse, 5, 'x');
show('sparse', [sparse.length, sparse[5], 6 in sparse]);
const hooked = fill(5);
Object.defineProperty(Array.prototype, '5', { configurable: true, set(v) { log.push('index ' + v); } });
put(hooked, 5, 'x');
show('index setter', [hooked.length, log.slice(-1)]);
delete Array.prototype[5];

// Reflect.set through a Proxy receiver, with and without the two traps.
function reactive(target, extra) {
  const handler = Object.assign({ set(t, k, v, r) { return Reflect.set(t, k, v, r); } }, extra);
  return new Proxy(target, handler);
}
const state = { count: 0, label: 'x' }, view = reactive(state);
for (let i = 0; i < 8; i++) view.count++;
view.added = 1; view[s[0]] = 2;
show('reflect', [state, state[s[0]], Reflect.set(state, 'count', 3), state.count]);
const seen = [];
const watched = reactive({ count: 0 }, {
  getOwnPropertyDescriptor(t, k) { seen.push('get ' + k); return Reflect.getOwnPropertyDescriptor(t, k); },
  defineProperty(t, k, d) { seen.push('define ' + k + ' ' + Object.keys(d)); return Reflect.defineProperty(t, k, d); }
});
watched.count = 1;
show('traps', [watched.count, seen]);
class Handler { set(t, k, v, r) { return Reflect.set(t, k, v, r); } }
const inheritedTarget = { count: 0 }, inheritedView = new Proxy(inheritedTarget, new Handler());
inheritedView.count = 1; inheritedView.count = 2;
Handler.prototype.defineProperty = function (t, k, d) { seen.push('late ' + k); return Reflect.defineProperty(t, k, d); };
inheritedView.count = 3;
show('late trap', [inheritedTarget.count, seen.slice(-1)]);
delete Handler.prototype.defineProperty;
const reads = [];
const nosy = new Proxy({ count: 0 }, new Proxy(new Handler(), { get(t, k, r) { reads.push(k); return Reflect.get(t, k, r); } }));
nosy.count = 1;
show('proxy handler', reads);
const other = { count: 'other' };
show('other receiver', [Reflect.set(state, 'count', 4, other), state.count, other.count, Reflect.set(other, 'count', 5, view), state.count, Reflect.set(state, 'count', 6, 1)]);
const fixedState = Object.defineProperty({}, 'count', { value: 1, configurable: true });
show('constant target', [Reflect.set(fixedState, 'count', 2, reactive(fixedState)), fixedState.count]);
const accessor = { inner: 0, set count(v) { this.inner = v; }, get count() { return this.inner; } }, accessorView = reactive(accessor);
accessorView.count = 7;
show('accessor target', accessor.inner);
const revocable = Proxy.revocable(state, {});
revocable.revoke();
show('revoked', attempt(() => Reflect.set(state, 'count', 8, revocable.proxy)));

// The set trap's result is checked against the live target property.
const liar = Object.defineProperty({ open: 1 }, 'shut', { value: 1 });
const lying = new Proxy(liar, { set() { return true; } });
show('invariants', [attempt(() => put(lying, 'open', 2)), attempt(() => put(lying, 'shut', 2)), attempt(() => put(lying, 'shut', 1)), attempt(() => put(lying, 'none', 2)), liar.open]);
const closing = new Proxy({ open: 1 }, { set(t, k) { Object.defineProperty(t, k, { value: 5, writable: false, configurable: false }); return true; } });
show('closed in trap', attempt(() => put(closing, 'open', 2)));
