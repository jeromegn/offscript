'use strict';
function f(n, acc) { if (n === 0) return acc; return f(n - 1, acc + 1); }
print(f(1000000, 0));
var g = function gg(n) { if (n === 0) return 'g'; return gg(n - 1); };
print(g(500000));
var o = { m(n) { if (n === 0) return 'm'; return o.m(n - 1); } };
print(o.m(300000));
function make() { return function h(n) { if (n === 0) return 'h'; return h(n - 1); }; }
var h1 = make(), h2 = make();
print(h1(200000), h2(3));
// a reassigned binding must call the new target
function r(n) { if (n === 0) return 'r0'; return r(n - 1); }
var orig = r; r = function (n) { return 'replaced:' + n; };
print(orig(5));
// another closure of the same code but a different scope
function counter(k) { return function step(n) { if (n === 0) return k; return other(n - 1); }; }
var other = counter('B'); var first = counter('A');
print(first(4));
// arguments and receiver
function args(n) { if (n === 0) return arguments.length + ':' + (this === undefined); return args(n - 1, 1, 2); }
print(args(3));
