// Bitwise operators call one helper per operator; numeric locals convert
// proven Numbers inline and test only the other operand. Coercion order,
// BigInt operands and mixing errors must be unchanged.
function check(value, label) { if (!value) throw new Error(label); }

function lcg() { var x = 1; for (var i = 0; i < 40; i++) x = (x * 1664525 + 1013904223) >>> 0; return x; }
check(lcg() === 3055474921, 'proven unsigned shift keeps the full 32-bit range');

function proven() {
    var s = 0;
    for (var i = 0; i < 100; i++) { s = (s + (i << 3) ^ (i >> 1)) | 0; s = s & 0xffff; }
    return [s, ~s, -1 >>> 28, 1 << 31, (1 << 31) >> 31, 4294967295 | 0, 2.9 | 0, -2.9 | 0,
            NaN | 0, Infinity & 1, 1e21 | 0, -0 | 0, 1 << 33, 1 >>> 32, -1 >> 40];
}
check(proven().join() === '39664,-39665,15,-2147483648,-1,-1,2,-2,0,0,-559939584,0,2,1,-1', 'proven results ' + proven().join());

// One proven operand: the other may be any value.
function mixed(x) { var m = x & 0xff; var n = x >>> 1; var o = ~x; var p = 7; p ^= x; p <<= 1; return [m, n, o, p]; }
check(mixed(0x1234).join() === [0x34, 0x91a, ~0x1234, (7 ^ 0x1234) << 1].join(), 'mixed numbers');
check(mixed('18').join() === '18,9,-19,42', 'mixed numeric string');
check(mixed({ valueOf: function () { return 3; } }).join() === '3,1,-4,8', 'mixed object');
check(mixed(undefined).join() === '0,0,-1,14', 'mixed undefined');
var mixedThrew = false;
try { mixed(5n); } catch (error) { mixedThrew = error instanceof TypeError; }
check(mixedThrew, 'BigInt mixed with a proven Number throws');

check((5n & 3n) === 1n && (5n | 2n) === 7n && (5n ^ 1n) === 4n, 'BigInt logic');
check((1n << 3n) === 8n && (-5n >> 1n) === -3n && ~1n === -2n, 'BigInt shifts and not');
var ushrThrew = false;
try { 1n >>> 1n; } catch (error) { ushrThrew = error instanceof TypeError; }
check(ushrThrew, 'BigInt unsigned shift throws');
var big = 6n; big &= 3n; big <<= 2n;
check(big === 8n, 'BigInt compound assignment');

var order = '';
var left = { valueOf: function () { order += 'L'; return 6; } };
var right = { valueOf: function () { order += 'R'; return 3; } };
check((left & right) === 2 && (left >>> right) === 0 && order === 'LRLR', 'operands are coerced in order after evaluation');
order = '';
var target = { get v() { order += 'g'; return left; } };
target.v |= right;
check(order === 'gLR', 'compound assignment reads, then coerces both operands');
print('bitwise number paths ok');
