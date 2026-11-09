// Large fixed linear views and small GC-backed views must store the same
// Number, including assignment results and conversions that need the fallback.
function put(a, i, v) { return a[+i] = +v; }
function check(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + String(actual));
}
var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array,
    Int32Array, Uint32Array, Float32Array, Float64Array];
if (typeof Float16Array === 'function') kinds.push(Float16Array);
var values = [0, -0, 1.5, -2.25, 255.5, 254.5, 256.5, 65537,
    2147483648, -2147483649, 4294967301, -4294967301, 2 ** 53,
    2 ** 63, -(2 ** 63), 1e100, -1e100, NaN, Infinity, -Infinity, 1e-310];
for (var k = 0; k < kinds.length; k++) {
    var base = new kinds[k](262160), large = base.subarray(4, base.length - 4);
    var small = new kinds[k](8);
    for (var n = 0; n < values.length; n++) {
        var index = n & 7, value = values[n];
        check(put(large, index, value), value, 'linear assignment result');
        check(put(small, index, value), value, 'small assignment result');
        check(large[index], small[index], 'linear conversion');
        check(base[index + 4], small[index], 'linear offset');
    }
    var invalid = [-2147483648, -1, 0.5, large.length, 2147483647,
        2147483648, 4294967296, NaN, Infinity, -Infinity];
    for (var n = 0; n < invalid.length; n++) {
        check(put(large, invalid[n], 71.5), 71.5, 'invalid assignment result');
        check(large[invalid[n]], undefined, 'invalid store');
    }
    check(put(large, -0, 37), 37, 'negative zero assignment');
    check(base[4], 37, 'negative zero offset');
    if (typeof base.buffer.transfer === 'function') {
        base.buffer.transfer();
        check(put(large, 0, 19), 19, 'detached assignment result');
        check(large[0], undefined, 'detached store');
    }
}
