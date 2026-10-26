var assertions = 0;
function eq(actual, expected) {
    assertions++; if (actual !== expected) throw new Error('string assertion ' + assertions + ': ' + actual + ' != ' + expected);
}
var literals = ['', 'a', 'abc', '\u00e9', '\ud83d\ude00', '\ud800', 'a\u0000b'];
for (var i = 0; i < literals.length; i++) {
    for (var j = 0; j < literals.length; j++) {
        for (var mode = 0; mode < 4; mode++) {
            var left = (mode & 1) ? String(literals[i]) : literals[i];
            var right = (mode & 2) ? String(literals[j]) : literals[j];
            var joined = left + right;
            eq(joined.length, left.length + right.length);
            for (var n = 0; n < left.length; n++) eq(joined.charCodeAt(n), left.charCodeAt(n));
            for (var n = 0; n < right.length; n++) eq(joined.charCodeAt(left.length + n), right.charCodeAt(n));
        }
    }
}
eq('value=' + 42, 'value=42'); eq(42 + 'value', '42value');
eq('' + true, 'true'); eq(false + '', 'false'); eq('' + null, 'null');
eq(undefined + '', 'undefined'); eq('' + -0, '0'); eq('' + 21n, '21');
var dynamic = String('\ud83d\ude00');
eq(`a${dynamic}\ud800`, 'a\ud83d\ude00\ud800');
var trace = '';
var left = { valueOf: function() { trace += 'L'; return 'left'; } };
var right = { valueOf: function() { trace += 'R'; return 'right'; } };
eq(left + right, 'leftright'); eq(trace, 'LR');
function typeError(body) {
    var caught = false;
    try { body(); } catch (e) { caught = e.name === 'TypeError'; }
    eq(caught, true);
}
right.valueOf = function() { trace += 'R'; return Symbol('right'); };
trace = ''; typeError(function() { return left + right; }); eq(trace, 'LR');
left.valueOf = function() { trace += 'L'; return Symbol('left'); };
right.valueOf = function() { trace += 'R'; return 'right'; };
trace = ''; typeError(function() { return left + right; }); eq(trace, 'LR');
left = {}; right = {};
left[Symbol.toPrimitive] = function(hint) { trace += 'L'; eq(hint, 'default'); return 'one'; };
right[Symbol.toPrimitive] = function(hint) { trace += 'R'; eq(hint, 'default'); return 2; };
trace = ''; eq(left + right, 'one2'); eq(trace, 'LR');
print('string concatenation ok');
