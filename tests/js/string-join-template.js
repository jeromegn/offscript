// Array join and template literals over parts of every kind: literals,
// one-byte and two-byte heap strings, slices, ropes, empty and long parts.
var out = [];
function heap(s) { return (s + '!').slice(0, -1); }
var parts = ['', 'a', 'abc', 'café', '中文', '😀', 'x'.repeat(40), heap('hello'), heap('wörld'),
  heap('中'), 'y'.repeat(30) + 'z'.repeat(30), heap('0123456789abcdefghij').slice(3, 17)];
var seps = ['', ',', ' - ', 'é', '中', heap('::')];
var rows = [];
for (var s = 0; s < seps.length; s++) {
  var joined = parts.join(seps[s]);
  var manual = '';
  for (var p = 0; p < parts.length; p++) manual += (p ? seps[s] : '') + parts[p];
  rows.push(joined === manual ? joined.length : 'BAD' + s);
}
out.push(rows.join(','));
out.push(['<li>', 'alpha', '</li>', '<li class="x">', heap('beta'), '</li>'].join(''));
out.push([heap('a'), 'é', heap('b')].join('/'), ['only'].join(','), [heap('solo')].join('-'), [].join(','), [, 'x', , ].join('|'));
for (var a = 0; a < parts.length; a++) {
  var t1 = `<${parts[a]}>`, t2 = `${parts[a]}${parts[(a + 3) % parts.length]}:${a}`, t3 = `${a}${parts[a]}é${heap('q')}`;
  if (t1 !== '<' + parts[a] + '>' || t2 !== parts[a] + parts[(a + 3) % parts.length] + ':' + a || t3 !== a + parts[a] + 'éq') out.push('BAD template ' + a);
}
var name = heap('Ada'), n = 42;
out.push(`Hello, ${name}! You have ${n} new ${n === 1 ? 'message' : 'messages'}.`, `${''}${''}`, `${name}`, `中${name}文`, `${'\ud83d'}${'\ude00'}`);
var rows2 = [];
for (var r = 0; r < 20; r++) rows2.push(`<tr><td>${r}</td><td>${parts[r % parts.length]}</td></tr>`);
var html = rows2.join('\n');
var h = 0; for (var c = 0; c < html.length; c++) h = (h * 31 + html.charCodeAt(c)) | 0;
out.push(html.length, h);
print(out.join('\n'));
