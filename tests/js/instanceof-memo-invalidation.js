// What the runtime remembers about the constructor of `instanceof`
// (docs/instanceof-memo.md): warm it through one polymorphic site, then change
// everything it depends on.
function is(v, C) { return v instanceof C; }
function branch(v, C) { if (!(v instanceof C)) return 'no'; return 'yes'; }
function warm(v, C) { let n = 0; for (let i = 0; i < 6; i++) { n += is(v, C); branch(v, C); } return n; }
function show(label, ...values) { console.log(label + ': ' + values.map(String).join(' ')); }
function attempt(run) { try { return run(); } catch (error) { return error.name; } }
function row(values, C) { return values.map(v => is(v, C) ? 1 : 0).join(''); }
function family() { class A {} class B extends A {} class C extends B {} return { A, B, C, v: new C() }; }
const one = { value(v) { return v === 1; }, configurable: true };

function F() {}
const { A, B, C } = family();
const values = [new A(), new B(), new C(), new F(), {}, Object.create(null), [], is, 1, null, new Map(), new Int8Array(1), new RangeError()];
const constructors = [A, B, C, F, Object, Function, Array, Map, Set, Int8Array, DataView, Error, RangeError];
function table() { return constructors.map(C => row(values, C)); }
for (let i = 0; i < 6; i++) table();
for (const [i, cells] of table().entries()) show(constructors[i].name, cells);
show('branches', branch(values[2], A), branch(values[0], C), branch(1, A), branch(values[10], Map));

// The value's chain is never remembered.
{
    const { A, B, C } = family();
    const v = new A();
    warm(v, A); warm(v, B);
    Object.setPrototypeOf(v, B.prototype);
    show('value moved', is(v, A), is(v, B), is(v, C));
    Object.setPrototypeOf(v, null);
    show('value detached', is(v, A), is(v, B));
    const middle = Object.create(A.prototype), leaf = Object.create(middle);
    warm(leaf, A); warm(leaf, C);
    Object.setPrototypeOf(middle, C.prototype);
    show('middle moved', is(leaf, A), is(leaf, C));
    Object.setPrototypeOf(middle, {});
    show('middle detached', is(leaf, A), is(leaf, C));
    let traps = 0;
    const proxy = new Proxy({}, { getPrototypeOf() { traps++; return A.prototype; } });
    show('proxy value', is(proxy, A), is(Object.create(proxy), A), is(proxy, C), traps);
}

// A writable `prototype` is read each time. Freezing makes it permanent.
{
    function G() {}
    const old = new G(), next = {};
    warm(old, G);
    G.prototype = next;
    show('prototype replaced', is(old, G), is(Object.create(next), G));
    warm(old, G);
    Object.freeze(G);
    warm(old, G);
    show('prototype frozen', is(old, G), is(Object.create(next), G), Reflect.set(G, 'prototype', {}), is(Object.create(next), G));
    function P() {}
    const p = new P();
    warm(p, P);
    P.prototype = 1;
    show('primitive prototype', attempt(() => is(p, P)), is(1, P));
    function N() {}
    const shared = {};
    N.prototype = shared;
    warm(Object.create(shared), N);
    let gets = 0;
    const accessor = Object.defineProperty(() => {}, 'prototype', { get() { gets++; return shared; } });
    show('accessor prototype', is(Object.create(shared), accessor), is({}, accessor), gets);
}

// Each way to add the hook above a remembered constructor.
const hooks = {
    define(A) { Object.defineProperty(A, Symbol.hasInstance, one); },
    reflect(A) { Reflect.defineProperty(A, Symbol.hasInstance, one); },
    wrapper(A) { Object.defineProperty(A, Object(Symbol.hasInstance), one); },
    properties(A) { Object.defineProperties(A, { [Symbol.hasInstance]: one }); },
    proxy(A) { Object.defineProperty(new Proxy(A, {}), Symbol.hasInstance, one); },
};
for (const name in hooks) {
    const { A, B, C, v } = family();
    warm(v, A); warm(v, B); warm(v, C);
    hooks[name](A);
    const added = [is(1, C), is(1, A), is(v, C), is(v, B), is(v, A)];
    delete A[Symbol.hasInstance];
    const deleted = [is(1, C), is(v, C), is(v, A)];
    warm(v, C);
    hooks[name](A);
    show('hook by ' + name, added, deleted, is(1, C), is(v, C));
}
{
    const { A, B, C, v } = family();
    warm(v, C); warm(v, A);
    let gets = 0;
    Object.defineProperty(B, Symbol.hasInstance, { configurable: true, get() { gets++; return undefined; } });
    show('hook getter', is(v, C), is(v, C), is(v, A), gets);
    Object.defineProperty(B, Symbol.hasInstance, { value: 1 });
    show('hook not callable', attempt(() => is(v, C)), is(v, A));
    const other = family();
    warm(other.v, other.C);
    other.A[Symbol('Symbol.hasInstance')] = other.A[Symbol.for('Symbol.hasInstance')] = one.value;
    show('other symbols', is(other.v, other.C), is(1, other.C));
    show('inherited hook is read-only', attempt(() => Object.assign(other.A, { [Symbol.hasInstance]: one.value })), is(1, other.C));
}

// Each way to change the parents of a remembered constructor.
class Hooked { static [Symbol.hasInstance]() { return true; } }
const moves = {
    object(B, P) { Object.setPrototypeOf(B, P); },
    reflect(B, P) { Reflect.setPrototypeOf(B, P); },
    accessor(B, P) { B.__proto__ = P; },
    proxy(B, P) { Object.setPrototypeOf(new Proxy(B, {}), P); },
};
for (const name in moves) {
    const { A, B, C, v } = family();
    warm(v, A); warm(v, C);
    moves[name](B, Hooked);
    const hooked = [is({}, C), is({}, B), is({}, A)];
    moves[name](B, A);
    show('parent by ' + name, hooked, is({}, C), is(v, C));
}
{
    const { A, B, C, v } = family();
    warm(v, C);
    let traps = 0;
    B.__proto__ = new Proxy(A, { get(t, k, r) { if (k === Symbol.hasInstance) traps++; return Reflect.get(t, k, r); } });
    show('proxy parent', is(v, C), is({}, C), traps);
    Object.setPrototypeOf(C, null);
    show('no parent', is(v, C), is({}, C), traps);
}

// Constructors with one site do not share an answer. Proxies and bound
// functions of a remembered constructor have none.
{
    const make = () => class {};
    const X = make(), Y = make(), x = new X();
    warm(x, X); warm(x, Y);
    show('one site', is(x, X), is(x, Y), is(new Y(), Y));
    const { A, C, v } = family();
    warm(v, C);
    const keys = [];
    const proxy = new Proxy(C, { get(t, k, r) { keys.push(String(k)); return Reflect.get(t, k, r); } });
    show('proxy constructor', is(v, proxy), is({}, proxy), keys);
    const bound = C.bind(null);
    Object.defineProperty(bound, 'prototype', { value: A.prototype });
    warm(v, bound);
    show('bound', is(v, bound), is(new A(), bound));
    Object.defineProperty(C, Symbol.hasInstance, one);
    show('bound to a hook', is(v, bound), is(1, bound));
    show('not callable', attempt(() => is(v, {})), attempt(() => is(v, 1)));
}

// The memo is not visible on the constructor.
show('keys', Reflect.ownKeys(C), Object.getPrototypeOf(C) === B, Object.keys(C).length);
show('same table', table().join() === table().join(), row(values, Map), row(values, C));
