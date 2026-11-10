// <, >, <= and >= on two strings compare code units: literals, heap strings,
// one-byte and two-byte storage, prefixes, empty strings and surrogates.
var out = [];
function heap(s) { return (s + '!').slice(0, -1); }
var values = ['', 'a', 'ab', 'abc', 'abd', 'b', 'B', 'Z', 'café', 'cafe', 'cafés', '中', '中文', '😀', '￿', '\ud800', 'alpha', 'alphb', 'alpha2'];
var pairs = [];
for (var i = 0; i < values.length; i++) for (var j = 0; j < values.length; j++) {
  var x = values[i], y = values[j], hx = heap(x), hy = heap(y);
  var r = [x < y, x > y, x <= y, x >= y].map(Number).join('');
  var rh = [hx < hy, hx > hy, hx <= hy, hx >= hy].map(Number).join('');
  var rm = [x < hy, hx > y, x <= hy, hx >= y].map(Number).join('');
  if (r !== rh || r !== rm) pairs.push('MISMATCH ' + i + ',' + j);
  pairs.push(r);
}
out.push(pairs.join(' '));
// Ropes, slices and appended strings.
var rope = 'x'.repeat(40) + 'y'.repeat(40), rope2 = 'x'.repeat(40) + 'y'.repeat(39) + 'z';
var built = ''; for (var k = 0; k < 80; k++) built += k < 40 ? 'x' : 'y';
out.push(rope < rope2, rope2 > rope, built <= rope, built >= rope, rope.slice(1) > rope, built < built + 'a');
// Mixed with other types keep their conversions.
var obj = { toString: function () { return 'm'; }, valueOf: function () { return 'n'; } };
out.push('m' < obj, obj > 'm', 'n' <= obj, '10' < '9', '10' < 9, 2 < '10', null < 'a', 'a' < undefined, [2] > '10');
// Sorting with a comparator that uses <.
var words = ['delta', 'Alpha', 'echo', 'écho', 'bravo', 'golf', 'charlie', 'hotel', 'foxtrot', ''];
out.push(words.slice().sort(function (a, b) { return a < b ? -1 : a > b ? 1 : 0; }).join(','));
print(out.join('\n'));
