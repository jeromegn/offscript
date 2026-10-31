// Functions with a self tail call (strict named self calls, and the identity
// guard of dynamic tail calls) have scalar bodies: their generic entry, which
// the self tail call enters, tail-calls the body, so recursion stays flat.
'use strict';
function check(a, e, l) { if (a !== e) throw new Error(l + ': expected ' + e + ', got ' + a); }
var countdown = function f(n, acc) { if (n === 0) return acc; return f(n - 1, acc + 1); };
check(countdown(200000, 0), 200000, 'strict self tail recursion');
var o = { m: function g(n) { if (n === 0) return 'done'; return g(n - 1); } };
check(o.m(150000), 'done', 'method self tail');
function viaDynamic(n) { var self = viaDynamic; if (n === 0) return 0; return self(n - 1); }
check(viaDynamic(100000), 0, 'dynamic self tail');
function many(a, b, c, d, e, n) { if (n === 0) return a + b + c + d + e; return many(a, b, c, d, e, n - 1); }
check(many(1, 2, 3, 4, 5, 100000), 15, 'five arguments');
function args(n) { if (n === 0) return arguments.length; return args(n - 1, 1, 2); }
check(args(1000), 3, 'arguments in tail recursion');
print('ok');
