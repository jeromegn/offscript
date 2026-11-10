// Computed strings compared with literals: every length parity, the
// difference in each position, ropes, slices and two-byte text.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
var lits = ['', 'a', 'ab', 'abc', 'abcd', 'Identifier', 'MemberExpression', 'é', 'aé', 'ü1'];
function built(s) { return s.split('').join(''); }
show('equal', lits.map(function (l) { return built(l) === l; }));
var lit = 'Identifier', diffs = [];
for (var i = 0; i < lit.length; i++) diffs.push((lit.slice(0, i) + 'X' + lit.slice(i + 1)) === 'Identifier');
show('one unit differs', diffs);
var rope = ''; for (var i = 0; i < 10; i++) rope += 'Identifier'[i];
show('rope', [rope === 'Identifier', rope === 'Identifiex', ('Ident' + 'ifier') === 'Identifier']);
var long = 'xMemberExpressionx';
show('slices', [long.slice(1, 17) === 'MemberExpression', long.slice(1, 16) === 'MemberExpressio', long.slice(0, 16) === 'MemberExpression']);
show('two-byte', [built('aé') === 'aé', built('ae') === 'aé', ('a' + 'é') === 'aé', ('Āb') === 'Āb']);
show('loose', [built('ab') == 'ab', built('ab') != 'ab']);
var t = ['Ident', 'ifier'].join(''), n = 0;
for (var i = 0; i < 100; i++) if (t === 'Identifier') n++;
show('loop', n);
var keys = { Identifier: 1 };
show('as key', [built('Identifier') in keys, keys[built('Identifier')]]);
