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
function optional(n, a = 13, b, c) {
  if (n === 0) return [a, b, c].join();
  return optional(n - 1, a, b, c);
}
check(optional(5000), '13,,', 'missing scalar arguments and default');
check(optional(5000, undefined, 2, 3), '13,2,3', 'four scalar arguments');
function receiver(n) { if (n === 0) return this; return receiver(n - 1); }
check(receiver.call({ marker: true }, 5000), undefined, 'bare strict tail call receiver');
var observedTarget = 1;
function target(n) { if (n === 0) { observedTarget = new.target; return; } return target(n - 1); }
new target(5000);
check(observedTarget, undefined, 'tail call clears constructor new.target');
var thrown = {};
function fail(n) { if (n === 0) throw thrown; return fail(n - 1); }
var caught;
try { fail(5000); } catch (error) { caught = error; }
check(caught, thrown, 'exception through scalar tail adapters');
check(countdown(10000, 0), 10000, 'call after tail exception');
print('ok');
