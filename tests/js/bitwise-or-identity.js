function check(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label);
}
// Keep both operands polymorphic so these operations also exercise the
// boxed runtime helper, rather than only a compiler-proven numeric path.
function or(left, right) { return left | right; }
var inputs = [
    -2147483648, -257, -1, -0, 0, 1, 255, 256, 2147483647,
    -2147483649, 2147483648, 4294967295, 4294967296,
    -1.75, 1.75, Number.MIN_VALUE, -Number.MIN_VALUE,
    NaN, Infinity, -Infinity, 9007199254740991, 1e100
];
var expected = [
    -2147483648, -257, -1, 0, 0, 1, 255, 256, 2147483647,
    2147483647, -2147483648, -1, 0,
    -1, 1, 0, 0, 0, 0, 0, -1, 0
];
for (var i = 0; i < inputs.length; i++) {
    check(or(inputs[i], 0), expected[i], 'positive zero ' + i);
    check(or(inputs[i], -0), expected[i], 'negative zero ' + i);
    check(or(inputs[i], 2), expected[i] | 2, 'nonzero mask ' + i);
    check(inputs[i], inputs.slice()[i], 'operand unchanged ' + i);
}
check(or('257', 0), 257, 'string conversion');
check(or(null, 0), 0, 'null conversion');
check(or(undefined, 0), 0, 'undefined conversion');
check(or(true, 0), 1, 'boolean conversion');
check(or(257n, 0n), 257n, 'bigint');
var order = '';
var left = { valueOf: function () { order += 'L'; return 257; } };
var right = { valueOf: function () { order += 'R'; return -0; } };
check(or(left, right), 257, 'object conversion');
check(order, 'LR', 'conversion order');
var wrapper = new Number(257);
check(or(wrapper, 0), 257, 'wrapper conversion');
wrapper.extra = 9;
check(new Number(or(wrapper, 0)).extra, undefined, 'wrapper identity');
var threw = false;
try { or(257n, 0); } catch (error) { threw = error instanceof TypeError; }
check(threw, true, 'mixed bigint throws');
threw = false;
try { or(Symbol('x'), 0); } catch (error) { threw = error instanceof TypeError; }
check(threw, true, 'symbol throws');
print('bitwise or identity ok');
