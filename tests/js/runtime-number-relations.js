function check(value, expected, label) {
    if (value !== expected) throw new Error(label);
}
var values = [-Infinity, -1, -Number.MIN_VALUE, -0, 0, Number.MIN_VALUE, 1, Infinity, NaN];
var ranks = [0, 1, 2, 3, 3, 4, 5, 6, -1];
function compare(x, y, a, b) {
    var ordered = a >= 0 && b >= 0;
    check(x < y, ordered && a < b, 'less than');
    check(x > y, ordered && a > b, 'greater than');
    check(x <= y, ordered && a <= b, 'less than or equal');
    check(x >= y, ordered && a >= b, 'greater than or equal');
}
for (var i = 0; i < values.length; i++) {
    for (var j = 0; j < values.length; j++) compare(values[i], values[j], ranks[i], ranks[j]);
}
var order = '';
var left = { valueOf: function () { order += 'L'; return Infinity; } };
var right = { valueOf: function () { order += 'R'; return NaN; } };
check(left < right, false, 'object less');
check(left > right, false, 'object greater');
check(left <= right, false, 'object less equal');
check(left >= right, false, 'object greater equal');
check(order, 'LRLRLRLR', 'conversion order');
compare(new Number(-0), new Number(0), 3, 3);
check(1n < Infinity, true, 'BigInt infinity fallback');
check(1n >= NaN, false, 'BigInt unordered fallback');
check('10' < '2', true, 'string comparison fallback');
print('runtime number relations ok');
