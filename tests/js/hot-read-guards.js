// Neighbouring reads of one receiver share its decoding in promoted code, and
// a large body tries hot reads without a call (src/lookups/hot_reads.rs). A
// read that misses must run exactly once, in order, and leave nothing stale
// for the reads after it. tests/cli.rs runs this as a tiered module.
let trace = [];
function note(value) { trace.push(typeof value === 'function' ? 'fn' : value); }
function flush(label) { console.log(label + ': ' + trace.map(String).join(' ')); trace = []; }

// A method and its arguments: three reads of one receiver.
function call(o) { return o.run(o.a, o.b); }
// The method last: earlier reads can replace it, or its prototype.
function after(o) { const a = o.a; const b = o.b; return o.run(a, b); }
function fields(o) { const a = o.a; const b = o.b; const c = o.c; const d = o.d; return [a, b, c, d].map(String).join(); }
// Too large for its reads to be inlined by the engine.
function large(o) {
    note(o.a);
    note(o.b);
    note(o.c); note(o.d);
    note(o.d);
    note(o.inner.a);
    note(o.run(o.b, 5));
    note(o.c);
    note(o.d);
    note(o.a); note(o.b);
    note(o.b);
    note(o.inner.c);
    note(o.run(o.d, 11));
    note(o.a);
    note(o.b);
    note(o.c); note(o.d);
    note(o.d);
    note(o.inner.a);
    note(o.run(o.b, 17));
    note(o.c);
    note(o.d);
    note(o.a); note(o.b);
    note(o.b);
    note(o.inner.c);
    note(o.run(o.d, 23));
    note(o.a);
    note(o.b);
    note(o.c); note(o.d);
    note(o.d);
    note(o.inner.a);
    note(o.run(o.b, 29));
    note(o.c);
    note(o.d);
    note(o.a); note(o.b);
    note(o.b);
    note(o.inner.c);
    note(o.run(o.d, 35));
    note(o.a);
    note(o.b);
    note(o.c); note(o.d);
    note(o.d);
    note(o.inner.a);
    note(o.run(o.b, 41));
    note(o.c);
    note(o.d);
    note(o.a); note(o.b);
    note(o.b);
    note(o.inner.c);
    note(o.run(o.d, 47));
}
function loop(o, times) {
    let last;
    for (let i = 0; i < times; i++) { last = o.run(o.a, i); note(last); }
    return last;
}

class Base {
    run(x, y) { return this.tag + ':' + String(x) + ',' + String(y); }
}
class Thing extends Base {
    constructor(n) { super(); this.tag = 'T' + n; this.a = n; this.b = n + 1; this.c = n + 2; this.d = n + 3; this.inner = { a: 'ia', b: 'ib', c: 'ic', d: 'id' }; }
}
function attempt(f, ...args) {
    try { note(f(...args)); } catch (error) { note(error.constructor.name); }
}
function all(o, label) {
    attempt(call, o); attempt(after, o); attempt(fields, o); attempt(loop, o, 3);
    flush(label);
    attempt(large, o);
    flush(label + ' large');
}
function warm() {
    for (let i = 0; i < 12; i++) {
        const o = new Thing(i % 3);
        call(o); after(o); fields(o); loop(o, 3); large(o);
    }
    trace = [];
}
globalThis.hotReadCases = function () {
    warm();
    all(new Thing(1), 'warm');

    // Other shapes: reordered, wider, null values, no prototype.
    const inner = { d: 1, c: 2, b: 3, a: 4 };
    const run = function (x, y) { return 'own' + x + y; };
    all({ d: 'd', c: 'c', b: 'b', a: 'a', inner, run }, 'reordered');
    all({ a: null, b: undefined, c: 0, d: '', inner, run }, 'empty values');
    all(Object.assign(Object.create(null), { a: 1, b: 2, c: 3, d: 4, inner, run }), 'no prototype');
    const wide = new Thing(4);
    for (let i = 0; i < 100; i++) wide['x' + i] = i;
    delete wide.x3;
    all(wide, 'dictionary');

    // A getter changes the receiver between two reads that share it.
    let gets = 0;
    const changing = (change) => {
        const o = new Thing(5);
        Object.defineProperty(o, 'a', { configurable: true, enumerable: true, get() { gets++; change(this); return 'got' + gets; } });
        return o;
    };
    attempt(fields, changing((o) => { o.b = 'new'; delete o.c; })); flush('getter deletes');
    attempt(fields, changing((o) => { Object.defineProperty(o, 'b', { configurable: true, get() { return 'second'; } }); })); flush('getter installs getter');
    attempt(after, changing((o) => { o.run = (x, y) => 'shadow' + x + y; })); flush('getter shadows method');
    attempt(after, changing((o) => { Object.setPrototypeOf(o, { run(x, y) { return 'moved' + x + y; } }); })); flush('getter moves prototype');
    attempt(call, changing((o) => { o.b = 'late'; o.run = null; })); flush('callee read first');
    attempt(large, changing((o) => { o.b = { toString() { return 'B' + gets; } }; o.extra = gets; })); flush('getter grows');
    console.log('gets ' + gets);

    // The method's holder changes after its site was filled.
    const target = new Thing(2);
    const original = Base.prototype.run;
    Base.prototype.run = function (x) { return 'replaced' + x; };
    all(target, 'replaced');
    Thing.prototype.run = function (x) { return 'nearer' + x; };
    all(target, 'nearer');
    delete Thing.prototype.run;
    let reads = 0;
    Object.defineProperty(Base.prototype, 'run', { configurable: true, get() { reads++; const self = this; return function (x) { return (this === self) + 'accessor' + x; }; } });
    all(target, 'accessor');
    console.log('accessor reads ' + reads);
    delete Base.prototype.run;
    all(target, 'missing');
    Base.prototype.run = original;
    all(target, 'restored');

    // Receivers that are not ordinary objects.
    const seen = [];
    const proxy = new Proxy(new Thing(7), { get(t, key, receiver) { seen.push(String(key)); return Reflect.get(t, key, receiver); } });
    all(proxy, 'proxy');
    console.log('traps ' + seen.length + ' ' + seen.slice(0, 12).join());
    Number.prototype.run = String.prototype.run = Array.prototype.run = Function.prototype.run = original;
    Number.prototype.inner = String.prototype.inner = Array.prototype.inner = Function.prototype.inner = inner;
    all(12, 'number');
    all('text', 'string');
    all([1, 2], 'array');
    all(Object.assign(function () {}, { a: 'fa', tag: 'F' }), 'function');
    const map = new Map();
    map.a = 'ma'; map.tag = 'M'; map.run = original; map.inner = inner;
    all(map, 'map');
    const re = /x/g;
    re.a = 'ra'; re.tag = 'R'; re.run = original; re.inner = inner;
    all(re, 'regexp');
    all(new Uint8Array(2), 'view');
    for (const type of [Number, String, Array, Function]) { delete type.prototype.run; delete type.prototype.inner; }
    all(null, 'null');
    all(undefined, 'undefined');

    all(new Thing(9), 'warm again');
};
hotReadCases();
