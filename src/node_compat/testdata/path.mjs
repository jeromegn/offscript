import path from 'node:path'; import p2 from 'path'; import posix from 'node:path/posix'; import win32 from 'path/win32';
import { join } from 'path';
const out = []; const p = (...a) => out.push(a.map(x => JSON.stringify(x)).join(' '));
p(path === p2, path.posix === posix, path.win32 === win32, join === path.join, posix.sep, posix.delimiter, win32.sep, win32.delimiter);
const cases = ['', '.', '..', '/', '//', '///a//b/', 'a/b/../c/./d', '../../x', '/../a', 'a/', '.hidden', 'file.tar.gz', '/foo/bar/baz/asdf/quux.html', 'a\\b\\c', 'C:\\x\\y.txt', 'C:', 'C:foo', '\\\\server\\share\\dir\\f', 'c:/a/../b', '/a/b/..', '..a', 'a..', 'x/.', '.x.', '..', '...'];
for (const m of [posix, win32]) {
  for (const c of cases) p(m === posix ? 'P' : 'W', c, m.normalize(c), m.dirname(c), m.basename(c), m.basename(c, '.html'), m.extname(c), m.isAbsolute(c), m.parse(c), m.format(m.parse(c)));
  p(m.join('a', '', '../b', 'c/'), m.join(), m.join('/a', '/b'), m.join('a', '..', '..'));
  p(m.relative('/data/a/b', '/data/c/d'), m.relative('/a', '/a'), m.relative('/a/b', '/a/b/c/d'), m.relative('C:\\a\\B', 'c:\\a\\b\\x'), m.relative('/', '/x'));
  p(m.resolve('/foo/bar', './baz'), m.resolve('/foo/bar', '/tmp/file/'), m.resolve('/x', 'a/../b', '..', 'c'));
  p(m.format({ root: '/ignored', dir: '/home/user/dir', base: 'file.txt' }), m.format({ root: '/', base: 'f.txt', ext: 'ignored' }), m.format({ root: '/', name: 'file', ext: 'txt' }), m.format({ name: 'x', ext: '.js' }));
  p(m.toNamespacedPath('C:\\a'), m.matchesGlob ? m.matchesGlob('/a/b/c.js', '/a/**/*.js') : 'n/a');
}
p(path.resolve('sub/file.txt') === path.join(process.cwd(), 'sub/file.txt'), path.resolve() === process.cwd());
try { path.join(1); } catch (e) { p(e.name, e.code, e.message); }
try { path.basename('a', 5); } catch (e) { p(e.code); }
p(posix.normalize('/tree/.cache/🌲/../leaf'), posix.normalize('dir/.hidden/file..'), posix.normalize('/a/.../雪/'));
p(posix.resolve('/tree/.cache', '🌲.js'), posix.resolve('/a/b/'), posix.resolve('/', 'child'));
p(posix.join('/a/.b', '..', 'c'), posix.normalize('ab/.dot/.'), posix.normalize('ab/.dot/..'));
console.log(out.join('\n'));
