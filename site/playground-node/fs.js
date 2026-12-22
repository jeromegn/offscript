// A private directory tree per Tier 0 instance. Source text stays shared until
// overwritten. Binary files are copied at the read/write boundaries, preserving
// Buffer identity, and only converted to UTF-8 for the playground's output.
import { files, writes } from './index.js';
import { Buffer } from './buffer.js';
import { dirname, resolve } from './path.js';
import { fileURLToPath } from './url.js';

const root = '/work';
const maxEntries = 128;
const maxBytes = 64 * 1024;
let nodes, used = 0;
const addedDirectories = new Set();
const directory = Symbol();
const key = path => path.slice(root.length + 1);

function fail(code, path, syscall) {
  throw Object.assign(new Error(code + ': ' + syscall + " '" + path + "'"), {code, path, syscall});
}

function absolute(input, op) {
  if (input instanceof Uint8Array) input = new TextDecoder().decode(input);
  if (typeof input !== 'string') input = fileURLToPath(input);
  if (!input) fail('ENOENT', input, op);
  if (input.includes('\0')) fail('EINVAL', input, op);
  const path = resolve(input);
  if (path !== root && !path.startsWith(root + '/')) fail('EACCES', path, op);
  if (path.length > 1024) fail('ENAMETOOLONG', path, op);
  return path;
}

function pathFor(input, op) {
  if (!nodes) {
    nodes = new Map([[root, directory]]);
    for (const name of Object.keys(files)) {
      const path = absolute(name, 'mount');
      if (nodes.has(path)) fail('EISDIR', path, 'mount');
      let parent = dirname(path);
      while (!nodes.has(parent)) {
        nodes.set(parent, directory);
        parent = dirname(parent);
      }
      requireDirectory(parent, 'mount');
      nodes.set(path, files[name]);
    }
  }
  return absolute(input, op);
}

function get(path, op) {
  if (!nodes.has(path)) fail('ENOENT', path, op);
  return nodes.get(path);
}

function requireDirectory(path, op) {
  if (get(path, op) !== directory) fail('ENOTDIR', path, op);
}

function update(path, data) {
  const name = key(path);
  if (data === null) nodes.delete(path);
  else nodes.set(path, data);
  if (data === null && !Object.hasOwn(files, name)) writes.delete(name);
  else writes.set(name, data);
}

// Check an entire move before applying either change. Moving a full-size
// file must not require a second allocation or a second file's quota.
function save(path, data, op, from) {
  const name = key(path);
  let total = used - (writes.get(name)?.length || 0) + (data?.length || 0);
  let count = writes.size + (writes.has(name) ? 0 : 1);
  if (from) {
    const old = key(from);
    total -= writes.get(old)?.length || 0;
    count += Number(Object.hasOwn(files, old)) - Number(writes.has(old));
  }
  if (total > maxBytes || count > maxEntries) fail('ENOSPC', path, op);
  used = total;
  if (from) update(from, null);
  update(path, data);
}

const encoding = options => typeof options === 'string' ? options : options?.encoding;

export function readFileSync(input, options) {
  const path = pathFor(input, 'open');
  const data = get(path, 'open');
  if (data === directory) fail('EISDIR', path, 'read');
  const codec = encoding(options);
  if (typeof data === 'string' && (codec === 'utf8' || codec === 'utf-8')) return data;
  if (!codec) return Buffer.from(data);
  return (typeof data === 'string' ? Buffer.from(data) : data).toString(codec);
}

// The filesystem exclusively owns its buffers. Grow geometrically for
// repeated appends, keeping spare capacity below one extra file's length.
function append(path, previous, data) {
  const prefix = typeof previous === 'string' ? Buffer.from(previous) : previous;
  const length = prefix.length + data.length;
  if (length > maxBytes) fail('ENOSPC', path, 'write');
  let storage = prefix;
  if (storage.byteOffset + length > storage.buffer.byteLength) {
    storage = Buffer.alloc(Math.min(maxBytes, Math.max(length, 2 * prefix.length)));
    storage.set(prefix);
  }
  const bytes = Buffer.from(storage.buffer, storage.byteOffset, length);
  bytes.set(data, prefix.length);
  return bytes;
}

export function writeFileSync(input, data, options) {
  const path = pathFor(input, 'open');
  const flag = options?.flag || 'w';
  if (!['w', 'w+', 'wx', 'wx+', 'a', 'a+', 'ax', 'ax+'].includes(flag)) fail('EINVAL', path, 'open');
  const previous = nodes.get(path);
  if (previous === directory) fail('EISDIR', path, 'open');
  if (previous !== undefined && flag.includes('x')) fail('EEXIST', path, 'open');
  requireDirectory(dirname(path), 'open');
  if (typeof data !== 'string' && !ArrayBuffer.isView(data)) {
    throw new TypeError('Expected a string or buffer');
  }
  if ((typeof data === 'string' ? data.length : data.byteLength) > maxBytes) fail('ENOSPC', path, 'write');
  let bytes = typeof data === 'string' ? Buffer.from(data, encoding(options)) :
    new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  if (previous !== undefined && flag.startsWith('a')) {
    bytes = append(path, previous, bytes);
  } else if (typeof data !== 'string') {
    bytes = Buffer.from(bytes);
  }
  save(path, bytes, 'write');
}

export function appendFileSync(input, data, options) {
  writeFileSync(input, data, {encoding: encoding(options), flag: options?.flag || 'a'});
}

export function mkdirSync(input, options) {
  const path = pathFor(input, 'mkdir');
  const missing = [];
  let parent = path;
  while (!nodes.has(parent)) {
    missing.push(parent);
    parent = dirname(parent);
  }
  if (!missing.length && (!options?.recursive || get(path, 'mkdir') !== directory)) fail('EEXIST', path, 'mkdir');
  if (missing.length > 1 && !options?.recursive) fail('ENOENT', path, 'mkdir');
  requireDirectory(parent, 'mkdir');
  if (addedDirectories.size + missing.length > maxEntries) fail('ENOSPC', path, 'mkdir');
  for (const part of missing) {
    nodes.set(part, directory);
    addedDirectories.add(part);
  }
  if (options?.recursive) return missing[missing.length - 1];
}

function info(dir) {
  return {isFile: () => !dir, isDirectory: () => dir, isSymbolicLink: () => false};
}

export function readdirSync(input, options) {
  const path = pathFor(input, 'scandir');
  requireDirectory(path, 'scandir');
  const names = [];
  const prefix = path + '/';
  for (const file of nodes.keys()) {
    if (file.startsWith(prefix) && !file.includes('/', prefix.length)) names.push(file.slice(prefix.length));
  }
  names.sort();
  if (!options?.withFileTypes) return names;
  return names.map(name => ({name, parentPath: path, ...info(nodes.get(prefix + name) === directory)}));
}

export function statSync(input, options) {
  const path = pathFor(input, 'stat');
  if (!nodes.has(path) && options?.throwIfNoEntry === false) return;
  const data = get(path, 'stat');
  return {...info(data === directory), size: data === directory ? 0 : Buffer.byteLength(data)};
}

export const lstatSync = statSync;

export function existsSync(input) {
  try {
    const path = pathFor(input, 'access');
    return nodes.has(path);
  } catch { return false; }
}

export function accessSync(input) {
  get(pathFor(input, 'access'), 'access');
}

export function realpathSync(input) {
  const path = pathFor(input, 'realpath');
  get(path, 'realpath');
  return path;
}

export function unlinkSync(input) {
  const path = pathFor(input, 'unlink');
  if (get(path, 'unlink') === directory) fail('EISDIR', path, 'unlink');
  save(path, null, 'unlink');
}

function removeDirectory(path) {
  nodes.delete(path);
  addedDirectories.delete(path);
}

export function rmSync(input, options) {
  const path = pathFor(input, 'rm');
  if (path === root) fail('EACCES', path, 'rm');
  if (!nodes.has(path) && options?.force) return;
  if (get(path, 'rm') !== directory) return unlinkSync(path);
  if (!options?.recursive) fail('EISDIR', path, 'rm');
  for (const [file, data] of nodes) {
    if (!file.startsWith(path + '/')) continue;
    if (data === directory) removeDirectory(file);
    else save(file, null, 'rm');
  }
  removeDirectory(path);
}

export function rmdirSync(input) {
  const path = pathFor(input, 'rmdir');
  if (path === root) fail('EACCES', path, 'rmdir');
  if (readdirSync(path).length) fail('ENOTEMPTY', path, 'rmdir');
  removeDirectory(path);
}

function transfer(from, to, flags, op) {
  const source = pathFor(from, op);
  const dest = pathFor(to, op);
  const data = get(source, op);
  if (data === directory || nodes.get(dest) === directory) fail('EISDIR', source, op);
  requireDirectory(dirname(dest), op);
  if ((flags & 1) && nodes.has(dest)) fail('EEXIST', dest, op);
  if (source === dest) return;
  const bytes = typeof data === 'string' || op === 'copyfile' ? Buffer.from(data) : data;
  save(dest, bytes, op, op === 'rename' ? source : null);
}

export function copyFileSync(from, to, flags = 0) {
  transfer(from, to, flags, 'copyfile');
}

export function renameSync(from, to) {
  transfer(from, to, 0, 'rename');
}

export const constants = {F_OK: 0, R_OK: 4, W_OK: 2, X_OK: 1, COPYFILE_EXCL: 1};
const sync = {
  readFileSync, writeFileSync, appendFileSync, mkdirSync, readdirSync, statSync,
  lstatSync, accessSync, unlinkSync, rmSync, rmdirSync, renameSync, copyFileSync, realpathSync,
};
export const promises = {constants};
const callbacks = {};
for (const [name, fn] of Object.entries(sync)) {
  const method = name.slice(0, -4);
  promises[method] = async (...args) => fn(...args);
  callbacks[method] = (...args) => {
    const callback = args.pop();
    if (typeof callback !== 'function') throw new TypeError('Expected a callback');
    queueMicrotask(() => {
      let result;
      try { result = fn(...args); } catch (error) { callback(error); return; }
      callback(null, result);
    });
  };
}

export const {readFile, writeFile, appendFile, mkdir, readdir, stat, lstat, access,
  unlink, rm, rmdir, rename, copyFile, realpath} = callbacks;
export default { ...sync, ...callbacks, existsSync, constants, promises };
