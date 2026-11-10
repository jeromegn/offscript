// includes and endsWith: literals and heap strings of every kind, empty and
// longer searches, positions, RegExp arguments, conversions and replaced
// methods.
var out = [];
function heap(s) { return (s + '!').slice(0, -1); }
var subjects = ['', 'abc', 'abcabc', 'café', '中文字', 'x😀y', heap('hello world'), heap('wörld'), 'y'.repeat(40) + 'end'];
var searches = ['', 'a', 'bc', 'abc', 'abcd', 'é', '文字', '\ude00y', 'world', heap('end'), 'yend', heap('lo w')];
var rows = [];
for (var i = 0; i < subjects.length; i++) {
  var row = '';
  for (var j = 0; j < searches.length; j++) {
    var s = subjects[i], q = searches[j];
    row += (s.includes(q) ? 'I' : 'i') + (s.endsWith(q) ? 'E' : 'e') + (heap(s).includes(q) === s.includes(q) && heap(s).endsWith(heap(q)) === s.endsWith(q) ? '' : '!');
  }
  rows.push(row);
}
out.push(rows.join(' '));
out.push('abcabc'.includes('abc', 1), 'abcabc'.includes('abc', 4), 'abcabc'.endsWith('abc', 3), 'abcabc'.endsWith('ab', 2), 'abc'.endsWith('c', 99));
var thrown = [];
try { 'abc'.includes(/b/); } catch (e) { thrown.push(e.constructor.name); }
try { 'abc'.endsWith(/c/); } catch (e) { thrown.push(e.constructor.name); }
var notRegExp = /c/; notRegExp[Symbol.match] = false;
thrown.push('a/c/'.endsWith(notRegExp), String.prototype.includes.call(12345, 34), String.prototype.endsWith.call(true, 'ue'));
out.push(thrown.join(','));
out.push('abc'.includes({ toString: function () { return 'b'; } }), 'null'.endsWith(null), 'undefined'.includes(), 'abc'.includes(undefined));
var original = String.prototype.includes;
String.prototype.includes = function (x) { return 'patched:' + x; };
out.push('abc'.includes('z'));
String.prototype.includes = original;
out.push('abc'.includes('z'));
var originalEnds = String.prototype.endsWith;
String.prototype.endsWith = function () { return 'ends patched'; };
out.push(heap('abc').endsWith('c'));
String.prototype.endsWith = originalEnds;
var count = 0;
for (var k = 0; k < 500; k++) { var w = 'item' + k; if (w.includes('7')) count++; if (w.endsWith('9')) count += 100; }
out.push(count);
print(out.join('\n'));
