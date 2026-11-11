// split, slice and substring of literals and of built strings: one-unit
// separators through the bulk search, limits, edges, two-byte text, and
// repeated work on the same literal (its conversion is cached).
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
var lit = 'The quick brown fox jumps over the lazy dog';
var built = ['alpha', 'beta', '', 'gamma', ''].join(',');
var long = 'x'.repeat(40) + ',' + 'y'.repeat(40) + ',,' + 'z';
show('literal', [lit.split(' '), lit.split(' ', 3), lit.split(' ', 0), lit.split('o'), lit.split('T'), lit.split('g'), lit.split('#')]);
show('built', [built.split(','), built.split(',', 2), built.split('a'), ','.split(','), ''.split(','), 'a'.split('a')]);
show('long', long.split(',').map(function (s) { return s.length; }));
show('two-byte', ['世,界,x'.split(','), 'aébéc'.split('é'), 'a世b'.split('世')]);
show('slices of literals', [lit.slice(4, 9), lit.substring(10, 15), lit.slice(-3), lit.slice(0, 1), lit.slice(0), lit.substr(16, 3)]);
var again = []; for (var i = 0; i < 5; i++) again.push(lit.split(' ')[i] + lit.slice(i, i + 2));
show('repeated', again);
var parts = lit.split(' '); parts[0] += '!'; show('pieces are independent', [parts[0], lit.split(' ')[0], lit]);
show('limit coercion', [lit.split(' ', 2.9), lit.split(' ', -1).length, lit.split(' ', 4294967297)]);
