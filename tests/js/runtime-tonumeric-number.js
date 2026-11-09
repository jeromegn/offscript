// Existing Number primitives must bypass object conversion hooks. Other
// operands retain left-to-right ToNumeric, including BigInt and errors.
function subtract(a, b) { return a - b; }
function same(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error('got ' + actual + ', expected ' + expected);
}
same(subtract(65537, '2'), 65535);
same(subtract('65537', 2), 65535);
same(subtract(65537, undefined), NaN);
same(subtract(NaN, false), NaN);
same(subtract(-0, null), -0);
same(subtract(Infinity, false), Infinity);
same(subtract(-Infinity, true), -Infinity);
same(subtract(5n, 2n), 3n);
var calls = [];
var a = { [Symbol.toPrimitive]: function (hint) { calls.push('L:' + hint); return 7; } };
var b = { valueOf: function () { calls.push('R'); return 2; } };
same(subtract(a, b), 5);
same(calls.join(','), 'L:number,R');
calls = [];
a[Symbol.toPrimitive] = function (hint) { calls.push('L:' + hint); return 7n; };
b.valueOf = function () { calls.push('R'); return 2n; };
same(subtract(a, b), 5n);
same(calls.join(','), 'L:number,R');
calls = [];
try { subtract(Symbol(), b); throw new Error('missing Symbol error'); }
catch (e) { if (!(e instanceof TypeError)) throw e; }
same(calls.length, 0);
calls = [];
try { subtract(1, b); throw new Error('missing mixed BigInt error'); }
catch (e) { if (!(e instanceof TypeError)) throw e; }
same(calls.join(','), 'R');
var old = Number.prototype[Symbol.toPrimitive];
Number.prototype[Symbol.toPrimitive] = function () { throw new Error('primitive hook'); };
same(subtract(8, '3'), 5);
if (old === undefined) delete Number.prototype[Symbol.toPrimitive];
else Number.prototype[Symbol.toPrimitive] = old;
same(subtract(Object(7n), 2n), 5n);
var oldBigInt = BigInt.prototype[Symbol.toPrimitive];
BigInt.prototype[Symbol.toPrimitive] = function () { throw new Error('BigInt primitive hook'); };
same(subtract(7n, 2n), 5n);
if (oldBigInt === undefined) delete BigInt.prototype[Symbol.toPrimitive];
else BigInt.prototype[Symbol.toPrimitive] = oldBigInt;
print('ToNumeric numbers ok');
