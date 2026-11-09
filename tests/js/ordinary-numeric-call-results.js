function same(actual, expected) {
  if (!Object.is(actual, expected)) throw new Error(String(actual) + ' != ' + String(expected));
}
// A returned parameter has no special numeric-return entry: arithmetic callers
// split the ordinary scalar-call result, including its nonnumeric fallback.
function identity(value) { return value; }
function plus(value) { return identity(value) + 1; }
function reciprocal(value) { return 1 / identity(value); }
for (var i = 0; i < 20; i++) same(plus(i), i + 1);
same(reciprocal(-0), -Infinity); same(reciprocal(0), Infinity);
same(plus(NaN), NaN); same(plus(Infinity), Infinity);
same(plus(undefined), NaN); same(plus(null), 1);
same(plus(true), 2); same(plus(false), 1); same(plus('x'), 'x1');
var order = '';
var object = { valueOf: function () { order += 'v'; return 6; } };
same(plus(object), 7); same(order, 'v');
var saved = identity;
function numeric(value) { return value * 3; }
function directNumeric(value) { return numeric(value) + 2; }
// Move a numeric body behind its boxing adapter, then enter through the
// generic scalar table. The private result marker must stay behind that ABI.
same(directNumeric(4), 14);
identity = numeric;
same(plus(5), 16); same(plus(-0), 1); same(reciprocal(-0), -Infinity);
identity = function (value) { directNumeric(100); return value; };
same(plus(7), 8); same(plus(undefined), NaN);
identity = numeric.bind(null); same(plus(2), 7);
identity = new Proxy(saved, { apply: function (target, receiver, args) {
  directNumeric(200); return Reflect.apply(target, receiver, args);
} });
same(plus(8), 9); same(plus('p'), 'p1');
identity = function (value) { throw value; };
try { plus(object); throw new Error('missing throw'); }
catch (error) { same(error, object); }
identity = saved; same(plus(9), 10);
var stored = 4;
function zeroResult() { return stored; }
function twoResult(a, b) { return b; }
function threeResult(a, b, c) { return c; }
function fourResult(a, b, c, d) { return d; }
function arities(value) {
  return zeroResult() * 2 + twoResult(1, value) * 3
    + threeResult(1, 2, value) * 4 + fourResult(1, 2, 3, value) * 5;
}
same(arities(2), 32); same(arities(-0), 8); same(arities(NaN), NaN);
stored = 5; same(arities(3), 46);
print('ordinary numeric call results ok');
