// Arithmetic pairs must retain operand order and the full coercion fallback
// when either boxed input misses the Number guard.
function check(actual, expected, name) {
    if (!Object.is(actual, expected)) throw new Error(name);
}
function leftPair(a, b) { return (a + b) + 1; }
function rightPair(a, b) { return 1 + (a + b); }
function bothPairs(a, b, c, d) { return (a + b) + (c + d); }
function products(a, b) { return (a * b) - (a / b); }
function relations(a, b) {
    var x = a + 0;
    return [x < b, x <= b, x > b, x >= b, x === b].join();
}
check(leftPair(2, 3), 6, 'left number');
check(rightPair(2, 3), 6, 'right number');
check(leftPair('2', 3), '231', 'left string');
check(rightPair('2', 3), '123', 'right string');
check(bothPairs(1, 2, 3, 4), 10, 'both number');
check(bothPairs('1', 2, 3, 4), '127', 'left string pair');
check(bothPairs(1, 2, '3', 4), '334', 'right string pair');
check(bothPairs(1n, 2n, 3n, 4n), 10n, 'BigInt pairs');
check(products(6, 2), 9, 'numeric arithmetic');
check(products('6', '2'), 9, 'string arithmetic');
check(products(6n, 2n), 9n, 'BigInt arithmetic');
check(relations(2, 2), 'false,true,false,true,true', 'relations');
check(relations(NaN, 2), 'false,false,false,false,false', 'NaN relations');
check(relations('2', '19'), 'false,false,true,true,false', 'string relations');
check(leftPair(undefined, 1), NaN, 'undefined fallback');
check(leftPair(null, false), 1, 'null and Boolean fallback');
check(products(-0, 2), 0, 'signed zero cancellation');
check(bothPairs(-0, -0, -0, -0), -0, 'negative zero pairs');
var order = '';
function boxed(name, value) {
    return {valueOf: function () { order += name; return value; }};
}
check(bothPairs(boxed('A', 1), boxed('B', 2), boxed('C', 3), boxed('D', 4)), 10, 'objects');
check(order, 'ABCD', 'coercion order');
order = '';
var failure = {};
var throwing = {valueOf: function () { order += 'X'; throw failure; }};
try { bothPairs(throwing, boxed('B', 2), boxed('C', 3), boxed('D', 4)); }
catch (e) { check(e, failure, 'original exception'); }
check(order, 'X', 'left exception stops coercion');
order = '';
try { bothPairs(boxed('A', 1), throwing, boxed('C', 3), boxed('D', 4)); }
catch (e) { check(e, failure, 'right original exception'); }
check(order, 'AX', 'right exception stops coercion');
var mixed = false;
try { bothPairs(1n, 2n, 3, 4); } catch (e) { mixed = e instanceof TypeError; }
check(mixed, true, 'mixed Number BigInt');
var symbol = false;
try { leftPair(Symbol('x'), 1); } catch (e) { symbol = e instanceof TypeError; }
check(symbol, true, 'Symbol fallback');
print('runtime pair cast guards ok');
