// Searches for needles of two or more units, and lookups in Map and Set
// tables below and above the size that gets an index. Literals, one-byte and
// two-byte strings, slices and concatenations must all behave alike.
var out = [];
function repeat(text, count) { var s = ''; for (var i = 0; i < count; i++) s += text; return s; }
// The same text as a concatenation, a slice of one-byte units, and a slice
// of two-byte units.
function forms(text) {
  var half = text.length >> 1;
  return [text, text.slice(0, half) + text.slice(half),
    ('<<' + text + '>>').slice(2, -2), ('\u4e00' + text + '\u4e00').slice(1, -1)];
}
function naive(text, needle, from) {
  for (var i = from; i + needle.length <= text.length; i++) {
    var j = 0;
    while (j < needle.length && text.charCodeAt(i + j) === needle.charCodeAt(j)) j++;
    if (j === needle.length) return i;
  }
  return -1;
}
var wrong = 0, checked = 0;
function search(text, needle, from) {
  var expected = naive(text, needle, from), texts = forms(text), needles = forms(needle);
  for (var a = 0; a < texts.length; a++) {
    for (var b = 0; b < needles.length; b++) {
      checked++;
      if (texts[a].indexOf(needles[b], from) !== expected) wrong++;
      if (texts[a].includes(needles[b], from) !== (expected >= 0)) wrong++;
    }
  }
  return expected;
}
// A match at, before and after each edge of the 16-unit window, with the
// first unit absent, rare or everywhere before it.
var fillers = ['.', '/.', '/abcdefg', 'abcdefghijklmnopqrs/'];
for (var f = 0; f < fillers.length; f++) {
  var line = [];
  for (var n = 0; n <= 70; n++) {
    var pad = repeat(fillers[f], 40).slice(0, n);
    line.push(search(pad + '//', '//', 0));
    search(pad, '//', 0);
    search(pad + '//x//', '//', n + 1);
    search(pad + '//x', '//y', 0);
    search(pad + '//x', '//x', 0);
    search(pad + '/', '//', 0);
  }
  out.push(line.join(','));
}
// Pair starts on both sides of the shared unit, including false starts.
// The second character of a match must be inside the slice, even when it
// immediately follows the slice in the backing storage.
for (var n = 0; n <= 70; n++) {
  for (var unit of ['x', '雪']) {
    var pad = repeat(unit, n);
    search(pad + 'aab', 'ab', 0);
    search(pad + 'aXabc', 'abc', 1);
    search(pad + 'bab', 'ab', 1);
    for (var pair of ['ab', '//']) {
      var slice = (pad + pair).slice(0, -1);
      if (slice.indexOf(pair) !== -1 || slice.includes(pair, 1)) wrong++;
    }
  }
}
out.push(search('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaab', 'aab', 0), search('aaab', 'ab', 3), search('ab', 'abc', 0));
// Units above 0xff, in the text, the needle or one unit of it.
out.push(search(repeat('\u0430', 40) + '\u0430\u0431', '\u0430\u0431', 0),
  search(repeat('a', 40), 'a\u0431', 0), search(repeat('a', 40), '\u0161a', 0),
  search(repeat('\u0161', 20) + 'a\u0431', 'a\u0431', 0),
  search(repeat('\uffff', 33) + '\u0000\uffff', '\u0000\uffff', 0),
  search('x\ud83d\ude00\ud83d\ude01', '\ud83d\ude01', 0), search(repeat('\xff', 20) + '\xfe', '\xff\xfe', 0));
out.push('a//b//c'.split('//').join('|'), forms('a//b//c')[2].replaceAll('//', '/'), wrong, checked > 20000);

// Every key is stored in one form and looked up in all of them.
var words = ['', 'a', 'b', 'ab', 'ac', 'script', 'scripd', 'style', 'link', '\xe9t\xe9', '\u4e00\u4e8c',
  'a-name-of-more-than-sixteen-units', 'a-name-of-more-than-sixteen-unitz', 'x', 'y', 'z', 'zz'];
var bad = 0;
for (var size = 1; size <= words.length; size++) {
  for (var stored = 0; stored < 4; stored++) {
    var map = new Map(), set = new Set();
    for (var i = 0; i < size; i++) { map.set(forms(words[i])[stored], i); set.add(forms(words[i])[stored]); }
    for (i = 0; i < words.length; i++) {
      var probes = forms(words[i]);
      for (var p = 0; p < 4; p++) {
        if (map.get(probes[p]) !== (i < size ? i : undefined)) bad++;
        if (map.has(probes[p]) !== i < size) bad++;
        if (set.has(probes[p]) !== i < size) bad++;
      }
    }
    // Setting an equal key again adds nothing; a deleted key is absent.
    map.set(forms(words[0])[(stored + 1) & 3], 'again');
    if (map.size !== size || map.get(words[0]) !== 'again') bad++;
    if (!set.delete(forms(words[size - 1])[(stored + 2) & 3]) || set.has(words[size - 1])) bad++;
    if (set.size !== size - 1) bad++;
  }
}
out.push(bad);

// Mixed keys: strings never equal other values, and SameValueZero holds.
var object = {}, symbol = Symbol('a'), callable = function () {}, list = [];
var keys = [NaN, 0, 1, '1', '', undefined, null, true, false, 1n, 12345678901234567890n, object, symbol, callable, list, 1.5, 'NaN'];
var again = [0 / 0, -0, 2 - 1, String(1), 'x'.slice(1), void 0, null, !0, !1, BigInt('1'),
  BigInt('12345678901234567890'), object, symbol, callable, list, 3 / 2, 'Na' + 'N'];
for (var first = 0; first < keys.length; first++) {
  for (var count = 1; count <= keys.length; count += 5) {
    var mixed = new Map();
    for (i = 0; i < count; i++) mixed.set(keys[(first + i) % keys.length], i);
    for (i = 0; i < keys.length; i++) {
      if (mixed.get(again[(first + i) % keys.length]) !== (i < count ? i : undefined)) bad++;
    }
    if (mixed.has({}) || mixed.has(Symbol('a')) || mixed.has(2n) || mixed.has(-1) || mixed.has('undefined')) bad++;
  }
}
var holes = new Map([['a', 1], ['b', 2], ['c', 3]]), cursor = holes.keys();
cursor.next();
holes.delete('a'); holes.delete('b');
out.push(bad, holes.has('a'), holes.has(undefined), holes.get('c'), cursor.next().value, new Map().has('a'));
out.push(Object.is(new Set([-0]).values().next().value, 0));
print(out.join('\n'));
