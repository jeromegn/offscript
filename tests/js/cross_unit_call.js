// Residual calls of a promoted body enter the live callee themselves with
// OFFSCRIPT_CROSS_CALL=1 (src/call_protocol/cross_call.rs). Also run with a low
// tier threshold: callers and callees are promoted separately, in both orders.
function check(value, label) { if (!value) throw new Error('FAIL: ' + label); }
function repeat(run) { for (let i = 0; i < 3000; i++) run(i); }

// Dynamic callees at one site per arity. None can be named statically.
const call0 = (f) => f();
function call1(f, a) { return f(a); }
function call2(f, a, b) { return f(a, b); }
function call4(f, a, b, c, d) { return f(a, b, c, d); }
function call6(f, a, b, c, d, e, g) { return f(a, b, c, d, e, g); }
function method(o, a) { return o.run(a); }
function loop(f, n) { let s = 0; for (let i = 0; i < n; i++) s += f(i); return s; }

// 1. Identity: the closure at the site supplies the scope, whatever ran before.
function adder(k) { return function (x) { return x + k; }; }
const one = adder(1), ten = adder(10);
repeat((i) => {
  check(call1(one, i) === i + 1 && call1(ten, i) === i + 10, 'closures of one function');
  check(loop(i & 1 ? one : ten, 4) === (i & 1 ? 10 : 46), 'closures in a loop');
});
let binding = one;
function rebinds(x) { return binding((binding = ten, x)); }
repeat(() => {
  binding = one;
  check(rebinds(5) === 6 && rebinds(5) === 15, 'the callee is read before its arguments');
});
let captured = 0;
const live = () => captured;
repeat((i) => { captured = i; check(call0(live) === i, 'live binding'); });

// 2. Arguments: missing ones, extra ones, order, and more than four.
function count() { return arguments.length; }
const order = [];
const mark = (x) => { order.push(x); return x; };
function ordered(f) { return mark(f)(mark(1), 2, mark(3)); }
const sum3 = (a, b, c) => a + b + c;
repeat((i) => {
  check(call1((a, b) => b, i) === undefined, 'missing argument');
  check(call0(count) === 0 && call2(count, 1, undefined) === 2 && call6(count, 1, 2, 3, 4, 5, 6) === 6, 'argument count');
  check(call4((...rest) => rest.join(), 1, 2, 3, i) === '1,2,3,' + i, 'rest');
  check(call6((a, b, c, d, e, g) => a + b + c + d + e + g, 1, 2, 3, 4, 5, i) === 15 + i, 'six arguments');
  order.length = 0;
  check(ordered(sum3) === 6 && order[0] === sum3 && order[1] === 1 && order[2] === 3 && order.length === 3, 'evaluated once, in order');
  check(call1(one, call1(ten, call1(one, i))) === i + 12, 'nested calls');
});

// 3. Receivers.
function sloppy() { return this; }
function strict() { 'use strict'; return this; }
const owner = { k: 7, arrow() { return () => this.k; } };
const arrow = owner.arrow();
repeat(() => {
  check(call0(sloppy) === globalThis && call0(strict) === undefined, 'missing receiver');
  check(call0(arrow) === 7 && method({ k: 1, run: arrow }) === 7, 'lexical receiver');
  const o = { run: strict };
  check(method(o) === o, 'method receiver');
  check(method({ run: strict.bind(5) }) === 5, 'bound receiver');
});
Object.defineProperty(Number.prototype, 'run', { value: strict, configurable: true });
repeat(() => check(method(3) === 3, 'primitive receiver, strict'));
Object.defineProperty(Number.prototype, 'run', { value: sloppy, configurable: true });
repeat(() => check(typeof method(3) === 'object', 'primitive receiver, sloppy'));
delete Number.prototype.run;

// 4. Strictness: a failed write throws in a strict callee only, and the
// caller's own mode returns afterwards.
const frozen = Object.freeze({ x: 1 });
function looseWrite(o) { o.x = 2; return o.x; }
function strictWrite(o) { 'use strict'; o.x = 2; }
function looseCaller(f, o) { const r = f(o); o.x = 3; return r; }
function strictCaller(f, o) { 'use strict'; f(o); o.x = 3; }
function throwsType(run) { try { run(); } catch (e) { return e instanceof TypeError; } return false; }
repeat(() => {
  check(looseCaller(looseWrite, frozen) === 1, 'sloppy to sloppy');
  check(throwsType(() => looseCaller(strictWrite, frozen)), 'sloppy to strict');
  check(throwsType(() => strictCaller(looseWrite, frozen)), 'strict mode is restored');
});

// 5. Mutation and unusual callees at warm sites.
const holder = { run: one };
let reads = 0;
const getter = { get run() { return ++reads & 1 ? one : ten; } };
class Base { constructor(x) { this.x = x; } }
repeat((i) => {
  holder.run = i % 3 ? one : ten;
  check(method(holder, i) === i + (i % 3 ? 1 : 10), 'replaced method');
  check(method(getter, 1) === 2 && method(getter, 1) === 11, 'a getter runs once per call');
});
check(reads === 6000, 'getter reads ' + reads);
check(call1(Math.abs, -4) === 4 && call1(String, 5) === '5', 'built-ins');
check(call1(new Proxy(one, { apply: (f, self, args) => f(...args) * 2 }), 4) === 10, 'proxy');
check([...call1(function* (x) { yield x; }, 9)][0] === 9, 'generator');
check(throwsType(() => call1(Base, 1)), 'class without new');
for (const value of [undefined, null, 1, 'f', {}, Symbol()]) check(throwsType(() => call1(value, 1)), 'not callable');
check(new Base(3).x === 3, 'construction');

// 6. Exceptions and the call budget, both recovered at the same sites.
const thrown = {};
function throws(x) { if (x % 7 === 0) throw thrown; return x; }
let caught = 0, finals = 0;
function guarded(f, x) { try { return call1(f, x); } catch (e) { check(e === thrown, 'thrown value'); caught++; return -1; } finally { finals++; } }
repeat((i) => check(guarded(throws, i) === (i % 7 ? i : -1), 'exception'));
check(caught === 429 && finals === 3000, 'handlers ' + caught + ' ' + finals);
let depth = 0;
function dive(x) { depth++; return call1(dive, x) + 1; }
for (let round = 0; round < 3; round++) {
  depth = 0;
  let error;
  try { dive(0); } catch (e) { error = e; }
  check(error instanceof RangeError && depth > 100, 'call budget');
  check(call1(one, 1) === 2, 'budget is given back');
}
console.log('cross-unit calls ok');
