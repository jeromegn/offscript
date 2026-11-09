function put(a, i, v) { return a[+i] = v; }
function putNumber(a, i, v) { return a[+i] = +v; }
function read(a, i) { return a[+i]; }
function scale(a, i) { return a[+i] * 1.5; }
function check(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual));
}
for (var Kind of [Int16Array, Uint16Array]) {
    var base = new Kind(262160), large = base.subarray(7, base.length - 5), small = new Kind(8);
    var values = [0, -0, 32767, 32768, 65535, 65536, -1, -32769,
        1.75, -1.75, 4294967301, -4294967301, 2 ** 63, 1e100, NaN, Infinity];
    for (var i = 0; i < values.length; i++) {
        var n = i & 7, v = values[i];
        put(small, n, v); check(put(large, n, v), v, 'boxed result');
        check(read(large, n), read(small, n), 'boxed read');
        check(scale(large, n), scale(small, n), 'numeric read');
        check(base[n + 7], small[n], 'offset');
        check(putNumber(large, n, v), v, 'numeric result');
        check(read(large, n), read(small, n), 'numeric store');
    }
    for (var index of [-2147483648, -1, 0.5, large.length, 2147483647, 2 ** 32, NaN, Infinity]) {
        put(large, index, 42);
        check(read(large, index), undefined, 'invalid boxed read');
        check(scale(large, index), NaN, 'invalid numeric read');
    }
    check(read(large, -0), read(large, 0), 'negative zero');
}
// A floating two-byte kind must retain its floating conversion/read path.
if (typeof Float16Array === 'function') {
    var half = new Float16Array(262160);
    put(half, 2, 1.5); check(read(half, 2), 1.5, 'binary16 read');
    check(scale(half, 2), 2.25, 'binary16 arithmetic');
    put(half, 2, NaN); check(read(half, 2), NaN, 'binary16 NaN');
}
