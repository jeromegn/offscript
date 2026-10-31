// Deferred functions behave as eager ones (src/lazy.rs).
var log = [];
function check(actual, expected, what) {
  if (actual !== expected) throw new Error(what + ': expected ' + JSON.stringify(expected) + ', got ' + JSON.stringify(actual));
}
// Closures over every kind of binding, written and read from inside.
var v = 1; let l = 2; const c = 3;
function bindings() { v += 10; l += 20; return v + l + c; }
check(bindings(), 36, 'bindings');
check(v + l, 33, 'writes');
function tdz() { return late; }
try { tdz(); throw 0; } catch (e) { check(e instanceof ReferenceError, true, 'tdz'); }
let late = 'late';
check(tdz(), 'late', 'after tdz');
function constWrite() { c2 = 1; }
const c2 = 0;
try { constWrite(); throw 0; } catch (e) { check(e instanceof TypeError, true, 'const write'); }
// Nested functions, their own scopes and an enclosing function's.
function counter() { var n = 0; return { inc: function () { return ++n; }, add: (k) => n += k, get: () => n }; }
var a1 = counter(), a2 = counter();
a1.inc(); a1.add(5); a2.inc();
check(a1.get() + ':' + a2.get(), '6:1', 'closures');
// Every closure of one function, created before and after its first call.
var made = [];
for (var i = 0; i < 3; i++) made.push(function (x) { return x + i; });
check(made[0](1) + made[1](1) + made[2](1), 12, 'many closures');
// this, arguments, new.target, strictness.
function sloppy() { return this === globalThis; }
function strict() { 'use strict'; return this; }
check(sloppy(), true, 'sloppy this');
check(strict(), undefined, 'strict this');
check(typeof sloppy.call(1), 'boolean', 'boxed');
function args() { return Array.prototype.slice.call(arguments).join(); }
check(args(1, 2, 3), '1,2,3', 'arguments');
function mapped(a) { arguments[0] = 9; return a; }
check(mapped(1), 9, 'mapped arguments');
function arrows() { return (() => arguments.length + ':' + this.k)(); }
check(arrows.call({ k: 'K' }, 1, 2), '2:K', 'arrow this and arguments');
function target() { return new.target === target; }
check(new target() instanceof target, true, 'new.target');
check(target(), false, 'call new.target');
function Point(x) { this.x = x; }
Point.prototype.plus = function (p) { return new Point(this.x + p.x); };
check(new Point(1).plus(new Point(2)).x, 3, 'constructor');
// Methods, accessors, classes.
var o = { m(a) { return a * 2; }, get g() { return this.m(4); }, set s(v) { this.t = v; }, ['comp' + 'uted']() { return 'c'; } };
o.s = 5;
check([o.m(2), o.g, o.t, o.computed()].join(), '4,8,5,c', 'object methods');
class K { constructor(v) { this.v = v; } get double() { return this.v * 2; } static make(v) { return new K(v); } add(k) { return K.make(this.v + k.v); } }
class L extends K { constructor() { super(1); } plain() { return this.v + 100; } }
check(K.make(2).add(K.make(3)).double, 10, 'class methods');
check(new L().plain(), 101, 'subclass method');
// Identity, properties and reflection before and after the first call.
function ident(x) { return x; }
ident.prop = 'p';
var weak = new WeakMap([[ident, 'w']]);
check(ident.name + ident.length + ident.prop, 'ident1p', 'properties');
check(ident(5), 5, 'call');
check(weak.get(ident) + (ident === ident) + ident.prop, 'wtruep', 'identity');
check(ident.toString(), 'function ident(x) { return x; }', 'toString');
check(o.m.toString(), 'm(a) { return a * 2; }', 'method toString');
check(Object.getOwnPropertyDescriptor(o, 'g').get.toString(), 'get g() { return this.m(4); }', 'getter toString');
check(K.prototype.add.toString(), 'add(k) { return K.make(this.v + k.v); }', 'class method toString');
check((function () { return x => `${x}!`; })().toString(), 'x => `${x}!`', 'nested toString');
// Named function expressions: the name is bound and immutable.
var named = function self(n) { self = null; return n ? self === named : 'x'; };
check(named(1), true, 'named function expression');
// call, apply, bind, callbacks.
function sum3(a, b, c) { return a + b + c; }
check(sum3.call(null, 1, 2, 3) + sum3.apply(null, [1, 1, 1]) + sum3.bind(null, 2)(2, 2), 15, 'call apply bind');
check([1, 2, 3].map(function (x) { return x * x; }).join(), '1,4,9', 'callback');
// Recursion, exceptions, call depth.
function fact(n) { return n < 2 ? 1 : n * fact(n - 1); }
check(fact(10), 3628800, 'recursion');
function deep(n) { return deep(n + 1); }
try { deep(0); throw 0; } catch (e) { check(e instanceof RangeError, true, 'depth'); }
function thrower() { throw new SyntaxError('s'); }
try { thrower(); } catch (e) { check(e.message, 's', 'throw'); }
function finallyOrder() { try { return 'try'; } finally { log.push('finally'); } }
check(finallyOrder() + log.join(), 'tryfinally', 'finally');
// Templates: one object per site, regular expressions: one per evaluation.
function tag(strings) { return strings; }
function site() { return tag`a${1}b`; }
check(site() === site(), true, 'template site');
function regexp() { return /x/g; }
check(regexp() === regexp(), false, 'regexp per evaluation');
// Generators and async functions inside a deferred function.
function makeGenerator() { function* g(n) { while (n) yield n--; } return [...g(3)].join(); }
check(makeGenerator(), '3,2,1', 'generator');
function makeAsync() { async function f() { await null; return 'async'; } return f(); }
makeAsync().then(function (value) { check(value, 'async', 'async'); log.push('async done'); });
// Annex B block functions, default parameters, destructuring.
function blocks() { { function inner() { return 'inner'; } } return inner(); }
check(blocks(), 'inner', 'block function');
var outerDefault = 'outer';
function defaults(a = outerDefault, { b } = { b: 'b' }, ...rest) { var outerDefault = 'shadow'; return a + b + rest.length + outerDefault; }
check(defaults(undefined, undefined, 1, 2), 'outerb2shadow', 'defaults');
// A deferred function calling a function with direct eval (kept eager).
function withEval(s) { var local = 'local'; return eval(s); }
function callsEval() { return withEval('local + 1'); }
check(callsEval(), 'local1', 'eval');
// Getters and functions defined through the global object.
globalThis.later = function () { return typeof later; };
check(later(), 'function', 'global function');
function globalWrite() { implicitGlobal = 'g'; }
globalWrite();
check(implicitGlobal, 'g', 'implicit global');
// Labels, switch and for-of closures.
function loops() {
  var fns = [];
  outer: for (const x of [1, 2, 3]) { switch (x) { case 2: continue outer; default: fns.push(() => x); } }
  return fns.map(f => f()).join();
}
check(loops(), '1,3', 'loops');
print('ok');
