function putBoxed(a, i, v) { a[+i] = v; }
function putNumber(a, i, v) { a[+i] = +v; }
function check(actual, expected) {
    if (actual !== expected) throw new Error('clamp: ' + actual + ' != ' + expected);
}
// Exercise both linear and GC-backed stores, including every half-integer tie
// and its neighbors. ToUint8Clamp rounds halves to the even byte.
var inputs = [-Infinity, -1e100, -1, -0, 0, 1e100, Infinity, NaN];
var expected = [0, 0, 0, 0, 0, 255, 255, 0];
for (var n = 0; n < 256; n++) {
    inputs.push(n + 0.5 - 1e-10, n + 0.5, n + 0.5 + 1e-10);
    expected.push(n, n === 255 ? 255 : n + (n & 1), n === 255 ? 255 : n + 1);
}
for (var size of [16, 262160]) {
    var base = new Uint8ClampedArray(size), view = base.subarray(3, size - 2);
    for (var i = 0; i < inputs.length; i++) {
        putBoxed(view, 1, inputs[i]); check(view[1], expected[i]);
        putNumber(view, 2, inputs[i]); check(base[5], expected[i]);
    }
    check(base[0], 0); check(base[size - 1], 0);
}
