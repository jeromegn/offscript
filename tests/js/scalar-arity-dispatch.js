// The same call sites see ordinary functions, argument observers and exotic callees.
function check(actual, expected, label) {
    if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
const holder = { base: 10 };
function invoke(fn, n) {
    holder.fn = fn;
    switch (n) {
        case 0: return holder.fn();
        case 1: return holder.fn(1);
        case 2: return holder.fn(1, 2);
        case 3: return holder.fn(1, 2, 3);
        case 4: return holder.fn(1, 2, 3, 4);
    }
}
function sum(a, b, c, d) {
    'use strict';
    return this.base + (a || 0) + (b || 0) + (c || 0) + (d || 0);
}
function snapshot() { return arguments; }
const bound = sum.bind({ base: 20 });
const proxy = new Proxy(sum, { apply(target, receiver, args) {
    check(receiver, holder, 'proxy receiver');
    return args.length;
}});
for (let n = 0; n <= 4; ++n) {
    const total = n * (n + 1) / 2;
    check(invoke(sum, n), 10 + total, 'ordinary call');
    const args = invoke(snapshot, n);
    check(args.length, n, 'argument count');
    for (let i = 0; i < n; ++i) check(args[i], i + 1, 'argument order');
    check(args[n], undefined, 'missing argument');
    check(invoke(bound, n), 20 + total, 'bound receiver');
    check(invoke(proxy, n), n, 'proxy argument count');
    let threw = false;
    try { invoke(null, n); } catch (e) { threw = e instanceof TypeError; }
    check(threw, true, 'non-callable');
    check(invoke(sum, n), 10 + total, 'after throw');
}
// Use a changing method on the same object through nested calls.
function nested() {
    const value = invoke(sum, 3);
    return value + this.base;
}
check(invoke(nested, 0), 26, 'outer receiver');
function recurse(n) {
    return n === 0 ? this.base : this.fn(n - 1) + this.base;
}
holder.fn = recurse;
check(holder.fn(12), 130, 'recursive receiver');
function bare(fn) { return fn(1); }
check(bare(function () { 'use strict'; return this; }), undefined, 'strict receiver');
check(bare(function () { return this; }), globalThis, 'sloppy receiver');
