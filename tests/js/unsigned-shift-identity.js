function check(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label);
}
// Keep both operands polymorphic so these operations also exercise the
// boxed runtime helper, rather than only a compiler-proven numeric path.
function ushr(left, right) { return left >>> right; }
var inputs = [
    -2147483648, -257, -1, -0, 0, 1, 255, 256, 2147483647,
    -2147483649, 2147483648, 4294967295, 4294967296,
    -1.75, 1.75, Number.MIN_VALUE, -Number.MIN_VALUE,
    NaN, Infinity, -Infinity, 9007199254740991, 1e100
];
var expected = [
    2147483648, 4294967039, 4294967295, 0, 0, 1, 255, 256, 2147483647,
    2147483647, 2147483648, 4294967295, 0,
    4294967295, 1, 0, 0, 0, 0, 0, 4294967295, 0
];
for (var i = 0; i < inputs.length; i++) {
    check(ushr(inputs[i], 0), expected[i], 'positive zero ' + i);
    check(ushr(inputs[i], -0), expected[i], 'negative zero ' + i);
    check(ushr(inputs[i], 2), Math.floor(expected[i] / 4), 'nonzero shift ' + i);
    check(ushr(inputs[i], 32), expected[i], 'modulo count ' + i);
    check(ushr(inputs[i], -32), expected[i], 'negative modulo count ' + i);
    check(inputs[i], inputs.slice()[i], 'operand unchanged ' + i);
}
check(ushr('257', 0), 257, 'string conversion');
check(ushr(null, 0), 0, 'null conversion');
check(ushr(undefined, 0), 0, 'undefined conversion');
check(ushr(true, 0), 1, 'boolean conversion');
var bigintThrew = false;
try { ushr(257n, 0n); } catch (error) { bigintThrew = error instanceof TypeError; }
check(bigintThrew, true, 'unsigned BigInt throws');
var order = '';
var left = { valueOf: function () { order += 'L'; return 257; } };
var right = { valueOf: function () { order += 'R'; return -0; } };
check(ushr(left, right), 257, 'object conversion');
check(order, 'LR', 'conversion order');
var wrapper = new Number(257);
check(ushr(wrapper, 0), 257, 'wrapper conversion');
wrapper.extra = 9;
check(new Number(ushr(wrapper, 0)).extra, undefined, 'wrapper identity');
var threw = false;
try { ushr(257n, 0); } catch (error) { threw = error instanceof TypeError; }
check(threw, true, 'mixed bigint throws');
threw = false;
try { ushr(Symbol('x'), 0); } catch (error) { threw = error instanceof TypeError; }
check(threw, true, 'symbol throws');
print('unsigned shift identity ok');
