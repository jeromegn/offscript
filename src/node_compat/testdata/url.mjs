import url, { URL as U, URLSearchParams as USP, parse, format, resolve, fileURLToPath, pathToFileURL, urlToHttpOptions, domainToASCII } from 'node:url';
import url2 from 'url';
const out = []; const p = (...a) => out.push(a.map(x => JSON.stringify(x)).join(' '));
p(url === url2, U === URL, USP === URLSearchParams);
const plain = (o) => { const r = {}; for (const k of Object.keys(o)) r[k] = o[k]; return r; };
for (const s of ['http://user:pass@host.com:8080/p/a/t/h?query=string&a=1&a=2#hash', 'HTTP://EXAMPLE.com/A?B', '/relative/path?x=1', '//host/path', 'mailto:user@example.com', 'file:///etc/passwd', 'https://例え.jp/', 'http://x.com/a b?c d#e f', '?q', 'javascript:alert(1)', 'http://[::1]:3000/x', 'foo', 'http://a.com#h']) {
  p(s, plain(parse(s)));
  p(s, plain(parse(s, true)).query, parse(s, true).search);
  p(s, plain(parse(s, false, true)));
  p(s, format(parse(s)));
}
p(format({ protocol: 'https', hostname: 'example.com', pathname: '/some/path', query: { page: 1, format: 'json', arr: ['a', 'b'] } }));
p(format({ protocol: 'http:', host: 'a.com:80', hash: 'x', search: '?y=1' }), format({ protocol: 'mailto', pathname: 'a@b.c' }), format('http://a.com/x'));
const w = new URL('https://user:pw@例え.jp:8443/p?q=1#f');
p(format(w), format(w, { fragment: false, auth: false, search: false, unicode: true }));
p(resolve('/one/two/three', 'four'), resolve('http://example.com/', '/one'), resolve('http://example.com/one', '/two'), resolve('http://a.com/b/c', '../d'), resolve('http://a.com/b/c?x', '?y'), resolve('http://a/b', 'https://c/d'));
p(fileURLToPath('file:///tmp/a%20b.txt'), fileURLToPath(new URL('file:///x/y')), pathToFileURL('/tmp/a b#c?.txt').href, pathToFileURL('/tmp/dir/').href);
try { fileURLToPath('http://x'); } catch (e) { p(e.name, e.code); }
try { fileURLToPath('file://host/x'); } catch (e) { p(e.name, e.code); }
p(urlToHttpOptions(new URL('https://a:b@x.com:99/p?q#h')));
p(domainToASCII('español.com'), url.domainToUnicode('xn--espaol-zwa.com'));
const sp = new URLSearchParams('a=1&b=2&a=3'); sp.append('c', 'x y'); sp.sort(); p(sp.toString(), sp.getAll('a'), sp.size);
p(new URL('../x?y#z', 'http://h/a/b/c').href, new URL('http://h/%7Efoo').pathname, URL.canParse('nope'));
console.log(out.join('\n'));
