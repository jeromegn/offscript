// `-` applied to a numeric literal compiles to the negative constant (translate_unary in
// vendor/jawsm/src/lib.rs); the result must be the Number the negation computes.
function eq(a, b, m) { if (!Object.is(a, b)) throw new Error(m + ': ' + a + ' vs ' + b); }
eq(-1, 0 - 1, 'int'); eq(-0, 0 * -1, 'negative zero'); eq(1 / -0, -Infinity, 'negative zero division');
eq(-1.5, 0 - 1.5, 'float'); eq(-(1), -1, 'parenthesized'); eq(- -1, 1, 'double'); eq(-1e309, -Infinity, 'infinity');
eq(-0x10, -16, 'hex'); eq([1, 2, 3].indexOf(-1), -1, 'argument'); eq(-1n === -1n, true, 'bigint');
var o = { valueOf: function () { return 2; } }; eq(-o, -2, 'object');
print('negative literals ok');
