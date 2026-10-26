function eq(actual, expected) { if (actual !== expected && !(actual !== actual && expected !== expected)) throw new Error(actual + ' != ' + expected); }
eq('abc'.charAt(), 'a'); eq('abc'.charCodeAt(), 97);
eq('abc'.charAt(1.9), 'b'); eq('abc'.charAt(-0.9), 'a');
eq('abc'.charAt(-1), ''); eq('abc'.charAt(3), '');
eq(''.charCodeAt(0), NaN); eq('abc'.charCodeAt(1 / 0), NaN);
eq('abc'.charAt(-1 / 0), ''); eq('abc'.charCodeAt(NaN), 97);
var text = 'A\uD83D\uDE00\uD800Z';
eq(text.length, 5); eq(text.charCodeAt(1), 55357); eq(text.charCodeAt(2), 56832);
eq(text.charAt(3).charCodeAt(0), 55296);
eq(String.fromCharCode(65, 55357, 56832, 55296, 90), text);
var named = { '\uD800': 42 }; eq(named[String.fromCharCode(55296)], 42);
eq(String.fromCharCode(), ''); eq(String.fromCharCode(-1.9).charCodeAt(0), 65535);
eq(String.fromCharCode(65536, 1 / 0, NaN), '\u0000\u0000\u0000');
eq(String.fromCharCode(4294967361).charCodeAt(0), 65);
eq(String.prototype.charAt.call(1234, 2), '3');
eq(String.prototype.charCodeAt.call({ toString: function () { return 'z'; } }, 0), 122);
var trace = '';
var receiver = { toString: function () { trace += 'S'; return 'abc'; } };
var index = { valueOf: function () { trace += 'I'; return 1; } };
eq(String.prototype.charAt.call(receiver, index), 'b'); eq(trace, 'SI');
trace = ''; eq(String.prototype.charCodeAt.call(receiver, index), 98); eq(trace, 'SI');
function typeError(body) {
    var caught = false;
    try { body(); } catch (error) { caught = error.name === 'TypeError'; }
    eq(caught, true);
}
trace = ''; typeError(function () { String.prototype.charAt.call(null, index); }); eq(trace, '');
typeError(function () { String.prototype.charCodeAt.call(undefined, index); }); eq(trace, '');
typeError(function () { String.prototype.charAt.apply(null, [index]); }); eq(trace, '');
typeError(function () { 'a'.charCodeAt(1n); });
typeError(function () { String.fromCharCode(Symbol('code')); });
typeError(function () { String.fromCharCode(1n); });
trace = '';
eq(String.fromCharCode({ valueOf: function () { trace += 'A'; return 65; } },
    { valueOf: function () { trace += 'B'; return 66; } }), 'AB'); eq(trace, 'AB');
print('string characters ok');
