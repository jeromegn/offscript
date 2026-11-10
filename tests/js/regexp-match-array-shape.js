// RegExp match arrays share one property layout: index, input, groups in
// that order, as ordinary data properties each array owns independently.
var out = [];
var re = /(\w)(\d)?/g, s = 'a1 b c3';
var m1 = re.exec(s), m2 = re.exec(s), m3 = re.exec(s);
out.push(JSON.stringify(Object.keys(m1)), Object.getOwnPropertyNames(m2).join(','));
out.push(m1.index, m2.index, m3.index, m1.input === s, m2.groups, m2[2]);
var d = Object.getOwnPropertyDescriptor(m1, 'index');
out.push(d.writable, d.enumerable, d.configurable);
m1.index = 99; m2.extra = 'x'; delete m3.input;
out.push(m1.index, m2.index, m2.extra, m3.input, 'input' in m3, Object.keys(m2).join(','));
var m4 = re.exec(s) || /z/.exec('z');
out.push(m4.index, m4.input, Object.keys(m4).join(','));
var named = /(?<word>\w+)-(?<num>\d+)/.exec('ab-12');
out.push(named.groups.word, named.groups.num, Object.keys(named).join(','));
var withIndices = /(b)(c)?/d.exec('abc');
out.push(JSON.stringify(withIndices.indices), Object.keys(withIndices).join(','));
var plain = 'x1y2'.match(/\d/);
out.push(plain.index, plain.input, plain.length, Object.keys(plain).join(','));
var all = [];
var g = /o/g, t = 'foo boo';
for (var m; (m = g.exec(t)) !== null;) all.push(m.index + ':' + m[0]);
out.push(all.join(' '));
var total = 0;
for (var i = 0; i < 200; i++) { var r = /(\d+)/.exec('n' + i); total += r.index + r[1].length; r.index = -1; }
out.push(total);
print(out.join(' | '));
