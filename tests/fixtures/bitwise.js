function eq(actual, expected) { if (actual !== expected) throw new Error(actual + ' != ' + expected); }

// Hoisting must move only the declaration, not pieces of a shift initializer.
var calls = 0;
function input() { calls++; return -123456789; }
function shifts(count) {
    eq(left, undefined); eq(right, undefined); eq(unsigned, undefined);
    var left = input() << count, right = input() >> count;
    var unsigned = input() >>> count;
    eq(left, -493827156); eq(right, -30864198); eq(unsigned, 1042877626);
    for (var i = 0; i < 2; i++) {
        var mixed = (unsigned >>> (i + 1)) ^ (left << (i + 1));
        eq(mixed, i === 0 ? -634056443 : -2050396770);
    }
    return unsigned;
}
eq(shifts(2), 1042877626); eq(calls, 3);
function nested() { var a = 1 << 4; return function () { var b = a >>> 1; return b; }; }
eq(nested()(), 8);
eq(1 << 32, 1); eq(1 << -1, -2147483648);
eq(-1 >>> 0, 4294967295); eq(-1 >> 0, -1);
eq(4294967297 << 1, 2); eq((1 / 0) >>> 4, 0); eq(NaN >> 0, 0);
var box = { value: -1 }; box.value >>>= 2; eq(box.value, 1073741823);
var x = 3; x <<= 4; x >>= 2; eq(x, 12);
// Bitwise assignments always evaluate the RHS; logical assignments short circuit.
var effects = 0;
function effect() { effects++; return 2; }
x = 1; eq(x |= effect(), 3); eq(effects, 1);
x = 0; eq(x &= effect(), 0); eq(effects, 2);
x = 3; eq(x ^= effect(), 1); eq(effects, 3);
var object = {};
x = object; eq(x ||= effect(), object); eq(effects, 3);
x = 0; eq(x &&= effect(), 0); eq(effects, 3);
x = 1; eq(x &&= object, object);
x = null; eq(x ??= object, object); eq(x ??= effect(), object); eq(effects, 3);
var cell = { value: 1 }, bases = 0, keys = 0;
function base() { bases++; return cell; }
function key() { keys++; return 'value'; }
eq(base()[key()] |= effect(), 3); eq(bases, 1); eq(keys, 1); eq(effects, 4);

var trace = '', value = 4;
var leftObject = { valueOf: function () { trace += 'L'; return value; } };
var rightObject = { valueOf: function () { trace += 'R'; return 1; } };
function left() { trace += 'l'; return leftObject; }
function right() { trace += 'r'; value = 8; return rightObject; }
eq(left() << right(), 16); eq(trace, 'lrLR');
trace = ''; eq(left() >> right(), 4); eq(trace, 'lrLR');
trace = ''; eq(left() >>> right(), 4); eq(trace, 'lrLR');
trace = ''; eq(left() & right(), 0); eq(trace, 'lrLR');
trace = ''; eq(left() | right(), 9); eq(trace, 'lrLR');
trace = ''; eq(left() ^ right(), 9); eq(trace, 'lrLR');
trace = '';
function fail() { trace += 'E'; throw new Error('right operand'); }
try { left() << fail(); } catch (error) { eq(error.message, 'right operand'); }
eq(trace, 'lE');

// Numeric local storage and the generic coercion path must agree at the
// signed/unsigned boundaries, on fractions, and on nonfinite values.
function integerBoundaries() {
    var n = 2147483648;
    eq(n | 0, -2147483648); eq(n >>> 0, 2147483648);
    n = 4294967295;
    eq(n | 0, -1); eq(n >>> 0, 4294967295);
    n = 4294967297.75;
    eq(n | 0, 1); eq(n >>> 0, 1);
    n = 0 - 4294967297.75;
    eq(n | 0, -1); eq(n >>> 0, 4294967295);
    n = 9007199254740991;
    eq(n | 0, -1); eq(n >>> 0, 4294967295);
    n = 9007199254740992;
    eq(n | 0, 0); eq(n >>> 0, 0);
    n = 1e100; eq(n | 0, 0);
    n = 0 / 0; eq(n | 0, 0);
    n = 1 / 0; eq(n >>> 0, 0);
    n = 0 / (0 - 1); eq(n | 0, 0); eq(1 / n, -1 / 0);
    n = 0.75; eq(n | 0, 0); eq(n, 0.75);
}
integerBoundaries();
function mixedInteger(flag) {
    var n = 7.75;
    if (flag) n = { valueOf: function () { trace += 'C'; return 4294967298; } };
    return n >>> 0;
}
trace = ''; eq(mixedInteger(false), 7); eq(trace, '');
eq(mixedInteger(true), 2); eq(trace, 'C');
print('bitwise ok');
