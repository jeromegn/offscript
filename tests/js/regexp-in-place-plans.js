// Every case runs several times, so that the engine and the cache of recent
// results both answer, and on one-byte, two-byte, sliced and joined text.
function show(value) {
  return JSON.stringify(value, function (key, item) { return item === undefined ? 'undefined' : item; });
}
function same(label, run) {
  var first = show(run());
  for (var i = 0; i < 4; i++) {
    var next = show(run());
    if (next !== first) throw new Error(label + ': ' + next + ' after ' + first);
  }
  return first;
}
function details(m) { return m && [m.index, m.length, m.groups === undefined].concat(Array.prototype.slice.call(m)); }

var patterns = [
  /^[\\/]/, /\/$/, /\.[^.]+$/, /^[_$a-zA-Z][_$a-zA-Z0-9]*$/, /\/(?!\/)/, /%2f/i, /["'&<>]/, /[&><\u2028\u2029]/,
  /([^=]+)=?(.*)/, /([^#?]*)(\?[^#]*)?(#.*)?/, /^\[project\][\\/]?/, /^(src\/)?app\//, /^[\s\w\0+.-]{2,}:([/\\]{1,2})?/,
  /^[\s\w\0+.-]{2,}:([/\\]{2})?/, /\/{2,}/, /^$/, /$/, /a?/, /(?:b(c+))?d/, /[^\W]/, /\W/i, /[\xe0-\xff]/, /./s, /./,
  // A choice may be revisited, or the grammar is wider.
  /a*ab/, /(a?)ab?/, /(a|b)c/, /(?:\/index)?\/?$/, /a+?b/, /(ab)+/, /(a)\1/, /\bfoo/, /[^a]/m, /^b/m, /(?<n>a)/, /\u{61}/u, /[\u0178]/i
];
var texts = ['', '/', 'a//b/', 'x.tar.gz', '$id9', 'k=v=w', 'p?q#h', '#h', '[project]/x', 'src/app/y', 'app/z', 'src/',
  'http://x', 'ab:/', 'a:', 'bccd', 'bcce d', 'aab', 'caf\xe9 <b>', '%2F%2f', 'a\nb', '\u2028&', '\u0178\xff', 'x/index/', 'foo'];
patterns.forEach(function (re) {
  var global = new RegExp(re.source, re.flags + 'g');
  var sticky = new RegExp(re.source, re.flags + 'y');
  var out = [];
  texts.forEach(function (text) {
    var wide = text + '\u0100';
    var slice = ('>>>>' + text + '<<<<').slice(4, 4 + text.length);
    var joined = text.slice(0, 1) + text.slice(1);
    var row = same(re + ' ' + show(text), function () { return details(re.exec(text)); });
    [slice, joined].forEach(function (other) {
      if (show(details(re.exec(other))) !== row) throw new Error(re + ' differs on ' + show(text));
      if (re.test(other) !== (row !== 'null') || other.search(re) !== (row === 'null' ? -1 : JSON.parse(row)[0])) throw new Error(re + ' test ' + show(text));
    });
    out.push(row, same('wide', function () { return details(re.exec(wide)); }));
    out.push(same('match', function () { return text.match(global); }));
    out.push(same('split', function () { return text.split(re); }));
    out.push(same('replace', function () { return [text.replace(re, '-'), text.replace(re, ''), text.replace(global, '<$&$1>'), text.replace(global, '')]; }));
    out.push(same('function', function () {
      return [text.replace(re, function () { return '{' + show(Array.prototype.slice.call(arguments)) + '}'; }),
        text.replace(global, function (all) { re.exec('zz=1'); return '(' + all + ')'; })];
    }));
    out.push(same('sticky', function () {
      sticky.lastIndex = 1;
      var m = sticky.exec(text);
      return [details(m), sticky.lastIndex];
    }));
    global.lastIndex = 0;
    var steps = [];
    for (var i = 0; i < 4; i++) { steps.push(global.test(text), global.lastIndex); }
    global.lastIndex = 0;
    out.push(steps.join());
  });
  // One line per pattern keeps the expected output short.
  var hash = 0, joinedRows = out.join('\n');
  for (var i = 0; i < joinedRows.length; i++) hash = (hash * 31 + joinedRows.charCodeAt(i)) | 0;
  console.log(String(re).replace(/[\u2028\u2029]/g, '?'), joinedRows.length, hash);
});

// More matches than one batch.
var many = '';
for (var i = 0; i < 700; i++) many += 'k=' + i + ';';
for (var pass = 0; pass < 3; pass++) console.log(many.match(/=\d+/g).length, many.split(/;/).length, many.split(/(=)\d+/).length, many.replace(/\d+(;)/g, '$1').length, 'x'.repeat(600).replace(/y*/g, '-').length);

// Replacement of one match, at each end and across widths.
[['abc', /b/, ''], ['abc', /^a/, ''], ['abc', /c$/, ''], ['b', /b/, ''], ['b', /b/, 'whole'], ['a\u0100c', /[^ac]/, 'x'],
 ['a\u0100c', /c$/, '\xe9'], ['abc', /b/, '\u0100'], ['abc', /b/, '$'], ['abc', /b/, '$$'], ['abc', /(b)/, "[$1$`$']"], ['abc', /b*$/, '!']].forEach(function (c) {
  console.log(same('piece', function () {
    var result = c[0].replace(c[1], c[2]);
    return [result, result.length, c[0].replace(c[1], function () { return c[2]; }), c[0].replace(new RegExp(c[1].source, 'g'), c[2])];
  }));
});

// lastIndex conversions, order and errors stay observable.
var log = [];
var plain = /\/$/;
for (i = 0; i < 3; i++) plain.exec('a/');
plain.lastIndex = { valueOf: function () { log.push('lastIndex'); return 5; } };
console.log('a/'.replace(plain, { toString: function () { log.push('replacement'); return ''; } }), typeof plain.lastIndex, log.join());
var frozen = Object.freeze(/a\d*/g);
for (i = 0; i < 3; i++) { try { frozen.exec('a1'); console.log('no error'); } catch (error) { console.log(error instanceof TypeError); } }
var recompiled = /a+$/;
recompiled.exec('aa'); recompiled.exec('aa');
recompiled.lastIndex = { valueOf: function () { recompiled.compile('b+$', 'g'); return 0; } };
console.log(details(recompiled.exec('abb')), recompiled.source);
console.log(details(/a/.exec({ toString: function () { return 'ba'; } })));
var own = /\/$/;
own.exec('a/'); own.exec('a/');
own.exec = function () { return { index: 0, 0: 'a', length: 1 }; };
console.log('a/'.replace(own, 'own'), own.test('zz'));
var original = RegExp.prototype.exec, calls = 0;
RegExp.prototype.exec = function (text) { calls++; return original.call(this, text); };
console.log('a/'.replace(/\/$/, ''), 'a/b'.split(/\/(?!\/)/).join(), calls > 1);
RegExp.prototype.exec = original;

// Constructions can share a compiled program, never an object or its state.
function make(flags) { return new RegExp('([/#?\\\\]|%(2f|23|3f|5c))', flags); }
var one = make('gi'), two = make('gi'), three = make('i');
one.lastIndex = 2; one.extra = 1;
console.log(one !== two, two.lastIndex, two.extra, three.flags, two.flags, two.source === one.source);
one.compile('z', '');
console.log(two.source, 'a%2Fb/c'.replace(two, encodeURIComponent), 'z'.replace(one, 'y'));
for (i = 0; i < 3; i++) {
  try { new RegExp('(', 'g'); } catch (error) { console.log(error.name); }
  try { new RegExp('a', 'gg'); } catch (error) { console.log(error.name); }
}
// Same length and middle unit.
console.log(['abc', 'xbz', 'abc', 'xbz'].map(function (p) { return new RegExp(p).test('abc'); }).join());

// A pattern with more groups than a cached result holds.
var wide = /^((a)|(b)|(c)|(d))+$/;
for (i = 0; i < 4; i++) console.log(wide.test('abcd'), wide.test('abcx'), show(details(wide.exec('abcd'))));
