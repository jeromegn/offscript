// A promoted body may read a method and call it in one step
// (src/lookups/method_pair.rs, OFFSCRIPT_METHOD_PAIR=1). Each case runs `o.m()`
// and the two steps written out, on receivers built the same way, and compares
// everything either could observe. Run it as a tiered module to reach the pass.
let trace = [];
function note(value) { trace.push(String(value)); }

// The sites under test. Their arguments are locals and constants. The tests
// call each one with many methods, so that no call site has a single target.
function call0(o) { return o.m(); }
function call1(o, a) { return o.m(a); }
function call2(o, a, b) { return o.m(a, b); }
function call3(o, a, b) { return o.m(a, 7, b); }
function call4(o, a, b) { return o.m(a, 'text', b, null); }
function call5(o, a, b) { return o.m(a, b, a, b, 5); }
function chain(o, a, b) { return o.self().m(a).m(b); }
function twice(o, a, b) { const first = o.m(a, b); return [first, o.m(b, a)].join('/'); }
function repeat(o, a) { let last; for (let i = 0; i < 3; i++) last = o.m(a, i); return last; }
// An argument is assigned after the method is read. A read that throws leaves it.
function assigned(o, a, b) { let x = a; try { return o.m(x = b); } catch (error) { return error.constructor.name + ' ' + String(x); } finally { note(x); } }
// These arguments can be observed, so the read stays first.
function effects(o, a, b) { return o.m((note('argument'), a), b); }
function captured(o, a) { let x = a; o.change = () => { x = 'changed'; }; return o.m(x); }
const sites = { call0, call1, call2, call3, call4, call5, chain, twice, repeat, assigned, effects, captured };

function invoke(o, ...args) { const m = o.m; if (typeof m !== 'function') throw new TypeError('not callable'); return Reflect.apply(m, o, args); }
const reference = {
    call0(o) { return invoke(o); },
    call1(o, a) { return invoke(o, a); },
    call2(o, a, b) { return invoke(o, a, b); },
    call3(o, a, b) { return invoke(o, a, 7, b); },
    call4(o, a, b) { return invoke(o, a, 'text', b, null); },
    call5(o, a, b) { return invoke(o, a, b, a, b, 5); },
    chain(o, a, b) { const self = o.self; return invoke(invoke(Reflect.apply(self, o, []), a), b); },
    twice(o, a, b) { const first = invoke(o, a, b); return [first, invoke(o, b, a)].join('/'); },
    repeat(o, a) { invoke(o, a, 0); invoke(o, a, 1); return invoke(o, a, 2); },
    assigned(o, a, b) {
        let x = a;
        try { const m = o.m; x = b; if (typeof m !== 'function') throw new TypeError('not callable'); return Reflect.apply(m, o, [x]); }
        catch (error) { return error.constructor.name + ' ' + String(x); } finally { note(x); }
    },
    effects(o, a, b) { const m = o.m; note('argument'); if (typeof m !== 'function') throw new TypeError('not callable'); return Reflect.apply(m, o, [a, b]); },
    captured(o, a) { let x = a; o.change = () => { x = 'changed'; }; const m = o.m; if (typeof m !== 'function') throw new TypeError('not callable'); return Reflect.apply(m, o, [x]); },
};

function show(value) {
    if (value === null || typeof value !== 'object' && typeof value !== 'function') return typeof value + ':' + String(value);
    return typeof value + ':' + (value.tag === undefined ? '' : String(value.tag));
}
function observe(f, make, a, b) {
    trace = [];
    let result;
    try { result = show(f(make(), a, b)); } catch (error) { result = 'throws ' + (error && error.constructor ? error.constructor.name : String(error)); }
    return result + ' | ' + trace.join(' ');
}

function report(self, args) { note(show(self) + '(' + args.length + ':' + Array.from(args, show).join() + ')'); }
class Base { constructor(tag) { this.tag = tag; } self() { return this; } m() { report(this, arguments); return this; } }
class Near extends Base { m(a, b = 'default', ...rest) { note(rest.length + show(b)); report(this, arguments); return this; } }
class Far extends Near {}
class Farther extends Far {}
// A module is strict. Without dynamic compilation, this runs as a script.
let sloppy = function (a) { report(this === globalThis ? 'global' : this, arguments); return this; };
try { sloppy = Function('report', 'return ' + sloppy)(report); } catch (error) {}

const receivers = {
    base: () => new Base('base'),
    near: () => new Near('near'),
    'two links': () => new Far('far'),
    'three links': () => new Farther('farther'),
    own: () => ({ tag: 'own', self() { return this; }, m() { report(this, arguments); return this; } }),
    'own shadows': () => { const o = new Near('shadow'); o.m = function (a, b) { report(this, [a, b]); return this; }; return o; },
    'no prototype': () => Object.assign(Object.create(null), { tag: 'bare', self() { return this; }, m() { report(this, arguments); return this; } }),
    dictionary: () => { const o = new Base('wide'); for (let i = 0; i < 80; i++) o['x' + i] = i; delete o.x3; return o; },
    sloppy: () => ({ tag: 'sloppy', self() { return this; }, m: sloppy }),
    arrow: () => { const o = new Base('arrow'); const outer = { tag: 'outer' }; o.m = (function () { return (...args) => { report(this, args); return o; }; }).call(outer); return o; },
    bound: () => { const o = new Base('bound'); o.m = Base.prototype.m.bind(new Base('target'), 'first'); return o; },
    native: () => { const o = new Base('native'); o.m = Array.of; return o; },
    generator: () => { const o = new Base('generator'); o.m = function* () { note('started'); yield 1; }; return o; },
    'class value': () => { const o = new Base('class'); o.m = Base; return o; },
    'callable proxy': () => { const o = new Base('trap'); o.m = new Proxy(function () {}, { apply(target, self, args) { report(self, args); return self; } }); return o; },
    getter: () => {
        let reads = 0;
        return { tag: 'getter', self() { return this; }, get m() { note('read' + ++reads); return function () { note('of' + reads); report(this, arguments); return this; }; } };
    },
    'inherited getter': () => Object.create({ self() { return this; }, get m() { note('read ' + show(this)); return Base.prototype.m; } }, { tag: { value: 'heir' } }),
    'getter changes arguments': () => ({ tag: 'change', self() { return this; }, get m() { if (this.change) this.change(); return Base.prototype.m; } }),
    'getter throws': () => ({ tag: 'throw', self() { return this; }, get m() { note('read'); throw new RangeError('getter'); } }),
    'getter gives data': () => ({ tag: 'data', self() { return this; }, get m() { note('read'); return 12; } }),
    'method throws': () => ({ tag: 'throws', self() { return this; }, m() { report(this, arguments); throw new EvalError('method'); } }),
    'method replaces itself': () => { const o = new Base('replace'); o.m = function () { note('once'); o.m = function () { note('again'); return this; }; return this; }; return o; },
    missing: () => ({ tag: 'missing', self() { return this; } }),
    'null method': () => ({ tag: 'null', self() { return this; }, m: null }),
    'data method': () => ({ tag: 'object', self() { return this; }, m: {} }),
    proxy: () => new Proxy(new Base('proxied'), { get(target, key, self) { note('get ' + String(key)); return Reflect.get(target, key, self); } }),
    'proxy prototype': () => Object.create(new Proxy(new Base('behind'), { get(target, key, self) { note('get ' + String(key)); return Reflect.get(target, key, self); } })),
    array: () => Object.assign([1], { self() { return this; }, m: Base.prototype.m }),
    function: () => Object.assign(function () {}, { tag: 'function', self() { return this; }, m: Base.prototype.m }),
    map: () => Object.assign(new Map(), { tag: 'map', self() { return this; }, m: Base.prototype.m }),
    regexp: () => Object.assign(/x/, { tag: 'regexp', self() { return this; }, m: Base.prototype.m }),
    view: () => Object.assign(new Uint8Array(1), { tag: 'view', self() { return this; }, m: Base.prototype.m }),
    null: () => null,
    undefined: () => undefined,
};
const primitives = { number: () => 12, string: () => 'text', boolean: () => true, symbol: () => Symbol('s'), bigint: () => 5n };

let compared = 0;
function compare(label, makers, names = Object.keys(sites)) {
    for (const [kind, make] of Object.entries(makers)) {
        for (const name of names) {
            const expected = observe(reference[name], make, 'a', 2);
            const actual = observe(sites[name], make, 'a', 2);
            compared++;
            if (actual !== expected) throw new Error(`${label}, ${kind}, ${name}\n  expected ${expected}\n  actual   ${actual}`);
        }
    }
}

// Promote every site on the ordinary receivers first, then on all of them.
const plain = { base: receivers.base, near: receivers.near, 'two links': receivers['two links'], own: receivers.own, sloppy: receivers.sloppy };
for (let i = 0; i < 12; i++) compare('warm', plain);
for (let i = 0; i < 3; i++) compare('mixed', receivers);
for (let i = 0; i < 4; i++) compare('warm again', plain);

// A primitive receiver finds the method on its prototype, sloppy and strict.
for (const m of [Base.prototype.m, sloppy]) {
    for (const type of [Number, String, Boolean, Symbol, BigInt]) type.prototype.m = m;
    compare('primitive', primitives, ['call0', 'call1', 'call2', 'call3', 'call4', 'call5', 'effects', 'repeat']);
}
for (const type of [Number, String, Boolean, Symbol, BigInt]) delete type.prototype.m;
compare('no primitive method', primitives, ['call0', 'call2', 'call4']);

// The recorded holder changes under sites that hit it.
function hot() { compare('hot', plain); }
const original = Near.prototype.m;
hot();
Near.prototype.m = function () { note('replaced'); report(this, arguments); return this; };
compare('replaced', plain);
Far.prototype.m = function () { note('nearer'); report(this, arguments); return this; };
compare('nearer', plain);
delete Far.prototype.m;
hot();
Object.defineProperty(Near.prototype, 'm', { configurable: true, get() { note('accessor ' + show(this)); return original; } });
compare('accessor', plain);
delete Near.prototype.m;
compare('deleted', plain);
Object.setPrototypeOf(Near.prototype, { self() { return this; }, m() { note('moved'); report(this, arguments); return this; } });
compare('moved', plain);
Object.setPrototypeOf(Near.prototype, Base.prototype);
Near.prototype.m = original;
hot();

// One receiver, whose method changes between two calls of one site.
const live = new Base('live');
function liveCall(a) { return call1(live, a); }
const seen = [];
live.m = (a) => 'first' + a; seen.push(liveCall(1));
live.m = (a) => 'second' + a; seen.push(liveCall(2));
delete live.m; seen.push(liveCall(3) === live);
if (seen.join() !== 'first1,second2,true') throw new Error('live method: ' + seen);

// Runaway recursion through a pair, and through its getter, still throws, and
// leaves the call budget as it was.
const deep = { m(n) { return call1(this, n + 1); } };
const deepGetter = { get m() { return call1(this, 1); } };
for (let i = 0; i < 3; i++) {
    for (const o of [deep, deepGetter]) {
        let caught;
        try { call1(o, 0); } catch (error) { caught = error; }
        if (!(caught instanceof RangeError)) throw new Error('recursion: ' + caught);
    }
    hot();
}
const count = { m(n) { return n === 0 ? 'bottom' : call1(this, n - 1); } };
for (let i = 0; i < 20; i++) if (call1(count, 64) !== 'bottom') throw new Error('depth');

console.log('method pairs match', compared > 1000);
