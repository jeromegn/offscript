// RegExp fast paths (docs/regexp-engine.md): start predicates over code
// units, fused literals, lookarounds on the shared backtrack stack, the
// program cache, the four subject buffers and the RegExp protector.
function check(label, actual, expected) {
  if (actual !== expected) throw new Error(label + ': got ' + actual + ', expected ' + expected);
}
function show(m) { return m === null ? 'null' : m.index + ':' + Array.prototype.join.call(m, '|'); }

// Start predicates: literal prefixes, first-unit sets, nullable patterns.
check('literal', show(/foo\d/.exec('xx fo foo foo7')), '10:foo7');
check('literal prefix of alternatives', show(/abc|abd/.exec('ab abd')), '3:abd');
check('set of first units', show(/(?:^|\s+)ba(?:\s+|$)/.exec('xba ba')), '3: ba');
check('nullable', 'a,b'.replace(/x*/g, '-'), '-a-,-b-');
check('assertion before literal', show(/\bfoo\b/.exec('afoo foo')), '5:foo');
check('lookbehind before literal', show(/(?<=\$)\d+/.exec('4 $12')), '3:12');
check('icase', show(/%2R/i.exec('%2r')), '0:%2r');
check('sticky', show(/b/y.exec('ab')), 'null');
var sticky = /b/y; sticky.lastIndex = 1;
check('sticky at index', show(sticky.exec('ab')), '1:b');
check('anchored', show(/^ab/.exec('xab')), 'null');
// Unicode mode: a trail surrogate inside a pair is not a start position.
check('unicode trail', show(/\uDE00/u.exec('😀\uDE00')), '2:\uDE00');
check('code units', show(/\uDE00/.exec('😀')), '1:\uDE00');
check('supplementary', show(/\u{1F600}/u.exec('a\u{1F600}')), '1:\u{1F600}');
check('lone lead', show(/\uD83D/u.exec('😀\uD83D')), '2:\uD83D');
check('fused literal in lookbehind', show(/(?<=abc)d/.exec('abd abcd')), '7:d');
check('negated lookbehind', 'xab ab'.replace(/(?<!x)ab/g, '_'), 'xab _');
check('lookaround captures', show(/(?=(a+))a*b\1/.exec('baaabac')), '3:aba|a');
check('negative lookahead captures', show(/(?!(a)b)(\w)/.exec('abc')), '1:b||b');
check('latin-1 bracket', 'café É'.replace(/[à-ÿ]/g, '#'), 'caf# É');
check('inverted bracket', 'aĀb'.replace(/[^a-z]/g, '#'), 'a#b');

// More programs than the old 64-entry cache, cycled twice.
var sum = 0;
for (var pass = 0; pass < 2; pass++) {
  for (var i = 0; i < 150; i++) {
    var re = new RegExp('k' + i + '(\\d)');
    var m = re.exec('k' + i + '7');
    sum += m ? Number(m[1]) : 100;
  }
}
check('program cache', sum, 2100);

// Subjects: one long source matched between several short strings, and
// slices of it.
var source = '';
for (var j = 0; j < 2000; j++) source += 'w' + j + (j % 10 == 0 ? '\n' : ' ');
var word = /w(\d+)/g, digits = /\d+/, total = 0;
word.lastIndex = 0;
var found;
while ((found = word.exec(source)) !== null) {
  total += Number(found[1]);
  if (found[1].length == 3) {
    total += digits.exec('a' + found[1])[0].length;
    total += digits.exec(found[1] + 'b')[0].length;
    total += /z/.test('abc ' + j) ? 1 : 0;
  }
}
check('long source between short strings', total, 1999000 + 900 * 6);
var rest = source.slice(5000);
check('slice', show(/w19\d\d/.exec(rest)), (rest.indexOf('w1900')) + ':w1900');

// The protector: flags are read through the getters once they change.
var re2 = /a/g;
check('replace global', 'aXa'.replace(re2, 'b'), 'bXb');
check('replace once', 'aXa'.replace(/a/, '$&$&'), 'aaXa');
check('replace once function', 'x1y2'.replace(/(\d)/, function (m, d, at, s) { return '<' + d + at + s.length + '>'; }), 'x<114>y2');
check('replace named', '2024-05'.replace(/(?<y>\d+)-(?<m>\d+)/, '$<m>/$<y>'), '05/2024');
var calls = 0;
var own = /a/g;
Object.defineProperty(own, 'flags', { get: function () { calls++; return ''; } });
check('own flags', 'aXa'.replace(own, 'b'), 'bXa');
check('own flags read', calls, 1);
var lastIndexReads = 0;
var tracked = /a/;
tracked.lastIndex = { valueOf: function () { lastIndexReads++; return 0; } };
check('replace once lastIndex', 'xa'.replace(tracked, 'b'), 'xb');
check('lastIndex read', lastIndexReads, 1);
var original = Object.getOwnPropertyDescriptor(RegExp.prototype, 'global');
Object.defineProperty(RegExp.prototype, 'global', { get: function () { return false; }, configurable: true });
check('patched global getter', 'aXa'.replace(/a/g, 'b'), 'bXa');
check('patched global match', String('aXa'.match(/a/g)), 'a');
Object.defineProperty(RegExp.prototype, 'global', original);
check('restored global getter', 'aXa'.replace(/a/g, 'b'), 'bXb');
var exec = RegExp.prototype.exec;
RegExp.prototype.exec = function (s) { return null; };
check('patched exec', 'aXa'.replace(/a/, 'b'), 'aXa');
RegExp.prototype.exec = exec;
check('restored exec', 'aXa'.replace(/a/, 'b'), 'bXa');
class Sub extends RegExp {}
check('subclass', 'aXa'.replace(new Sub('a', 'g'), 'b'), 'bXb');
var execs = 0;
class Counting extends RegExp { exec(s) { execs++; return super.exec(s); } }
check('subclass exec', 'aXa'.replace(new Counting('a'), 'b'), 'bXa');
check('subclass exec calls', execs, 1);
print('ok');
