function check(value, label) { if (!value) throw new Error(label); }
function throwsOf(ctor, f) {
  try { f(); } catch (error) { return error instanceof ctor; }
  return false;
}

check(throwsOf(RangeError, function () { BigInt(Infinity); }), 'BigInt(Infinity) is a RangeError');
check(throwsOf(RangeError, function () { BigInt(-Infinity); }), 'BigInt(-Infinity) is a RangeError');
check(throwsOf(RangeError, function () { BigInt(NaN); }), 'BigInt(NaN) is a RangeError');
check(throwsOf(RangeError, function () { BigInt(1.1); }), 'BigInt(1.1) is a RangeError');
check(throwsOf(TypeError, function () { BigInt(undefined); }), 'BigInt(undefined) is a TypeError');
check(throwsOf(TypeError, function () { BigInt(null); }), 'BigInt(null) is a TypeError');
check(throwsOf(TypeError, function () { BigInt(Symbol()); }), 'BigInt(Symbol) is a TypeError');
check(throwsOf(TypeError, function () { new BigInt(1); }), 'new BigInt throws a TypeError');
check(throwsOf(SyntaxError, function () { BigInt('1.5'); }), 'BigInt of a bad string is a SyntaxError');

var calls = 0;
var obj = { valueOf: function () { calls++; return Infinity; } };
check(throwsOf(RangeError, function () { BigInt(obj); }), 'valueOf Infinity is a RangeError');
check(calls === 1, 'valueOf runs once before the RangeError');

check(BigInt(42) === 42n, 'small integer');
check(BigInt(-42) === -42n, 'negative integer');
check(BigInt(-0) === 0n, 'negative zero');
check(BigInt(true) === 1n && BigInt(false) === 0n, 'booleans');
check(BigInt('0x10') === 16n, 'hexadecimal string');
check(BigInt(2 ** 53) === 9007199254740992n, 'integer at 2^53');
check(BigInt(2 ** 70) === 1180591620717411303424n, 'exact value above 2^63');
check(BigInt(-(2 ** 70)) === -1180591620717411303424n, 'exact negative value above 2^63');
check(BigInt(1e21) === 1000000000000000000000n, 'exact value of 1e21');
check(BigInt(2 ** 1023) === 2n ** 1023n, 'exact value near the largest finite power of two');
check(BigInt.length === 1 && BigInt.name === 'BigInt', 'BigInt metadata');
