// Small functions inlined through several calls with OFFSCRIPT_CHAIN_OPT=1
// (docs/chain-inlining.md). Also run as a module with a low tier threshold, so
// that each function is promoted in its own unit.
function check(value, label) { if (!value) throw new Error('FAIL: ' + label); }
function repeat(run) { for (let i = 0; i < 3000; i++) run(i); }
function thrown(run) { try { run(); } catch (e) { return e; } }

let bias = 1;
let step = leaf;
function leaf(o) { return o.v + bias; }
function mid(o) { return 3 + leaf(o) * 2; }
function top(o) { return mid(o) - 1; }

// 1. Live bindings and receivers of any shape.
repeat((i) => {
  bias = i % 5;
  check(top({ v: i }) === 2 + (i + bias) * 2, 'number');
  check(top(i % 2 ? { a: 0, v: 1 } : { v: 1 }) === 2 + (1 + bias) * 2, 'shape');
});
bias = '1';
check(top({ v: 2 }) === 44, 'string binding');
bias = 1;
check(Number.isNaN(top({})), 'missing property');

// 2. Effects happen once, in order, also when a fast path is left late.
const log = [];
const noisy = { get v() { log.push('v'); return { valueOf() { log.push('valueOf'); return 4; } }; } };
repeat(() => {
  log.length = 0;
  check(top(noisy) === 12 && log.join() === 'v,valueOf', 'getter, then conversion');
});
function first(o) { return o.a; }
function second(o) { return o.b; }
function both(o) { return first(o) + second(o); }
function nested(o) { return both(o) + both(o); }
repeat(() => check(nested({ a: 1, b: 2 }) === 6, 'operands of a call'));
const pair = { get a() { log.push('a'); return 1; }, get b() { log.push('b'); return 2; } };
repeat(() => { log.length = 0; check(nested(pair) === 6 && log.join() === 'a,b,a,b', 'operand order'); });
const mixed = { a: 1, get b() { mixed.a = 5; return 2; } };
repeat(() => { mixed.a = 1; check(both(mixed) === 3, 'an earlier operand keeps its value'); });

// 3. Callees that change, throw or are not callable.
function viaStep(o) { return step(o) + 1; }
function outer(o) { return viaStep(o) * 2; }
repeat((i) => {
  step = i % 7 ? leaf : first;
  check(outer({ a: 10, v: 1 }) === (i % 7 ? 6 : 22), 'rebound callee');
});
for (const value of [undefined, null, 1, {}]) {
  step = value;
  check(thrown(() => outer({ v: 1 })) instanceof TypeError, 'not callable');
}
step = leaf;
repeat((i) => { if (i % 100 === 0) check(thrown(() => top(null)) instanceof TypeError, 'null receiver'); else top({ v: i }); });

// 4. Closures of one function, and lexical receivers.
function adder(k) { return (x) => x + k; }
const one = adder(1), ten = adder(10);
const apply = (f, x) => f(x);
const applyTwice = (f, x) => apply(f, apply(f, x));
repeat((i) => check(applyTwice(i & 1 ? one : ten, i) === i + (i & 1 ? 2 : 20), 'closure scope'));
const owner = { k: 7, make() { return (x) => this.k + x; } };
const bound = owner.make();
repeat((i) => check(applyTwice(bound, i) === i + 14, 'lexical receiver'));

// 5. A binding that is not initialized yet.
function early() { return tardy + 1; }
function earlier() { return early() * 2; }
for (let i = 0; i < 50; i++) check(thrown(earlier) instanceof ReferenceError, 'temporal dead zone');
let tardy = 2;
repeat(() => check(earlier() === 6, 'initialized'));

// 6. Recursion still ends in a RangeError, and recovers.
let depth = 0;
function dive(x) { depth++; return again(x) + 1; }
function again(x) { return dive(x); }
for (let round = 0; round < 3; round++) {
  depth = 0;
  check(thrown(() => dive(0)) instanceof RangeError && depth > 100, 'call budget');
  check(top({ v: 1 }) === 6, 'budget is given back');
}
console.log('chains ok');
