// indexOf/includes/lastIndexOf across the bulk unit search: one- and
// two-byte strings, ranges shorter and longer than the host scan's
// threshold, matches at every boundary of the vector loops, absent units,
// units outside a one-byte string's range, start positions and strings that
// view part of another string's units.
var out = [];
function pad(n, c) { var s = ''; for (var i = 0; i < n; i++) s += c; return s; }
var sizes = [0, 1, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 100, 1000];
for (var k = 0; k < sizes.length; k++) {
  var n = sizes[k];
  var one = pad(n, 'a') + 'b' + pad(5, 'a');
  var two = pad(n, 'а') + 'б' + pad(5, 'а');
  var mixed = pad(n, 'а') + 'b' + pad(5, 'a');
  out.push([n,
    one.indexOf('b'), one.indexOf('c'), one.indexOf('б'), one.includes('b'),
    one.indexOf('b', n), one.indexOf('b', n + 1), one.indexOf('ba'), one.indexOf('bc'),
    two.indexOf('б'), two.indexOf('в'), two.indexOf('b'), two.includes('б'),
    two.indexOf('б', n), two.indexOf('б', n + 1), two.indexOf('ба'),
    mixed.indexOf('b'), mixed.indexOf('a'), mixed.indexOf('а', 1),
    one.lastIndexOf('b'), one.indexOf(''), one.indexOf('', n + 3)].join(','));
}
// Views: slices share their parent's units at an offset.
var base = pad(200, 'x') + 'y' + pad(200, 'x') + 'z';
var view = base.slice(150, 380);
out.push([view.indexOf('y'), view.indexOf('z'), view.indexOf('y', 51), view.includes('z'),
  base.slice(201).indexOf('z'), base.slice(202, 300).indexOf('x')].join(','));
var wide = pad(200, '一') + '丁' + pad(200, '一') + '丂';
var wview = wide.slice(150, 380);
out.push([wview.indexOf('丁'), wview.indexOf('丂'), wview.indexOf('丁', 51),
  wide.slice(201).indexOf('丂'), wide.indexOf('丂一')].join(','));
// A first unit that repeats before the full needle matches.
var rep = pad(300, 'ab') + 'abc';
out.push([rep.indexOf('abc'), rep.indexOf('abd'), rep.includes('bab'), rep.indexOf('c')].join(','));
// Concatenated (rope) strings are flattened before the scan.
var rope = '';
for (var r = 0; r < 50; r++) rope += 'chunk' + r + ';';
out.push([rope.indexOf('chunk49'), rope.indexOf('chunk50'), rope.indexOf(';', 300)].join(','));
// Units 0 and 0xffff.
var zeros = pad(40, '\u0001') + '\u0000' + pad(40, '￿') + 'ÿ';
out.push([zeros.indexOf('\u0000'), zeros.indexOf('￿'), zeros.indexOf('ÿ'), zeros.indexOf('￾')].join(','));
print(out.join('\n'));
