// Validated literals can defer matcher/capture metadata without changing their
// identity, reflection, per-object lastIndex, first match, or eviction recovery.
function same(actual, expected, label) {
    if (actual !== expected) throw new Error(label + ': ' + actual + ' !== ' + expected);
}
var unused = /(?<word>ab+)(c)?/dgi;
same(unused.source, '(?<word>ab+)(c)?', 'source before use');
same(unused.flags, 'dgi', 'flags before use');
same(unused.lastIndex, 0, 'lastIndex before use');
same(Object.getOwnPropertyDescriptor(unused, 'lastIndex').writable, true, 'lastIndex descriptor');
var match = unused.exec('zABBC');
same(match[0], 'ABBC', 'first match');
same(match[1], 'ABB', 'first capture');
same(match[2], 'C', 'optional capture');
same(match.groups.word, 'ABB', 'named capture');
same(match.indices[1].join(','), '1,4', 'capture indices');
same(match.indices.groups.word.join(','), '1,4', 'named indices');
same(unused.lastIndex, 5, 'first lastIndex');
function literalSite() { return /(?<letter>a)(b)?/gy; }
var first = literalSite(), second = literalSite();
same(first === second, false, 'distinct literal objects');
first.lastIndex = 1;
same(first.exec('zab').groups.letter, 'a', 'shared record first object');
same(second.lastIndex, 0, 'independent lastIndex');
same(second.test('ab'), true, 'shared record second object');
same(second.lastIndex, 2, 'second lastIndex');
var beyond = /(?<value>x)/g;
beyond.lastIndex = 100;
same(beyond.exec('x'), null, 'out of range before first match');
same(beyond.lastIndex, 0, 'out of range resets index');
same(beyond.exec('x').groups.value, 'x', 'match after out of range');
same('a1b22'.replace(/(?<digit>\d+)/g, '[$<digit>]'), 'a[1]b[22]', 'named substitution');
same('a1b2'.replace(/(\d)/g, function (whole, digit) {
    same(/(?<nested>x)/.exec('x').groups.nested, 'x', 'reentrant matching');
    return digit + digit;
}), 'a11b22', 'functional replacement');
same('a1b2'.split(/(\d)/).join('|'), 'a|1|b|2|', 'split captures');
same(Array.from('ab ab'.matchAll(/(?<word>ab)/g), function (m) { return m.groups.word; }).join(','), 'ab,ab', 'matchAll captures');
same(/(?<empty>)/.exec('').groups.empty, '', 'empty subject named capture');
same(''.split(/(?:)/).length, 0, 'empty split');
same(/\u{1F600}/u.test('\uD83D\uDE00'), true, 'Unicode first match');
same(/\p{ASCII}+/u.exec('abc')[0], 'abc', 'Unicode property first match');
var wide = /(?<wide>q+)([0-9]+)/di;
var wideText = 'q'.repeat(1048576) + '42';
var wideMatch = wide.exec(wideText);
same(wideMatch.groups.wide.length, 1048576, 'large first capture');
same(wideMatch.indices.groups.wide.join(','), '0,1048576', 'large named indices');
same(wideMatch[2], '42', 'capture after large subject');
var clone = new RegExp(/(?<cloned>a)/g);
same(clone.exec('a').groups.cloned, 'a', 'constructor from unused literal');
var compiled = /old/;
compiled.compile('(?<changed>b)', 'g');
same(compiled.exec('b').groups.changed, 'b', 'compile replaces unused record');
var threw = false;
try { new RegExp('['); } catch (error) { threw = error instanceof SyntaxError; }
same(threw, true, 'constructor validates immediately');
// The bounded engine cache may evict a materialized literal's program.
var retained = /(?<kept>keep)/;
same(retained.exec('keep').groups.kept, 'keep', 'before eviction');
for (var i = 0; i < 1030; i++) new RegExp('evict' + i).test('');
same(retained.exec('keep').groups.kept, 'keep', 'after eviction');
// Invalid literal grammar remains an early error, before preceding effects.
var indirectEval = globalThis.eval;
var invalidLiteralEffect = 0;
if (typeof indirectEval === 'function') {
    threw = false;
    try { indirectEval('invalidLiteralEffect = 1; /(a/;'); }
    catch (error) { threw = error instanceof SyntaxError; }
    same(threw, true, 'invalid literal early error');
    same(invalidLiteralEffect, 0, 'invalid literal has no effects');
}
print('lazy regexp literals ok');
