function check(value, label) { if (!value) throw new Error(label); }
function compare(a, b) { return [a < b, a <= b, a > b, a >= b].join(); }
var values = [-Infinity, -2147483648, -1, -0, 0, Number.MIN_VALUE, 1, 255, Infinity, NaN];
var ranks = [0, 1, 2, 3, 3, 4, 5, 6, 7, -1];
for (var i = 0; i < values.length; i++) {
    for (var j = 0; j < values.length; j++) {
        var a = ranks[i], b = ranks[j];
        var ordered = a >= 0 && b >= 0;
        var expected = [ordered && a < b, ordered && a <= b, ordered && a > b, ordered && a >= b].join();
        check(compare(values[i], values[j]) === expected, 'numeric order ' + i + ',' + j);
    }
}
check(compare('2', '10') === 'false,false,true,true', 'lexical order');
check(compare('2', 10) === 'true,true,false,false', 'numeric string');
check(compare(2n, 10) === 'true,true,false,false', 'mixed bigint');
check(compare(2n, NaN) === 'false,false,false,false', 'bigint and NaN');
var order = '';
var left = { valueOf: function () { order += 'L'; return 2; } };
var right = { valueOf: function () { order += 'R'; return 10; } };
check(compare(left, right) === 'true,true,false,false', 'coerced order');
check(order === 'LRLRLRLR', 'all operators coerce left before right');
check(compare(new Number(NaN), 0) === 'false,false,false,false', 'boxed NaN');
print('number relational order ok');
