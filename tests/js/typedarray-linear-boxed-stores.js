// Generic values reach the boxed numeric-index store; retain conversion order,
// view offsets and invalid-index behavior when a large linear store is fused.
function put(a, i, v) { return a[+i] = v; }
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
        check(put(large, index, value), value, 'boxed assignment result');
        put(small, index, value);
        check(large[index], small[index], 'boxed conversion');
        check(base[index + 4], small[index], 'boxed offset');
    }
    var invalid = [-2147483648, -1, 0.5, large.length, 2147483647,
        2147483648, 4294967296, NaN, Infinity, -Infinity];
    for (var n = 0; n < invalid.length; n++) {
        check(put(large, invalid[n], 71.5), 71.5, 'invalid assignment result');
        check(large[invalid[n]], undefined, 'invalid store');
    }
    put(large, -0, 37);
    check(base[4], 37, 'negative zero offset');
    var calls = 0, object = { valueOf: function () { calls++; return 42; } };
    check(put(large, 1, object), object, 'object result identity');
    check(calls, 1, 'object conversion');
    check(large[1], 42, 'object value');
    if (typeof base.buffer.transfer === 'function') {
        base.buffer.transfer();
        check(put(large, 0, 19), 19, 'detached assignment result');
        check(large[0], undefined, 'detached store');
    }
}
// A short view of a large backing buffer must keep bounds in view coordinates.
var backing = new Uint32Array(262160), short = backing.subarray(7, 9);
put(short, 1, 123); put(short, 2, 456);
check(backing[8], 123, 'short view store');
check(backing[9], 0, 'short view boundary');
// Shared and resizable storage keep their general paths.
if (typeof SharedArrayBuffer === 'function') {
    var shared = new Float64Array(new SharedArrayBuffer(1 << 19), 16, 8);
    put(shared, 2, -0); check(shared[2], -0, 'shared store');
}
var resizable = new ArrayBuffer(1 << 19, { maxByteLength: 1 << 20 });
if (typeof resizable.resize === 'function') {
    var tracking = new Int32Array(resizable), fixed = new Int32Array(resizable, 4, 8);
    var fixedLarge = new Int32Array(resizable, 4, ((1 << 19) - 4) / 4);
    put(fixedLarge, 65536, 21); check(tracking[65537], 21, 'large fixed alias');
    put(tracking, 4, 17); check(fixed[3], 17, 'tracking store');
    put(tracking, 1, 23);
    resizable.resize(256);
    put(fixedLarge, 0, 22);
    check(fixedLarge[0], undefined, 'large fixed out of bounds');
    check(tracking[1], 23, 'out of bounds fixed view leaves buffer alone');
    resizable.resize(1 << 19);
    put(fixedLarge, 65536, 24); check(tracking[65537], 24, 'large fixed regrow');
    resizable.resize(0);
    put(tracking, 0, 18); put(fixed, 0, 19);
    check(tracking[0], undefined, 'tracking shrink');
    check(fixed[0], undefined, 'fixed shrink');
}
