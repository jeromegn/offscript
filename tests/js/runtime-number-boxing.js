// Exercise the computed primitive box pool through runtime array operations.
function check(value, expected, label) {
    if (!Object.is(value, expected)) throw new Error(label);
}
function roundtrip(value) {
    var array = [value, value];
    var copy = array.slice();
    check(copy.pop(), value, 'pop');
    check(copy[0], value, 'indexed copy');
    check(new Number(value).valueOf(), value, 'wrapper value');
    return array.shift();
}
for (var i = 0; i < 256; i++) check(roundtrip(i * 1), i, 'pool integer');
var values = [
    -0, 0, -1, -0.5, 0.5, 255.5, 256, 257,
    -2147483649, -2147483648, 2147483647, 2147483648,
    4294967295, 4294967296, 9007199254740991,
    1e100, -1e100, Infinity, -Infinity, NaN,
    Number.MIN_VALUE, -Number.MIN_VALUE
];
for (var j = 0; j < values.length; j++) {
    var value = values[j];
    check(roundtrip(value), value, 'non-pool value ' + j);
}
// Primitive sharing must not turn observable Number wrappers into aliases.
var first = new Number(7);
var second = new Number(7);
first.extra = 3;
if (first === second || second.extra !== undefined) throw new Error('wrapper identity');
print('runtime number boxing ok');
