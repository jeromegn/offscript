// What a remembered `instanceof` constructor depends on, and what a check may
// run (docs/instanceof-memo.md): parents that were never checked themselves,
// parents without properties, unrelated functions, and Proxies on the chain.
function is(v, C) { return v instanceof C; }
function warm(v, C) { let n = 0; for (let i = 0; i < 6; i++) n += is(v, C); return n; }
function show(label, ...values) { console.log(label + ': ' + values.map(String).join(' ')); }
function attempt(run) { try { return run(); } catch (error) { return error.name + ' ' + error.message; } }
const hook = { value(v) { return v === 1; }, configurable: true };
class Hooked { static [Symbol.hasInstance](v) { return v === 1; } }

// Only the last class is checked before a distant parent changes.
for (const depth of [1, 2, 5]) {
    class Root {}
    const chain = [Root];
    for (let i = 0; i < depth; i++) chain.push(class extends chain[i] {});
    const Last = chain[depth], v = new Last();
    warm(v, Last);
    Object.setPrototypeOf(Root, Hooked);
    const moved = [is(v, Last), is(1, Last)];
    Object.setPrototypeOf(Root, Function.prototype);
    const back = [is(v, Last), is(1, Last)];
    warm(v, Last);
    Object.defineProperty(Root, Symbol.hasInstance, hook);
    show('distant parent ' + depth, moved, back, is(v, Last), is(1, Last));
}

// Two constructors share a parent. One is remembered before it changes and
// one again after.
{
    class P {} class X extends P {} class Y extends P {}
    const x = new X(), y = new Y();
    warm(x, X); warm(y, Y);
    Object.setPrototypeOf(P, Hooked);
    show('shared parent', is(1, X), is(1, Y));
    Object.setPrototypeOf(P, Function.prototype);
    warm(x, X);
    Object.setPrototypeOf(P, Hooked);
    show('shared parent again', is(1, X), is(1, Y), is(x, X));
}

// A parent whose own properties nobody has looked at yet.
{
    class C {}
    const v = new C(), lazy = () => {}, next = () => {};
    Object.setPrototypeOf(C, lazy);
    warm(v, C);
    Object.setPrototypeOf(lazy, next);
    warm(v, C);
    Object.setPrototypeOf(next, Hooked);
    show('lazy parent', is(v, C), is(1, C));
    Object.setPrototypeOf(next, Function.prototype);
    lazy.extra = next.extra = 1;
    warm(v, C);
    Object.setPrototypeOf(next, Hooked);
    show('lazy parent, properties', is(v, C), is(1, C));
    Object.setPrototypeOf(next, Function.prototype);
    warm(v, C);
    Object.defineProperty(lazy, Symbol.hasInstance, hook);
    show('lazy parent, hook', is(v, C), is(1, C));
}

// Functions that get a parent of their own do not disturb the answers.
{
    class A {} class B extends A {}
    const v = new B(), parent = Object.setPrototypeOf(function () {}, Function.prototype);
    let n = 0;
    for (let i = 0; i < 50; i++) { Object.setPrototypeOf(() => {}, parent); n += is(v, A) + is(v, B) + is({}, B); }
    show('unrelated functions', n);
}

// Values other than plain objects.
{
    class A extends Array {} class F extends Function {} class E extends Error {} class M extends Map {} class Q extends Promise {}
    const make = [new A(), Object.setPrototypeOf(function () {}, F.prototype), new E('e'), new M(), Q.resolve(), (function () { return arguments; })(), globalThis];
    for (const C of [A, F, E, M, Q, Object, Array, Function, Promise]) show(C.name, make.map(v => (warm(v, C), is(v, C) ? 1 : 0)).join(''));
    show('primitives', [0, '', true, null, undefined, Symbol.iterator, 1n].map(v => warm(v, A)));
}

// A permanent `prototype` that is a function, an array or a Proxy.
{
    const results = [];
    for (const prototype of [function () {}, [], new Proxy({}, {})]) {
        const C = Object.defineProperty(function () {}, 'prototype', { value: prototype, writable: false });
        results.push(warm(Object.create(prototype), C), warm({}, C), warm(prototype, C));
    }
    show('other prototypes', results);
}

// Each trap on the chain runs once per check, whatever is remembered.
{
    class A {} class B extends A {}
    warm(new B(), B); warm(new B(), A);
    const log = [];
    const level = (name, target) => new Proxy(target, { getPrototypeOf(t) { log.push(name); return Reflect.getPrototypeOf(t); } });
    const v = Object.create(level('outer', Object.create(level('inner', new B()))));
    show('traps', is(v, B), is(v, A), is(v, Map), log);
    const failing = Object.create(new Proxy({}, { getPrototypeOf() { log.push('throws'); throw new RangeError('trap'); } }));
    log.length = 0;
    show('throwing trap', attempt(() => is(failing, B)), log);
    const { proxy, revoke } = Proxy.revocable({}, {});
    warm(proxy, B); revoke();
    show('revoked', attempt(() => is(proxy, B)).split(' ')[0], attempt(() => is(Object.create(proxy), B)).split(' ')[0]);
    // The check that runs the trap has already found its method.
    const installs = new Proxy({}, { getPrototypeOf() { Object.defineProperty(A, Symbol.hasInstance, hook); return B.prototype; } });
    show('trap adds a hook', is(installs, B), is(installs, B), is(1, B));
}

// Function.prototype[Symbol.hasInstance] called directly skips the hook.
{
    class A {} class B extends A {}
    const v = new B(), ordinary = Function.prototype[Symbol.hasInstance];
    for (let i = 0; i < 6; i++) ordinary.call(B, v);
    Object.defineProperty(A, Symbol.hasInstance, hook);
    show('direct call', ordinary.call(B, v), ordinary.call(B, 1), is(v, B), is(1, B), ordinary.call({}, v));
}
