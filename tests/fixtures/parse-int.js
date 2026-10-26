function eq(actual, expected) {
    if (actual !== expected && !(actual !== actual && expected !== expected)) throw new Error(actual + ' != ' + expected);
    if (actual === 0 && 1 / actual !== 1 / expected) throw new Error('wrong zero sign');
}
eq(Number.parseInt, parseInt);
eq(parseInt(), NaN); eq(parseInt(''), NaN); eq(parseInt('+'), NaN); eq(parseInt('x', 16), NaN);
eq(parseInt('  -0xFjunk'), -15); eq(parseInt('+0Xf', 16), 15);
eq(parseInt('0x', 16), NaN); eq(parseInt('0xF', 10), 0); eq(parseInt('0b11'), 0);
eq(parseInt('08'), 8); eq(parseInt('12.9tail'), 12); eq(parseInt('1e6'), 1);
eq(parseInt('-0'), -0); eq(parseInt('-000', 2), -0);
eq(parseInt('10', 1), NaN); eq(parseInt('10', 37), NaN); eq(parseInt('10', -2), NaN);
eq(parseInt('10', 4294967298), 2); eq(parseInt('10', 2.9), 2);
eq(parseInt('0xf', NaN), 15); eq(parseInt('0xf', 1 / 0), 15);
eq(parseInt('Zz!', 36), 1295); eq(parseInt(12.75), 12); eq(parseInt(123n), 123);
eq(parseInt('\uFEFF\u2000\u2028\u00A0-42'), -42);
eq(parseInt('\u180E42'), NaN); eq(parseInt('\u008542'), NaN);
eq(parseInt('9007199254740993'), 9007199254740992);
eq(parseInt('9007199254740995'), 9007199254740996);
eq(parseInt('18446744073709551615'), 18446744073709551616);
eq(parseInt('ffffffffffffffff', 16), 18446744073709551616);
eq(parseInt('20000000000001', 16), 9007199254740992);
eq(parseInt('20000000000003', 16), 9007199254740996);
var huge = '1'; for (var i = 0; i < 1100; i++) huge += '0';
eq(parseInt(huge, 2), 1 / 0); eq(parseInt('-' + huge, 2), -1 / 0);
eq(Number(), 0); eq(Number(0n), 0); eq(Number(-9007199254740995n), -9007199254740996);
eq(Number({ valueOf: function () { return 9007199254740993n; } }), 9007199254740992);
eq(Number('\uFEFF  42 \u2000'), 42);
var trace = '';
var text = { toString: function () { trace += 'S'; return '12'; } };
var radix = { valueOf: function () { trace += 'R'; return 16; } };
eq(parseInt(text, radix), 18); eq(trace, 'SR');
function typeError(body) {
    var caught = false;
    try { body(); } catch (error) { caught = error.name === 'TypeError'; }
    eq(caught, true);
}
trace = ''; typeError(function () { parseInt(Symbol('s'), radix); }); eq(trace, '');
typeError(function () { parseInt('12', 2n); });
print('parse int ok');
