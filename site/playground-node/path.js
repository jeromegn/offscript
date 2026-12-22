// POSIX paths within the virtual project. Directory traversal is checked by fs.
export const sep = '/';
export const delimiter = ':';

function check(path) {
  if (typeof path !== 'string') throw new TypeError('Expected a string path');
  return path;
}

export function isAbsolute(path) {
  return check(path).startsWith('/');
}

export function normalize(path) {
  const absolute = isAbsolute(path);
  const parts = [];
  for (const part of path.split('/')) {
    if (!part || part === '.') continue;
    if (part === '..') {
      if (parts.length && parts[parts.length - 1] !== '..') {
        parts.pop();
        continue;
      }
      if (absolute) continue;
    }
    parts.push(part);
  }
  if (absolute && !parts.length) return '/';
  return (absolute ? '/' : '') + (parts.join('/') || '.') + (path.endsWith('/') ? '/' : '');
}

export function join(...paths) {
  return normalize(paths.map(check).filter(Boolean).join('/'));
}

export function resolve(...paths) {
  let path = '';
  for (let i = paths.length - 1; i >= -1; --i) {
    const part = i < 0 ? process.cwd() : check(paths[i]);
    if (part) path = part + '/' + path;
    if (part.startsWith('/')) break;
  }
  const result = normalize(path);
  return result.length > 1 && result.endsWith('/') ? result.slice(0, -1) : result;
}

export function relative(from, to) {
  const a = resolve(from).split('/').filter(Boolean);
  const b = resolve(to).split('/').filter(Boolean);
  let i = 0;
  while (i < a.length && a[i] === b[i]) ++i;
  return Array(a.length - i).fill('..').concat(b.slice(i)).join('/');
}

function trim(path) {
  let end = check(path).length;
  while (end > 0 && path[end - 1] === '/') --end;
  return path.slice(0, end);
}

export function dirname(path) {
  const i = trim(path).lastIndexOf('/');
  if (i < 1) return path.startsWith('/') ? '/' : '.';
  return i === 1 && path[0] === '/' ? '//' : path.slice(0, i);
}

export function basename(path, suffix = '') {
  const name = trim(path);
  const base = name.slice(name.lastIndexOf('/') + 1);
  return check(suffix) && base.endsWith(suffix) ? base.slice(0, -suffix.length) : base;
}

export function extname(path) {
  const base = basename(path);
  const i = base.lastIndexOf('.');
  return i > 0 && base !== '..' ? base.slice(i) : '';
}

export function parse(path) {
  const root = isAbsolute(path) ? '/' : '';
  const file = trim(path);
  const i = file.lastIndexOf('/');
  const dir = i > 0 ? file.slice(0, i) : root;
  const base = file.slice(i + 1);
  const ext = extname(base);
  return {root, dir, base, ext, name: base.slice(0, base.length - ext.length)};
}

export function format({dir, root, base, name = '', ext = ''}) {
  const file = base || name + (ext && !ext.startsWith('.') ? '.' : '') + ext;
  const parent = dir || root;
  return parent ? parent + (parent === root ? '' : '/') + file : file;
}

export const posix = {sep, delimiter, isAbsolute, normalize, join, resolve, relative, dirname, basename, extname, parse, format};
posix.posix = posix;
export default posix;
