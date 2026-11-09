function check(value, expected, label) {
    if (!Object.is(value, expected)) throw new Error(label);
}
function or(left, right) { return left | right; }
var inputs = [
    -2147483648, -65536, -257, -256, -1, -0, 0, 1, 7, 255, 256,
    65535, 2147483647, 2147483648, 4294967295, 4294967296,
    1.5, -1.5, NaN, Infinity, -Infinity
];
var expected = [
    -2147483648, -65536, -257, -256, -1, 0, 0, 1, 7, 255, 256,
    65535, 2147483647, -2147483648, -1, 0,
    1, -1, 0, 0, 0
];
for (var i = 0; i < inputs.length; i++) {
    check(or(inputs[i], 0), expected[i], 'right zero ' + i);
    check(or(inputs[i], -0), expected[i], 'right negative zero ' + i);
    check(or(inputs[i], NaN), expected[i], 'right NaN ' + i);
}
check(or(1023, 511), 1023, 'nonzero mask preserves left');
check(or(-1, 12345), -1, 'negative left preserved');
check(or(256, 1), 257, 'different result');
check(or(0, -0), 0, 'zero sign');
var order = '';
var left = { valueOf: function () { order += 'L'; return -257; } };
var right = { valueOf: function () { order += 'R'; return 0; } };
check(or(left, right), -257, 'object coercion');
if (order !== 'LR') throw new Error('coercion order');
var wrapper = new Number(257);
check(or(wrapper, 0), 257, 'wrapper coercion');
if (typeof or(wrapper, 0) !== 'number' || wrapper.valueOf() !== 257) throw new Error('wrapper identity');
check(or(257n, 0n), 257n, 'BigInt fallback');
var threw = false;
try { or(257n, 0); } catch (e) { threw = e instanceof TypeError; }
if (!threw) throw new Error('mixed BigInt');
print('runtime bit or zero ok');
