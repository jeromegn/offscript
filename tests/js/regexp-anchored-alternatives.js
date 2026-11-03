// Start predicates of patterns whose empty matches or some alternatives are
// tied to ^ or $ (docs/regexp-engine.md): /^\s*|\s*$/ can only match at the
// input's start, at its end or at a whitespace unit, so the search skips
// every other position. The output matches Node.
function show() { var p = []; for (var i = 0; i < arguments.length; i++) p.push(JSON.stringify(arguments[i])); console.log(p.join(' ')); }
var trim = /^\s*|\s*$/g;
show('  ab  cd  '.replace(trim, ''), ' x '.replace(trim, '#'), ''.replace(trim, '#'), 'abc'.replace(trim, '#'));
show('  a'.replace(/\s*$/g, '#'), 'a  '.replace(/^\s*/g, '#'), 'a b'.replace(/^|$/g, '#'));
show('ab\ncd'.replace(/^\s*|\s*$/gm, '#'), 'ab\ncd'.replace(/$/g, '#'), 'ab\ncd'.replace(/^/gm, '#'));
show(/(?:^a|b)c/.exec('xbc ac'), /(?:^a|b)c/.exec('acx'), /(^x)?y/.exec('zy'), /(?:^|,)b/.exec('a,b'));
show(/x*$/.exec('abxx').index, /x*$/.exec('ab').index, /$|a/.exec('ba').index, /a|^/.exec('ba').index);
show('😀a'.replace(/^\s*|\s*$/gu, '#'), '😀'.search(/$|\uDE00/u), '😀'.search(/$|\uDE00/));
show(/\b$/.exec('ab '), /(?=a)^|b$/.exec('ab').index, /^(?:a|b)*$/.test('abab'), /^$/.test(''));
var sticky = /\s*$/y; sticky.lastIndex = 1;
show(sticky.exec('a  '), sticky.lastIndex);
show('a,b,'.split(/,|$/), 'abc'.split(/^|$/), '  x  y '.replace(/^\s+|\s+$/g, ''));
show('xx'.match(/^|x$/g), 'aa'.match(/(?:^|a)$/g), 'a\n'.match(/\s*$/g));
show(/(?:a$|^b)/.exec('ba').index, /(?:$)|(?:^)/g[Symbol.replace]('ab', '-'), /[]|$/.exec('ab').index);
var words = [];
for (var i = 0; i < 2000; i++) words.push('w' + (i % 13));
var padded = ' \t ' + words.join(' ') + ' \n ';
show(padded.replace(/^\s*|\s*$/g, '').length, padded.replace(/^\s+|\s+$/g, '').length, padded.match(/\s*$/).index);
show(/(?:^|,)x/.exec('x,a'), /(?:^|,)x/.exec('a,x'), /(?:^ab|c)d/.exec('abd cd'), /(?:^ab|c)d/.exec('xabd cd'));
var slice = 'xx  yy  '.slice(2);
show(slice.replace(/^\s*|\s*$/g, '|'), slice.slice(1).search(/^\s/), 'a  b'.slice(1, 3).replace(/^\s*|\s*$/g, '#'));
