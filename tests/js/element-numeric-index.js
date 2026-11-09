// Keep the result boxed and the key numeric to exercise fs_get_numeric_index.
function read(a, i) { return a[+i]; }
function check(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual));
}
var numeric = [1.25, -0, NaN, Infinity, -Infinity];
for (var i = 0; i < numeric.length; i++) check(read(numeric, i), numeric[i], 'numeric Array');
var object = {}, symbol = Symbol('value');
var mixed = [object, symbol, null, undefined, 'text', 7, false, true, 3, 0n];
for (var i = 0; i < mixed.length; i++) check(read(mixed, i), mixed[i], 'boxed identity');
check(read(numeric, -0), 1.25, 'negative zero index');
check(read(numeric, 0.5), undefined, 'fractional index');
check(read(numeric, NaN), undefined, 'NaN index');
check(read(numeric, Infinity), undefined, 'infinite index');
check(read(new Array(2), 1), undefined, 'numeric hole');
var boxedHole = [object, 2];
delete boxedHole[1];
check(read(boxedHole, 1), undefined, 'boxed hole');

var calls = 0, proto = Object.create(Array.prototype), inherited = new Array(2);
Object.defineProperty(proto, '1', {get: function () { calls++; return object; }});
Object.setPrototypeOf(inherited, proto);
check(read(inherited, 1), object, 'inherited hole');
check(calls, 1, 'getter once');
var unusual = [-2147483649, -2147483648, -1, 0.5, 2147483647,
    2147483648, 4294967295, 4294967296, NaN, Infinity, -Infinity];
for (var i = 0; i < unusual.length; i++) {
    var p = Object.create(Array.prototype), a = [1];
    Object.defineProperty(p, String(unusual[i]), {value: object});
    Object.setPrototypeOf(a, p);
    check(read(a, unusual[i]), object, 'unusual inherited key');
}

(function (first) {
    check(read(arguments, 0), first, 'mapped arguments');
    first = 31;
    check(read(arguments, 0), 31, 'mapped argument alias');
    check(read(arguments, -0), 31, 'arguments negative zero');
    check(read(arguments, 0.5), undefined, 'arguments fractional');
    check(read(arguments, 2147483648), undefined, 'arguments saturated');
    delete arguments[0];
    check(read(arguments, 0), undefined, 'deleted argument');
    Object.defineProperty(arguments, '0', {get: function () { calls++; return 29; }});
    check(read(arguments, 0), 29, 'argument getter');
    check(calls, 2, 'argument getter once');
})(17);

// Strict arguments are unmapped: parameter assignment must not replace the
// stored element, and an indexed write must not replace the parameter.
(function (first) {
    'use strict';
    first = 31;
    check(read(arguments, 0), 17, 'unmapped arguments');
    arguments[0] = object;
    check(read(arguments, 0), object, 'unmapped argument identity');
    check(first, 31, 'unmapped parameter independence');
    Object.defineProperty(arguments, '0', {get: function () { return symbol; }});
    check(read(arguments, 0), symbol, 'unmapped argument descriptor');
})(17);

var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array,
    Int32Array, Uint32Array, Float32Array, Float64Array];
if (typeof Float16Array === 'function') kinds.push(Float16Array);
for (var k = 0; k < kinds.length; k++) {
    for (var size = 8; size <= 262144; size *= 32768) {
        var view = new kinds[k](size);
        view[0] = 123; view[1] = -1; view[2] = NaN; view[3] = -0;
        for (var i = 0; i < 4; i++) check(read(view, i), view[i], 'typed boxed value');
        check(read(view.subarray(1), 0), view[1], 'offset view');
        check(read(view, -1), undefined, 'typed negative');
        check(read(view, size), undefined, 'typed out of bounds');
        check(read(view, 0.5), undefined, 'typed fractional');
        check(read(view, NaN), undefined, 'typed NaN index');
        check(read(view, -0), view[0], 'typed negative zero');
        for (var key of [-2147483649, -2147483648, 2147483647,
            2147483648, 4294967296, Infinity, -Infinity]) {
            check(read(view, key), undefined, 'typed exact signed index');
        }
        if (typeof view.buffer.transfer === 'function') {
            view.buffer.transfer();
            check(read(view, 0), undefined, 'detached boxed read');
        }
    }
}
check(read(new BigInt64Array([7n]), 0), 7n, 'BigInt fallback');
check(read('abc', 1), 'b', 'literal string');
check(read(['a', 'b'].join(''), 1), 'b', 'dynamic string');
check(read('abc', -1), undefined, 'string negative');
check(read('abc', 0.5), undefined, 'string fractional');
check(read('abc', 2147483648), undefined, 'string saturated');
check(read({0: object}, 0), object, 'ordinary object');
var proxy = new Proxy({0: object}, {get: function (target, key) {
    calls++; return target[key];
}});
check(read(proxy, 0), object, 'proxy fallback');
check(calls, 3, 'proxy get once');
