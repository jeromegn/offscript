function check(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': ' + actual);
}
function or(left, right) { return left | right; }
function ushr(left, right) { return left >>> right; }
// Compute the expected results arithmetically so both boxed and numeric-local
// bitwise paths are checked independently, including signed zero and NaNs.
function int32(value) {
    if (!Number.isFinite(value) || value === 0) return 0;
    var result = Math.trunc(value) % 4294967296;
    if (result < 0) result += 4294967296;
    if (result >= 2147483648) result -= 4294967296;
    return result === 0 ? 0 : result;
}
var masks = [0, -0, NaN, Infinity, -Infinity, Number.MIN_VALUE,
    -Number.MIN_VALUE, 0.5, -0.5, 4294967296, -4294967296];
var values = [0, -0, -1, 257, 2147483648, 4294967295,
    65537.75, -65537.75, NaN, Infinity, -Infinity, 1e100];
for (var i = 0; i < masks.length; i++) {
    for (var j = 0; j < values.length; j++) {
        var signed = int32(values[j]);
        var unsigned = signed < 0 ? signed + 4294967296 : signed;
        check(or(values[j], masks[i]), signed, 'or ' + i + ',' + j);
        check(ushr(values[j], masks[i]), unsigned, 'ushr ' + i + ',' + j);
    }
}
// Distinct NaN payloads must take the same conversion path as ordinary NaN.
var buffer = new ArrayBuffer(8);
var view = new DataView(buffer);
var nanBits = [[0x7ff00000, 1], [0x7ff80000, 0], [0xfff00000, 1], [0xfff80000, 123]];
for (var i = 0; i < nanBits.length; i++) {
    view.setUint32(0, nanBits[i][0]);
    view.setUint32(4, nanBits[i][1]);
    var nan = view.getFloat64(0);
    check(or(-1, nan), -1, 'or nan payload ' + i);
    check(ushr(-1, nan), 4294967295, 'ushr nan payload ' + i);
}
var order = '';
var left = { valueOf: function () { order += 'L'; return -1; } };
var right = { valueOf: function () { order += 'R'; return -0; } };
check(or(left, right), -1, 'or objects');
check(order, 'LR', 'or coercion order');
order = '';
check(ushr(left, right), 4294967295, 'ushr objects');
check(order, 'LR', 'ushr coercion order');
print('runtime bitwise zero ok');
