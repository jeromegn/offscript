// `instanceof` remembers where an ordinary function keeps its writable
// `prototype`, never the value (docs/instanceof-memo.md): replace the value,
// move the property to other positions, and remove it.
function is(v, C) { return v instanceof C; }
function warm(v, C) { let n = 0; for (let i = 0; i < 6; i++) n += is(v, C); return n; }
function show(label, ...values) { console.log(label + ': ' + values.map(String).join(' ')); }
function attempt(run) { try { return run(); } catch (error) { return error.name; } }
const hook = { value(v) { return v === 1; }, configurable: true };

// Used with `new` or not, reflected or not, strict or not.
const makers = {
    sloppy: () => function F() {},
    strict: () => function F() { 'use strict'; },
    constructed: () => { function F() {} new F(); return F; },
    reflected: () => { function F() {} Object.getOwnPropertyDescriptors(F); return F; },
    extended: () => { function F() {} for (let i = 0; i < 40; i++) F['x' + i] = i; return F; },
    generator: () => function* F() {},
};
for (const name in makers) {
    const F = makers[name](), first = F.prototype, a = Object.create(first);
    const out = [warm(a, F), warm({}, F), warm(1, F)];
    const next = {}, b = Object.create(next);
    F.prototype = next;
    out.push(is(a, F), is(b, F), warm(b, F));
    Reflect.set(F, 'proto' + 'type', first);
    out.push(is(a, F), is(b, F));
    Object.defineProperty(F, 'prototype', { value: next });
    out.push(is(a, F), is(b, F));
    // Earlier properties go, then come back after it.
    warm(b, F);
    delete F.length;
    out.push(is(a, F), is(b, F));
    delete F.name;
    out.push(is(a, F), is(b, F));
    F.prototype = first;
    for (const key of ['length', 'name']) Object.defineProperty(F, key, { value: a, configurable: true });
    F.more = b;
    out.push(is(a, F), is(b, F), warm(a, F));
    for (let i = 0; i < 40; i += 2) delete F['x' + i];
    out.push(is(a, F), is(b, F));
    Object.freeze(F);
    out.push(is(a, F), Reflect.set(F, 'prototype', next), is(a, F), is(b, F));
    show(name, out);
}

// Every kind of value it can take, and back.
{
    function F() {}
    const first = F.prototype, f = new F(), list = [], fn = () => {};
    const proxy = new Proxy({}, { getPrototypeOf() { return first; } });
    const values = { undefined, null: null, number: 1, string: 'x', symbol: Symbol('s'), list, fn, proxy };
    for (const name in values) {
        warm(f, F);
        F.prototype = values[name];
        const child = Object(values[name]) === values[name] ? Object.create(values[name]) : {};
        const now = [attempt(() => is(f, F)), attempt(() => is(child, F)), attempt(() => is(1, F))];
        F.prototype = first;
        show('prototype ' + name, now, is(f, F), is(child, F));
    }
}

// A configurable `prototype` can leave, and another property take its place.
{
    const F = () => {}, one = {}, two = {}, a = Object.create(one), b = Object.create(two);
    F.prototype = one;
    F.after = two;
    const out = [warm(a, F), is(b, F)];
    delete F.prototype;
    out.push(attempt(() => is(a, F)), attempt(() => is(b, F)), is(1, F));
    F.prototype = two;
    out.push(is(a, F), is(b, F), warm(b, F));
    let gets = 0;
    Object.defineProperty(F, 'prototype', { get() { gets++; return one; } });
    out.push(is(a, F), is(b, F), is(1, F), gets);
    Object.defineProperty(F, 'prototype', { value: two });
    out.push(is(a, F), is(b, F), gets);
    delete F.prototype;
    Object.setPrototypeOf(F, class { static prototype_ = 0; });
    out.push(is(a, F), is(Object.create(Object.getPrototypeOf(F).prototype), F));
    show('configurable', out);
}

// Functions that share a `prototype` or a layout do not share an answer.
{
    function F() {} function G() {}
    const f = new F(), g = new G(), shared = F.prototype;
    show('apart', warm(f, F), warm(f, G), warm(g, F), warm(g, G));
    G.prototype = shared;
    show('shared', is(f, G), is(g, G), is(g, F));
    F.prototype = {};
    show('apart again', is(f, F), is(f, G), is(new F(), G));
}

// The value is read once, after the operands and before the chain is walked.
{
    function F() {}
    const first = F.prototype, f = new F(), next = {};
    warm(f, F);
    show('operand', f instanceof (F.prototype = next, F), is(f, F));
    F.prototype = first;
    warm(f, F);
    const proxy = new Proxy({}, { getPrototypeOf() { F.prototype = next; return first; } });
    show('during the walk', is(proxy, F), is(f, F), is(Object.create(next), F));
}

// Older inheritance: hooks and parents still count.
{
    function A() {} function B() {}
    Object.setPrototypeOf(B, A);
    Object.setPrototypeOf(B.prototype, A.prototype);
    const b = new B();
    show('inherits', warm(b, A), warm(b, B), warm(new A(), B));
    Object.defineProperty(A, Symbol.hasInstance, hook);
    show('hook', is(b, B), is(1, B), is(1, A));
    delete A[Symbol.hasInstance];
    show('hook deleted', warm(b, B), is(1, B));
    B.prototype = {};
    Object.setPrototypeOf(A, class { static [Symbol.hasInstance]() { return true; } });
    show('parent moved', is(b, B), is(1, B), is({}, A));
    Object.setPrototypeOf(A, Function.prototype);
    show('parent back', is(b, B), is(new B(), B), is(b, A), is(1, B));
    Object.defineProperty(B, Symbol.hasInstance, hook);
    show('own hook', is(b, B), is(1, B));
}

// A Proxy or bound function of a remembered function is asked each time.
{
    function F() {}
    const f = new F(), bound = F.bind(null), keys = [];
    const proxy = new Proxy(F, { get(t, k, r) { keys.push(String(k)); return Reflect.get(t, k, r); } });
    warm(f, F);
    show('proxy', is(f, proxy), is({}, proxy), keys);
    show('bound', warm(f, bound));
    F.prototype = {};
    show('replaced behind them', is(f, proxy), is(f, bound), is(new F(), proxy), is(new F(), bound));
}
