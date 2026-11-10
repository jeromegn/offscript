// Global replace with a replacement function: arguments, captures that do
// not participate, empty matches, the order of calls against matching,
// lastIndex, results without a match, and RegExp literals' own lastIndex.
var out = [];
var ESC = { '&': '&amp;', '<': '&lt;', '>': '&gt;' };
function esc(s) { return s.replace(/[&<>]/g, function (c) { return ESC[c]; }); }
out.push(esc('a & b < c'), esc('plain'), esc(''), esc('&&'));
var plain = 'nothing to see';
out.push(plain.replace(/x/g, function () { return 'y'; }) === plain);

var calls = [];
var r = 'k1=v1;k2;k3=v3'.replace(/(\w+)(?:=(\w+))?/g, function (m, key, value, offset, input) {
  calls.push([m, key, value === undefined ? 'undef' : value, offset, input.length, arguments.length].join(':'));
  return key.toUpperCase();
});
out.push(r, calls.join('|'));

// Empty matches advance by one unit, or one code point with u.
out.push('abc'.replace(/x*/g, function (m, o) { return '[' + o + ']'; }));
out.push('😀a'.replace(/(?:)/gu, function (m, o) { return o + ','; }));
out.push('😀a'.replace(/(?:)/g, function (m, o) { return o + ','; }).length);

// Every match is found before the first call: the function sees lastIndex 0
// and changing it does not affect this replace.
var re = /a/g;
re.lastIndex = 5;
var seenLast = [];
var res = 'banana'.replace(re, function (m, o) { seenLast.push(re.lastIndex); re.lastIndex = 1; return o; });
out.push(res, seenLast.join('/'), re.lastIndex);

// The function's return value is converted with ToString.
out.push('x-y'.replace(/-/g, function () { return { toString: function () { return '+'; } }; }));
out.push('1,2'.replace(/\d/g, function (d) { return d * 2; }));

// Named groups pass a groups object.
out.push('2024-05'.replace(/(?<y>\d+)-(?<m>\d+)/g, function () { var g = arguments[arguments.length - 1]; return g.m + '/' + g.y; }));

// A literal evaluated many times: fresh objects, own lastIndex.
var objs = [];
for (var i = 0; i < 3; i++) objs.push(/q/g);
out.push(objs[0] !== objs[1], objs[0].lastIndex, Object.getOwnPropertyNames(objs[0]).join(','));
var d = Object.getOwnPropertyDescriptor(objs[1], 'lastIndex');
out.push(d.writable, d.enumerable, d.configurable, d.value);
objs[2].extra = 1;
out.push(Object.keys(objs[2]).join(','), objs[2].extra);
objs[0].lastIndex = 2;
out.push(objs[0].test('qq q'), objs[0].lastIndex);

// A function that throws.
try { 'abc'.replace(/b/g, function () { throw new Error('stop'); }); }
catch (e) { out.push(e.message); }

// Many matches.
var big = '';
for (var j = 0; j < 200; j++) big += '<' + j + '>';
var replaced = big.replace(/<(\d+)>/g, function (m, n) { return n % 7 === 0 ? '*' : ''; });
out.push(replaced, big.replace(/[<>]/g, function (c) { return ESC[c]; }).length);
print(out.join('\n'));
