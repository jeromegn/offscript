// Exercise the IEEE exponent guard through boxed runtime operands and the
// unit-local numeric conversion. The reference uses arithmetic modulo only.
function reference(value) {
    if (!Number.isFinite(value) || value === 0) return 0;
    var reduced = Math.trunc(value) % 4294967296;
    if (reduced < 0) reduced += 4294967296;
    if (reduced >= 2147483648) reduced -= 4294967296;
    return reduced === 0 ? 0 : reduced;
}
function signed(value) { value = +value; return value | 0; }
function check(value) {
    var expected = reference(value);
    var boxed = [value];
    if (!Object.is(boxed[0] | 0, expected)) throw new Error('boxed ' + value);
    if (!Object.is(signed(value), expected)) throw new Error('numeric ' + value);
    var unsigned = expected < 0 ? expected + 4294967296 : expected;
    if (!Object.is(boxed[0] >>> 0, unsigned)) throw new Error('unsigned ' + value);
    if ((1 << boxed[0]) !== (1 << (expected % 32))) throw new Error('shift count ' + value);
}
var special = [0, -0, NaN, Infinity, -Infinity, Number.MIN_VALUE, -Number.MIN_VALUE,
    0.5, -0.5, 1.5, -1.5, Number.MAX_VALUE, -Number.MAX_VALUE];
for (var i = 0; i < special.length; i++) check(special[i]);
for (var exponent = 0; exponent <= 1023; exponent++) {
    var power = Math.pow(2, exponent);
    // Neighbours on either side of each power, especially 2^63 and 2^84.
    var step = Math.pow(2, exponent - 52);
    check(power); check(-power);
    check(power - step / 2); check(-power + step / 2);
    check(power + step); check(-power - step);
}
// Exercise the significand bits that survive modulo 2^32 at exponents
// 63..83. Include mixed mantissas and the exponent boundaries on both sides.
var mantissas = [1, 3, 255, 65537, 1431655765, 2147483648, 4294967295];
for (var exponent = 62; exponent <= 84; exponent++) {
    for (var j = 0; j < mantissas.length; j++) {
        var value = Math.pow(2, exponent) + mantissas[j] * Math.pow(2, exponent - 52);
        check(value); check(-value);
    }
}
print('runtime int32 exponents ok');
