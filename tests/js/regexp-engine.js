function check(value, label) { if (!value) throw new Error(label); }

// Literals share one compiled record per site but are distinct objects.
var literals = [];
for (var i = 0; i < 3; i++) literals.push(/a(b)?c/g);
check(literals[0] !== literals[1] && literals[1].lastIndex === 0, 'literal evaluation creates fresh objects');
var match = literals[0].exec('xxacabc');
check(match.index === 2 && match[0] === 'ac' && match[1] === undefined && match.input === 'xxacabc', 'exec result');
check(literals[0].lastIndex === 4 && literals[1].lastIndex === 0, 'global lastIndex is per object');
check(String(match) === 'ac,' && match.length === 2, 'match arrays with named properties stringify');

// Named groups, duplicate names in alternatives and match indices.
var date = /(?<year>\d{4})-(?<month>\d\d)/d.exec('on 2024-05');
check(date.groups.year === '2024' && Object.getPrototypeOf(date.groups) === null, 'groups object');
check(date.indices[0][0] === 3 && date.indices[0][1] === 10 && date.indices.groups.month[0] === 8, 'indices');
var either = /(?<x>a)|(?<x>b)/.exec('b');
check(either.groups.x === 'b' && Object.keys(either.groups).join() === 'x', 'duplicate named groups');

// Unicode mode, property escapes, sets, case folding and lookbehind.
check(/^.$/u.test('😀') && !/^.$/.test('😀'), 'code point matching');
check(/\p{Script=Greek}/u.test('α') && !/\p{Lu}/u.test('a'), 'property escapes');
check(/[\p{L}--[a-z]]/v.test('A') && !/[\p{L}--[a-z]]/v.test('a'), 'v-flag set difference');
check(/K/i.test('k') === false && /K/iu.test('k'), 'simple versus full case folding');
check('$10 and $20'.replace(/(?<=\$)\d+/g, 'N') === '$N and $N', 'lookbehind');
var sticky = /b/y;
check(sticky.exec('ab') === null && sticky.lastIndex === 0, 'sticky matches only at lastIndex');
sticky.lastIndex = 1;
check(sticky.exec('ab')[0] === 'b' && sticky.lastIndex === 2, 'sticky advances lastIndex');

// String protocol methods.
check('a1b22c333'.replace(/\d+/g, function (m, offset) { return '<' + m.length + '@' + offset + '>'; }) ===
  'a<1@1>b<2@3>c<3@6>', 'functional replace');
check('John Smith'.replace(/(?<first>\w+) (?<last>\w+)/, '$<last>, $1 $$ $&') === 'Smith, John $ John Smith', 'replacement patterns');
check('a,b;;c'.split(/[,;]/).join('|') === 'a|b||c' && 'abc'.split(/(b)/).join('|') === 'a|b|c', 'split');
check('aXbXc'.split(/x/i, 2).join() === 'a,b', 'split limit');
check('abcabc'.match(/b/g).join() === 'b,b' && 'abc'.search(/c/) === 2, 'match and search');
check('a.b'.match('.')[0] === 'a' && 'xyz'.search('y|z') === 1, 'string patterns create a RegExp');
var all = [];
for (var m of 'a1b2c3'.matchAll(/[a-z](\d)/g)) all.push(m[1] + '@' + m.index);
check(all.join() === '1@0,2@2,3@4', 'matchAll');
check('x'.replaceAll(/(?:)/g, '-') === '-x-', 'empty global matches advance');

// Constructor, accessors and errors.
var copy = new RegExp(/ab/gi, 'm');
check(copy.source === 'ab' && copy.flags === 'm' && RegExp(copy) === copy && RegExp(copy, 'g') !== copy, 'constructor from RegExp');
check(String(new RegExp('a/b', 'gu')) === '/a\\/b/gu' && new RegExp('').source === '(?:)', 'source escaping');
check(RegExp.prototype.flags === '' && RegExp.prototype.global === undefined, 'prototype accessors');
check(RegExp.escape('a.b') === '\\x61\\.b', 'RegExp.escape');
var thrown = null;
try { new RegExp('(?<n>a)(?<n>b)'); } catch (error) { thrown = error; }
check(thrown instanceof SyntaxError, 'invalid pattern is a SyntaxError');
thrown = null;
try { new RegExp('a', 'gg'); } catch (error) { thrown = error; }
check(thrown instanceof SyntaxError, 'duplicate flags are a SyntaxError');
class Sub extends RegExp { exec(s) { this.seen = s; return super.exec(s); } }
var sub = new Sub('b');
check(sub.test('abc') && sub.seen === 'abc' && sub instanceof RegExp, 'subclass exec is used by test');

// The native loops for pristine RegExps agree with the specification path,
// which an own exec forces.
function slow(pattern, flags) {
  var regexp = new RegExp(pattern, flags);
  regexp.exec = function (s) { return RegExp.prototype.exec.call(this, s); };
  return regexp;
}
var cases = [
  ['a|(b)', 'g', 'xaybz', '[$1]{$&}($`)<$\'>$$$0$2$01$10'],
  ['(?<n>\\d)(?<m>x)?', 'gd', 'a1b2x3', '<$<n>|$<m>|$<zz>|$<n'],
  ['(?:)', 'gu', '\ud83d\ude00a', '-'],
  ['b', 'gy', 'bbab', '_'],
  ['', 'g', '', '!'],
  ['\\b', 'gi', 'one two', '|'],
  ['(a)(?<n>b)', 'g', 'abab', '[$<n>|$<x>|$1]$<n'],
];
for (var c = 0; c < cases.length; c++) {
  var k = cases[c];
  var subject = JSON.parse('"' + k[2] + '"');
  var fast = new RegExp(k[0], k[1]);
  check(subject.replace(fast, k[3]) === subject.replace(slow(k[0], k[1]), k[3]) && fast.lastIndex === 0, 'native replace ' + c);
  var record = function () { return JSON.stringify(Array.prototype.slice.call(arguments)) + ';'; };
  check(subject.replace(new RegExp(k[0], k[1]), record) === subject.replace(slow(k[0], k[1]), record), 'native function replace ' + c);
  check(JSON.stringify(subject.match(new RegExp(k[0], k[1]))) === JSON.stringify(subject.match(slow(k[0], k[1]))), 'native match ' + c);
  check(JSON.stringify(subject.split(new RegExp(k[0], k[1]))) === JSON.stringify(subject.split(slow(k[0], k[1]))), 'native split ' + c);
  check(JSON.stringify(subject.split(new RegExp(k[0], k[1]), 2)) === JSON.stringify(subject.split(slow(k[0], k[1]), 2)), 'native split limit ' + c);
  var t1 = new RegExp(k[0], k[1]), t2 = slow(k[0], k[1]);
  for (var n = 0; n < 4; n++) check(t1.test(subject) === t2.test(subject) && t1.lastIndex === t2.lastIndex, 'native test ' + c);
}

// Generic objects take the specification path; a throwing exec getter
// propagates after lastIndex was reset.
var generic = { flags: 'g', global: true, lastIndex: 3 };
Object.defineProperty(generic, 'exec', { get: function () { throw new RangeError('exec'); } });
thrown = null;
try { RegExp.prototype[Symbol.replace].call(generic, '', ''); } catch (error) { thrown = error; }
check(thrown instanceof RangeError && generic.lastIndex === 0, 'generic receiver');
var invalid = /./;
invalid.exec = function () { return undefined; };
thrown = null;
try { invalid[Symbol.match](''); } catch (error) { thrown = error; }
check(thrown instanceof TypeError, 'exec returning undefined is a TypeError');

// More distinct patterns than the engine caches: evicted programs recompile.
var patterns = [];
for (var n = 0; n < 200; n++) patterns.push(new RegExp('^v' + n + '$'));
for (n = 0; n < 200; n++) check(patterns[n].test('v' + n) && !patterns[n].test('v' + (n + 1)), 'recompiled after eviction ' + n);

// One long subject copied once for a global replace.
var long = 'ab'.repeat(50000);
check(long.replace(/b/g, '').length === 50000, 'global replace on a long subject');
print('regexp engine ok');
