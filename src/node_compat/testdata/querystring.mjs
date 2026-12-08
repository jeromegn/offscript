import qs, { parse, stringify, escape, unescape, decode, encode } from 'node:querystring';
import qs2 from 'querystring';
const out = []; const p = (...a) => out.push(a.map(x => JSON.stringify(x)).join(' '));
const plain = (o) => { const r = {}; for (const k of Object.keys(o)) r[k] = o[k]; return r; };
p(qs === qs2, decode === parse, encode === stringify, Object.getPrototypeOf(parse('a=1')));
for (const s of ['foo=bar&abc=xyz&abc=123', 'a=1&a=2&a=3', 'a', 'a=', '=b', 'a=%20b+c', '%E9%A5%BF=1', 'a=%ZZ', 'a=%e9', '&&a=1&&', 'a[b]=1', 'a=1;b=2', 'a=b=c', '__proto__=x', 'hasOwnProperty=1', '', 'a=%F0%9F%9A%80'])
  p(s, plain(parse(s)));
p(plain(parse('a:1;b:2;b:3', ';', ':')), plain(parse('a=1&b=2&c=3', null, null, { maxKeys: 2 })), plain(parse('a=1&b=2', '&', '=', { maxKeys: 0 })));
p(plain(parse('w=%D6%D0%CE%C4', null, null, { decodeURIComponent: (s) => s.toLowerCase() })));
p(stringify({ foo: 'bar', baz: ['qux', 'quux'], corge: '' }), stringify({ a: 1, b: true, c: null, d: undefined, e: {}, f: NaN, g: 1n, h: Infinity }), stringify({ w: '中文', foo: 'bar' }, ';', ':'), stringify('x'), stringify({ 'a b': 'c&d=e' }));
p(stringify({ a: 'x y' }, null, null, { encodeURIComponent: (s) => s.toUpperCase() }));
p(escape('a b&c=d/é🚀~!*()\''), unescape('a%20b%zz%E9'), unescape('%F0%9F%9A%80+'), qs.unescapeBuffer('a%20b').toString());
console.log(out.join('\n'));
