// Fused element | 0 reads retain truncation, signed wraparound and the
// general modulo path for Number values outside the fast i64 range.
function check(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(String(actual) + ' != ' + String(expected));
}
function read(a, i) { return a[i] | 0; }
var values = [0, -0, 0.9, -0.9, 1.9, -1.9, 2147483647,
    2147483648, -2147483649, 4294967295, 4294967297,
    -4294967297, 9223372036854774784, 9223372036854775808,
    9223372036854777856, -9223372036854775808,
    -9223372036854777856, 18446744073709555712,
    NaN, Infinity, -Infinity, Number.MIN_VALUE, -Number.MIN_VALUE];
var expected = [0, 0, 0, 0, 1, -1, 2147483647, -2147483648,
    2147483647, -1, 1, -1, -1024, 0, 2048, 0, -2048, 4096,
    0, 0, 0, 0, 0];
var boxed = values.slice();
boxed.push('force boxed storage');
var small = new Float64Array(values.length);
var large = new Float64Array(32768);
for (var i = 0; i < values.length; i++) {
    small[i] = values[i]; large[i] = values[i];
}
var sources = [values, boxed, small, large];
for (var k = 0; k < sources.length; k++) {
    for (var i = 0; i < values.length; i++) {
        check(read(sources[k], i), expected[i]);
        check(read(sources[k], String(i)), expected[i]);
    }
}
var calls = 0;
var object = {get 0() { calls++; return {valueOf: function () { calls++; return 4294967297; }}; }};
check(read(object, 0), 1);
check(calls, 2);
var indirect = globalThis.eval;
if (typeof indirect === 'function') {
    var dynamic = indirect('(function(a, i) { return a[i] | 0; })');
    for (var i = 0; i < values.length; i++) check(dynamic(values, i), expected[i]);
}
