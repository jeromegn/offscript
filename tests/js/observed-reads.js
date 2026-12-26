// Train missing, inherited and own getter sites before changing the layout.
// The background tiering test installs the promoted bodies before verify().
function miss(o) { return o.absent; }
function read(o) { const v = o.value; return v + ':' + o.n; }
function inherit(o) { return o.shared; }
class P {}
P.prototype.shared = 'p';
class Q extends P {}
let calls = 0;
function accessor(n) { return { n, get value() { ++calls; return 'g' + this.n; } }; }
const p = new P, q = new Q;
function train() {
    for (let i = 0; i < 60; i++) {
        miss(p);
        read(accessor(i));
        inherit(p);
    }
}
function verify() {
    console.log(miss(p), inherit(p), inherit(q), read(accessor(1)), calls);
    P.prototype.shared = 'p2';
    console.log(inherit(p), inherit(q));
    P.prototype.absent = 'now';
    console.log(miss(p));
    Object.defineProperty(P.prototype, 'absent', { configurable: true, get() { return this === p; } });
    console.log(miss(p));
    delete P.prototype.absent;
    console.log(miss(p));
    Object.defineProperty(P.prototype, 'shared', { configurable: true, get() { return this === p; } });
    console.log(inherit(p));
    for (let i = 0; i < 100; i++) P.prototype['k' + i] = i;
    console.log(inherit(p), miss(p));
    Object.setPrototypeOf(p, { absent: 1, shared: 2 });
    console.log(miss(p), inherit(p));
    console.log(read({ n: 1, get value() { this.n = 9; return 'm'; } }));
    console.log(read({ n: 2, set value(v) {} }));
    try { read({ n: 3, get value() { throw new RangeError('x'); } }); }
    catch (e) { console.log(e.name); }
    let traps = 0;
    const proxy = new Proxy({}, { get(t, k) { ++traps; return k; } });
    console.log(miss(proxy), inherit(proxy), read(proxy), traps);
}
if (typeof prepareReadTest === 'function') {
    prepareReadTest(train, verify);
} else {
    train();
    verify();
}
