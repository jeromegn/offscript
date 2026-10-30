// == compares two Numbers or two Objects directly, and numeric locals compare
// proven Numbers in f64; every other pairing keeps the coercing algorithm.
function check(value, label) { if (!value) throw new Error(label); }
var o = {}, p = {};
check(o == o && !(o == p) && o != p && !(o != o), 'object identity');
check(1 == 1 && !(1 == 2) && !(NaN == NaN) && NaN != NaN && 0 == -0, 'numbers');
check(1 == '1' && '1' == 1 && null == undefined && !(null == 0) && 0 == false && '' == 0, 'coercions');
check(({ valueOf: function () { return 3; } }) == 3, 'object to primitive');
check(1n == 1 && 1 == 1n && !(2n == 1), 'BigInt and Number');
var wrapper = new Number(4);
check(wrapper == 4 && !(wrapper == new Number(4)), 'wrappers compare by value with primitives, by identity with objects');
function loop(n) { var c = 0; for (var i = 0; i < n; i++) { if (i == 5) c++; if (i != 7) c++; if (i / 0 == Infinity) c++; } return c; }
check(loop(10) === 19, 'proven loose comparisons');
function mixedEq(x) { var k = 3; return [k == x, k != x]; }
check(mixedEq('3').join() === 'true,false' && mixedEq(4).join() === 'false,true', 'one proven operand');
check(mixedEq({ valueOf: function () { return 3; } }).join() === 'true,false' && mixedEq(3n).join() === 'true,false', 'one proven operand coerces the other');
check(mixedEq(undefined).join() === 'false,true' && mixedEq(null).join() === 'false,true', 'nullish operand');
print('loose equality fast paths ok');
