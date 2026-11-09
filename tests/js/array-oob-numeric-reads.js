function boxed(a, i) { return a[+i]; }
function integer(a, i) { return a[+i] | 0; }
function numeric(a, i) { return a[+i] * 1.5; }
function check(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual));
}
// Check the pristine intrinsic chain before installing any indexed descriptors.
var object = {};
for (var a of [[], [3.5], [object], new Array(16)]) {
    for (var index of [a.length, a.length + 3, 2147483647]) {
        check(boxed(a, index), undefined, 'boxed missing element');
        check(integer(a, index), 0, 'integer missing element');
        check(numeric(a, index), NaN, 'numeric missing element');
    }
}
for (var holey of [new Array(16), [object]]) {
    holey.length = 16;
    check(boxed(holey, 5), undefined, 'in-bounds hole');
    check(integer(holey, 5), 0, 'integer in-bounds hole');
    check(numeric(holey, 5), NaN, 'numeric in-bounds hole');
}
var nonfinite = [NaN, -0, Infinity];
check(numeric(nonfinite, 0), NaN, 'NaN is populated');
check(boxed(nonfinite, 1), -0, 'negative zero is populated');
check(numeric(nonfinite, 2), Infinity, 'infinity is populated');
var a = [object, 2];
check(boxed(a, 0), object, 'boxed identity');
check(integer(a, 1), 2, 'populated integer');
check(numeric(a, 1), 3, 'populated number');
check(boxed(a, 12), undefined, 'before growth');
a[12] = object;
check(boxed(a, 12), object, 'growth becomes visible');
delete a[12];
check(boxed(a, 12), undefined, 'deleted cell');
a.length = 1;
check(boxed(a, 12), undefined, 'after truncation');
// Negative, fractional and non-array-index keys retain ordinary named lookup.
for (var key of [-1, -2147483648, 0.5, 2147483648, 4294967295, NaN, Infinity, -Infinity]) {
    var proto = Object.create(Array.prototype);
    Object.defineProperty(proto, String(key), { value: 29 });
    var custom = [1]; Object.setPrototypeOf(custom, proto);
    check(boxed(custom, key), 29, 'custom inherited numeric key');
    check(integer(custom, key), 29, 'custom inherited integer result');
    check(numeric(custom, key), 43.5, 'custom inherited numeric result');
}
// Named numeric keys do not invalidate the clean indexed-prototype flag.
var named = [1];
Object.defineProperty(Array.prototype, '-1', { configurable: true, value: 31 });
Object.defineProperty(Array.prototype, '0.5', { configurable: true, value: 41 });
check(boxed(named, -1), 31, 'negative inherited name');
check(boxed(named, 0.5), 41, 'fractional inherited name');
delete Array.prototype[-1]; delete Array.prototype[0.5];
var calls = 0;
Object.defineProperty(Array.prototype, '1337', {
    configurable: true,
    get: function () { calls++; return 37; }
});
var inherited = [1];
check(boxed(inherited, 1337), 37, 'Array prototype out of bounds');
check(integer(inherited, 1337), 37, 'integer prototype out of bounds');
check(numeric(inherited, 1337), 55.5, 'number prototype out of bounds');
check(calls, 3, 'one inherited getter per read');
delete Array.prototype[1337];
check(boxed(inherited, 1337), undefined, 'prototype deletion');
Object.defineProperty(Object.prototype, '1337', { configurable: true, value: object });
check(boxed(inherited, 1337), object, 'Object prototype out of bounds');
delete Object.prototype[1337];


// Reuse populated non-Number cells without changing observable coercion.
var conversions = 0;
var operand = { valueOf: function () { conversions++; return 17; } };
var cells = [operand, '19', true, false, null, undefined];
check(integer(cells, 0), 17, 'object cell integer conversion');
check(conversions, 1, 'object cell coerced once');
check(numeric(cells, 0), 25.5, 'object cell numeric conversion');
check(conversions, 2, 'second read coerced once');
for (var i = 1; i < cells.length; i++) {
    var number = Number(cells[i]);
    check(integer(cells, i), number | 0, 'primitive cell integer conversion');
    check(numeric(cells, i), number * 1.5, 'primitive cell numeric conversion');
}
for (var value of [1n, Symbol('cell')]) {
    var threw = false;
    try { integer([value], 0); } catch (e) { threw = e instanceof TypeError; }
    check(threw, true, 'cell mixed bitwise TypeError');
}
