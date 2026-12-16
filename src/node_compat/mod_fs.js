// node:fs — virtual filesystem over Offscript's opt-in, deny-by-default
// Host::fs_* hooks (src/node_compat/io_host.rs).
// Zero RegExp literals (runtime source rule).
import { Buffer } from 'node:buffer';
import { posix as pathPosix } from 'node:path';
import { Readable, Writable } from 'node:stream';
import { fileURLToPath } from 'node:url';

const core = __es.node_core;
const { makeNodeError, ERR_INVALID_ARG_TYPE, ERR_INVALID_ARG_VALUE } = core.errors;
const nextTick = core.process.nextTick;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

const hostIoBind = typeof __es.node_io_bind === 'function' ? __es.node_io_bind : null;
const hostFsCall = typeof __es.node_fs_call === 'function' ? __es.node_fs_call : null;
const hostLastError = typeof __es.node_last_error === 'function' ? __es.node_last_error : () => null;

if (hostIoBind) hostIoBind(new Uint8Array(0));

const FS_OP_READ_FILE = 1;
const FS_OP_WRITE_FILE = 2;
const FS_OP_MKDIR = 3;
const FS_OP_READDIR = 4;
const FS_OP_STAT = 5;
const FS_OP_UNLINK = 6;
const FS_OP_RM = 7;
const FS_OP_RENAME = 8;
const FS_OP_REALPATH = 9;
// Native descriptors (unikernel Ring-0 NVMe: `/nvme`, `/dev/nvme0n1`). Hosts
// without them answer < 0 and the virtual descriptor table below is used.
const FS_OP_FD_OPEN = 10;
const FS_OP_FD_READ = 11;
const FS_OP_FD_WRITE = 12;
const FS_OP_FD_SYNC = 13;
const FS_OP_FD_CLOSE = 14;

export const constants = Object.freeze({
  F_OK: 0,
  R_OK: 4,
  W_OK: 2,
  X_OK: 1,
  COPYFILE_EXCL: 1,
  COPYFILE_FICLONE: 2,
  COPYFILE_FICLONE_FORCE: 4,
  O_RDONLY: 0,
  O_WRONLY: 1,
  O_RDWR: 2,
  O_CREAT: 64,
  O_EXCL: 128,
  O_NOCTTY: 256,
  O_TRUNC: 512,
  O_APPEND: 1024,
  O_DIRECTORY: 65536,
  O_NOATIME: 262144,
  O_NOFOLLOW: 131072,
  O_SYNC: 1052672,
  O_DSYNC: 4096,
  O_NONBLOCK: 2048,
  S_IFMT: 61440,
  S_IFREG: 32768,
  S_IFDIR: 16384,
  S_IFCHR: 8192,
  S_IFBLK: 24576,
  S_IFIFO: 4096,
  S_IFLNK: 40960,
  S_IFSOCK: 49152,
  S_IRWXU: 448,
  S_IRUSR: 256,
  S_IWUSR: 128,
  S_IXUSR: 64,
  S_IRWXG: 56,
  S_IRGRP: 32,
  S_IWGRP: 16,
  S_IXGRP: 8,
  S_IRWXO: 7,
  S_IROTH: 4,
  S_IWOTH: 2,
  S_IXOTH: 1,
});

const ERRNO_MAP = {
  EACCES: -13,
  EEXIST: -17,
  EINVAL: -22,
  EISDIR: -21,
  ENOENT: -2,
  ENOTDIR: -20,
  ENOTEMPTY: -39,
  ENOTSUP: -95,
  EPERM: -1,
  ENAMETOOLONG: -36,
  EBADF: -9,
};

function makeFsError(code, message, syscall, p) {
  const err = new Error(message || `${code}: ${syscall || 'fs'} error`);
  err.code = code || 'EACCES';
  err.errno = ERRNO_MAP[err.code] ?? -1;
  if (syscall) err.syscall = syscall;
  if (p !== undefined) err.path = p;
  return err;
}

function throwHostError(syscall, p) {
  const raw = hostLastError();
  let code = 'EACCES';
  let msg = `EACCES: permission denied, ${syscall} '${p}'`;
  if (typeof raw === 'string' && raw.length > 0) {
    const nl = raw.indexOf('\n');
    if (nl !== -1) {
      code = raw.slice(0, nl);
      msg = raw.slice(nl + 1);
    } else {
      msg = raw;
    }
  }
  throw makeFsError(code, msg, syscall, p);
}

function callHost(op, metaStr, dataBytes, syscall, p) {
  if (!hostFsCall) {
    throw makeFsError('EACCES', `EACCES: permission denied, ${syscall} '${p}'`, syscall, p);
  }
  const meta = encoder.encode(metaStr);
  const res = hostFsCall(op, meta, dataBytes || null);
  if (typeof res === 'number' && res < 0) {
    throwHostError(syscall, p);
  }
  return res;
}

function normalizePathArg(input, argName = 'path') {
  let str;
  if (typeof input === 'string') {
    str = input;
  } else if (Buffer.isBuffer(input) || input instanceof Uint8Array) {
    str = Buffer.from(input.buffer, input.byteOffset, input.byteLength).toString('utf8');
  } else if (input !== null && typeof input === 'object' && input instanceof URL) {
    str = fileURLToPath(input);
  } else {
    throw ERR_INVALID_ARG_TYPE(argName, ['string', 'Buffer', 'URL'], input);
  }
  if (str.indexOf('\0') !== -1) {
    throw ERR_INVALID_ARG_VALUE(argName, str, 'must be a string, Uint8Array, or URL without null bytes');
  }
  if (str.length === 0) {
    throw makeFsError('ENOENT', "ENOENT: no such file or directory, ''", 'fs', '');
  }
  const base = core.process.cwd();
  return pathPosix.resolve(base, str);
}

function normalizeEncoding(options) {
  if (options === undefined || options === null) return null;
  if (typeof options === 'string') return options;
  if (typeof options === 'object' && options.encoding !== undefined && options.encoding !== null) {
    return options.encoding;
  }
  return null;
}

function toBytes(data, encoding) {
  if (typeof data === 'string') {
    return Buffer.from(data, encoding || 'utf8');
  }
  if (Buffer.isBuffer(data)) return data;
  if (ArrayBuffer.isView(data)) {
    return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  }
  throw ERR_INVALID_ARG_TYPE('data', ['string', 'Buffer', 'TypedArray', 'DataView'], data);
}

// ---------------------------------------------------------------------------
// Stats and Dirent

export class Stats {
  constructor(isFile, isDirectory, isSymbolicLink, size, mode, atimeMs, mtimeMs, ctimeMs, birthtimeMs) {
    this._isFile = Boolean(isFile);
    this._isDirectory = Boolean(isDirectory);
    this._isSymbolicLink = Boolean(isSymbolicLink);
    this.dev = 0;
    this.ino = 0;
    this.mode = mode || (this._isDirectory ? 0o40755 : this._isSymbolicLink ? 0o120777 : 0o100644);
    this.nlink = 1;
    this.uid = 0;
    this.gid = 0;
    this.rdev = 0;
    this.size = Number(size) || 0;
    this.blksize = 4096;
    this.blocks = Math.ceil(this.size / 512);
    this.atimeMs = Number(atimeMs) || 0;
    this.mtimeMs = Number(mtimeMs) || 0;
    this.ctimeMs = Number(ctimeMs) || 0;
    this.birthtimeMs = Number(birthtimeMs) || 0;
    this.atime = new Date(this.atimeMs);
    this.mtime = new Date(this.mtimeMs);
    this.ctime = new Date(this.ctimeMs);
    this.birthtime = new Date(this.birthtimeMs);
  }

  isFile() { return this._isFile; }
  isDirectory() { return this._isDirectory; }
  isSymbolicLink() { return this._isSymbolicLink; }
  isBlockDevice() { return (this.mode & 0o170000) === 0o060000; }
  isCharacterDevice() { return false; }
  isFIFO() { return false; }
  isSocket() { return false; }
}

export class Dirent {
  constructor(name, kindBits, parentPath) {
    this.name = name;
    this.parentPath = parentPath;
    this.path = parentPath;
    this._bits = kindBits | 0;
  }

  isFile() { return (this._bits & 1) !== 0; }
  isDirectory() { return (this._bits & 2) !== 0; }
  isSymbolicLink() { return (this._bits & 4) !== 0; }
  isBlockDevice() { return false; }
  isCharacterDevice() { return false; }
  isFIFO() { return false; }
  isSocket() { return false; }
}

// ---------------------------------------------------------------------------
// Synchronous operations

export function readFileSync(pathInput, options) {
  const p = normalizePathArg(pathInput);
  const res = callHost(FS_OP_READ_FILE, p, null, 'open', p);
  const buf = res ? Buffer.from(res.buffer, res.byteOffset, res.byteLength) : Buffer.alloc(0);
  const enc = normalizeEncoding(options);
  return enc && enc !== 'buffer' ? buf.toString(enc) : buf;
}

export function writeFileSync(pathInput, data, options) {
  const p = normalizePathArg(pathInput);
  const enc = normalizeEncoding(options) || 'utf8';
  const flag = options && typeof options === 'object' && typeof options.flag === 'string'
    ? options.flag
    : 'w';
  const append = flag === 'a' || flag === 'a+' || flag === 'ax' || flag === 'ax+';
  if (flag === 'wx' || flag === 'wx+' || flag === 'ax' || flag === 'ax+') {
    if (existsSync(p)) {
      throw makeFsError('EEXIST', `EEXIST: file already exists, open '${p}'`, 'open', p);
    }
  }
  const bytes = toBytes(data, enc);
  callHost(FS_OP_WRITE_FILE, JSON.stringify([p, append]), bytes, 'open', p);
}

export function appendFileSync(pathInput, data, options) {
  const opts = typeof options === 'string'
    ? { encoding: options, flag: 'a' }
    : Object.assign({ flag: 'a' }, options || {});
  writeFileSync(pathInput, data, opts);
}

export function mkdirSync(pathInput, options) {
  const p = normalizePathArg(pathInput);
  const recursive = Boolean(options && typeof options === 'object' && options.recursive);
  callHost(FS_OP_MKDIR, JSON.stringify([p, recursive]), null, 'mkdir', p);
  return recursive ? p : undefined;
}

function readdirSingle(p, parentRel, withFileTypes, encoding) {
  const res = callHost(FS_OP_READDIR, p, null, 'scandir', p);
  const rows = JSON.parse(decoder.decode(res));
  const out = new Array(rows.length);
  for (let i = 0; i < rows.length; i++) {
    const [name, bits] = rows[i];
    const encodedName = encoding === 'buffer' ? Buffer.from(name, 'utf8') : name;
    out[i] = withFileTypes ? new Dirent(encodedName, bits, parentRel) : encodedName;
  }
  return out;
}

export function readdirSync(pathInput, options) {
  const p = normalizePathArg(pathInput);
  const withFileTypes = Boolean(options && typeof options === 'object' && options.withFileTypes);
  const recursive = Boolean(options && typeof options === 'object' && options.recursive);
  const encoding = normalizeEncoding(options);

  if (!recursive) {
    return readdirSingle(p, p, withFileTypes, encoding);
  }

  const results = [];
  const walk = (absDir, relPrefix) => {
    const res = callHost(FS_OP_READDIR, absDir, null, 'scandir', absDir);
    const rows = JSON.parse(decoder.decode(res));
    for (let i = 0; i < rows.length; i++) {
      const [name, bits] = rows[i];
      const rel = relPrefix ? `${relPrefix}/${name}` : name;
      if (withFileTypes) {
        const parent = relPrefix ? pathPosix.join(p, relPrefix) : p;
        const encodedName = encoding === 'buffer' ? Buffer.from(name, 'utf8') : name;
        results.push(new Dirent(encodedName, bits, parent));
      } else {
        results.push(encoding === 'buffer' ? Buffer.from(rel, 'utf8') : rel);
      }
      if ((bits & 2) !== 0) {
        walk(pathPosix.join(absDir, name), rel);
      }
    }
  };
  walk(p, '');
  return results;
}

function statInternal(pathInput, options, follow, syscall) {
  const p = normalizePathArg(pathInput);
  const throwIfNoEntry = !(options && typeof options === 'object' && options.throwIfNoEntry === false);
  try {
    const res = callHost(FS_OP_STAT, JSON.stringify([p, follow]), null, syscall, p);
    const row = JSON.parse(decoder.decode(res));
    return new Stats(row[0], row[1], row[2], row[3], row[4], row[5], row[6], row[7], row[8]);
  } catch (err) {
    if (!throwIfNoEntry && err && err.code === 'ENOENT') {
      return undefined;
    }
    throw err;
  }
}

export function statSync(pathInput, options) {
  return statInternal(pathInput, options, true, 'stat');
}

export function lstatSync(pathInput, options) {
  return statInternal(pathInput, options, false, 'lstat');
}

export function existsSync(pathInput) {
  try {
    return statSync(pathInput, { throwIfNoEntry: false }) !== undefined;
  } catch {
    return false;
  }
}

export function accessSync(pathInput, _mode) {
  statSync(pathInput);
}

export function unlinkSync(pathInput) {
  const p = normalizePathArg(pathInput);
  callHost(FS_OP_UNLINK, p, null, 'unlink', p);
}

export function rmSync(pathInput, options) {
  const p = normalizePathArg(pathInput);
  const recursive = Boolean(options && typeof options === 'object' && options.recursive);
  const force = Boolean(options && typeof options === 'object' && options.force);
  callHost(FS_OP_RM, JSON.stringify([p, recursive, force]), null, 'rm', p);
}

export function rmdirSync(pathInput, options) {
  const p = normalizePathArg(pathInput);
  const recursive = Boolean(options && typeof options === 'object' && options.recursive);
  callHost(FS_OP_RM, JSON.stringify([p, recursive, false]), null, 'rmdir', p);
}

export function renameSync(oldPath, newPath) {
  const from = normalizePathArg(oldPath, 'oldPath');
  const to = normalizePathArg(newPath, 'newPath');
  callHost(FS_OP_RENAME, JSON.stringify([from, to]), null, 'rename', from);
}

export function copyFileSync(src, dest, mode = 0) {
  const srcPath = normalizePathArg(src, 'src');
  const destPath = normalizePathArg(dest, 'dest');
  if ((mode & constants.COPYFILE_EXCL) !== 0 && existsSync(destPath)) {
    throw makeFsError('EEXIST', `EEXIST: file already exists, copyfile '${srcPath}' -> '${destPath}'`, 'copyfile', destPath);
  }
  const bytes = readFileSync(srcPath);
  writeFileSync(destPath, bytes);
}

export function realpathSync(pathInput, options) {
  const p = normalizePathArg(pathInput);
  const res = callHost(FS_OP_REALPATH, p, null, 'realpath', p);
  const buf = res ? Buffer.from(res.buffer, res.byteOffset, res.byteLength) : Buffer.from(p, 'utf8');
  const enc = normalizeEncoding(options);
  return enc === 'buffer' ? buf : buf.toString(enc || 'utf8');
}
realpathSync.native = realpathSync;

const MKDTEMP_CHARS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789';
const MAX_TRUNCATE_BYTES = 64 * 1024 * 1024;

function randomSuffix6() {
  const bytes = new Uint8Array(6);
  if (globalThis.crypto && typeof globalThis.crypto.getRandomValues === 'function') {
    globalThis.crypto.getRandomValues(bytes);
  } else {
    for (let i = 0; i < 6; i++) bytes[i] = Math.floor(Math.random() * 256);
  }
  let out = '';
  for (let i = 0; i < 6; i++) {
    out += MKDTEMP_CHARS[bytes[i] % MKDTEMP_CHARS.length];
  }
  return out;
}

export function mkdtempSync(prefix, options) {
  let str;
  if (typeof prefix === 'string') {
    str = prefix;
  } else if (Buffer.isBuffer(prefix) || prefix instanceof Uint8Array) {
    str = Buffer.from(prefix.buffer, prefix.byteOffset, prefix.byteLength).toString('utf8');
  } else {
    throw ERR_INVALID_ARG_TYPE('prefix', ['string', 'Buffer', 'Uint8Array'], prefix);
  }
  if (str.indexOf('\0') !== -1) {
    throw ERR_INVALID_ARG_VALUE('prefix', str, 'must be a string or Uint8Array without null bytes');
  }
  if (str.length === 0) {
    throw makeFsError('ENOENT', "ENOENT: no such file or directory, mkdtemp ''", 'mkdtemp', '');
  }
  const hadTrailingSlash = str.endsWith('/');
  let base = pathPosix.resolve(core.process.cwd(), str);
  if (hadTrailingSlash && !base.endsWith('/')) base += '/';

  for (let attempt = 0; attempt < 16; attempt++) {
    const candidate = base + randomSuffix6();
    if (existsSync(candidate)) continue;
    callHost(FS_OP_MKDIR, JSON.stringify([candidate, false]), null, 'mkdtemp', candidate);
    const enc = normalizeEncoding(options);
    return enc === 'buffer' ? Buffer.from(candidate, 'utf8') : candidate;
  }
  throw makeFsError('EEXIST', `EEXIST: file already exists, mkdtemp '${base}XXXXXX'`, 'mkdtemp', base);
}

export function truncateSync(pathInput, len = 0) {
  const p = normalizePathArg(pathInput);
  let targetLen = 0;
  if (len !== undefined && len !== null) {
    if (typeof len !== 'number' || !Number.isInteger(len)) {
      throw ERR_INVALID_ARG_TYPE('len', 'integer', len);
    }
    targetLen = len < 0 ? 0 : len;
  }
  if (targetLen > MAX_TRUNCATE_BYTES) {
    throw makeFsError('EFBIG', `EFBIG: file too large, truncate '${p}'`, 'truncate', p);
  }
  const existing = readFileSync(p);
  if (targetLen === existing.byteLength) return;
  if (targetLen < existing.byteLength) {
    writeFileSync(p, existing.subarray(0, targetLen));
  } else {
    const next = Buffer.alloc(targetLen);
    existing.copy(next, 0);
    writeFileSync(p, next);
  }
}

export function cpSync(src, dest, options) {
  const srcPath = normalizePathArg(src, 'src');
  const destPath = normalizePathArg(dest, 'dest');
  const opts = options && typeof options === 'object' ? options : {};
  const recursive = Boolean(opts.recursive);
  const force = opts.force !== false;
  const errorOnExist = Boolean(opts.errorOnExist);
  const filter = typeof opts.filter === 'function' ? opts.filter : null;

  const copyOne = (from, to) => {
    if (filter && !filter(from, to)) return;
    const st = statSync(from);
    if (st.isDirectory()) {
      if (!recursive) {
        throw makeNodeError(Error, 'ERR_FS_EISDIR', `Path is a directory: cp returned EISDIR (${from})`);
      }
      if (!existsSync(to)) {
        mkdirSync(to, { recursive: true });
      }
      const entries = readdirSync(from, { withFileTypes: true });
      for (let i = 0; i < entries.length; i++) {
        const name = entries[i].name;
        copyOne(pathPosix.join(from, name), pathPosix.join(to, name));
      }
      return;
    }
    if (existsSync(to)) {
      if (!force) {
        if (errorOnExist) {
          throw makeFsError('EEXIST', `EEXIST: file already exists, cp '${from}' -> '${to}'`, 'cp', to);
        }
        return;
      }
    }
    const parent = pathPosix.dirname(to);
    if (parent && parent !== '/' && !existsSync(parent)) {
      mkdirSync(parent, { recursive: true });
    }
    const bytes = readFileSync(from);
    writeFileSync(to, bytes);
  };

  copyOne(srcPath, destPath);
}

// ---------------------------------------------------------------------------
// Virtual file descriptor table (openSync, closeSync, fstatSync, readSync,
// writeSync, ftruncateSync, fsyncSync, fdatasyncSync, promises.open).

const MAX_OPEN_FDS = 1024;
const _openFds = new Map();
let _nextFd = 10;

function getOpenFd(fd, syscall) {
  if (typeof fd !== 'number' || !Number.isInteger(fd) || fd < 0) {
    throw ERR_INVALID_ARG_TYPE('fd', 'integer', fd);
  }
  const entry = _openFds.get(fd);
  if (!entry) {
    throw makeFsError('EBADF', `EBADF: bad file descriptor, ${syscall}`, syscall);
  }
  return entry;
}

function allocFdEntry(path, flags, pos, native = -1) {
  if (_openFds.size >= MAX_OPEN_FDS) {
    if (native >= 0) hostFsCall(FS_OP_FD_CLOSE, encoder.encode(`${native}`), null);
    throw makeFsError('EMFILE', `EMFILE: too many open files, open '${path}'`, 'open', path);
  }
  const fd = _nextFd++;
  _openFds.set(fd, { path, flags, pos, native });
  return fd;
}

function isNativeFsPath(p) {
  return p === '/dev/nvme0n1' || p === '/nvme' || p.startsWith('/nvme/');
}

function nativeFdCall(op, entry, meta, dataBytes, syscall) {
  const res = hostFsCall(op, encoder.encode(meta), dataBytes);
  if (typeof res === 'number' && res < 0) {
    throwHostError(syscall, entry.path);
  }
  return res;
}

function normalizeFlags(flags) {
  if (flags === undefined || flags === null) return 'r';
  if (typeof flags === 'string') return flags;
  if (typeof flags === 'number') {
    const rdwr = (flags & constants.O_RDWR) !== 0;
    const wronly = (flags & constants.O_WRONLY) !== 0;
    const append = (flags & constants.O_APPEND) !== 0;
    const excl = (flags & constants.O_EXCL) !== 0;
    if (append) return excl ? (rdwr ? 'ax+' : 'ax') : (rdwr ? 'a+' : 'a');
    if (wronly || rdwr) {
      if ((flags & constants.O_CREAT) !== 0 || (flags & constants.O_TRUNC) !== 0) {
        return excl ? (rdwr ? 'wx+' : 'wx') : (rdwr ? 'w+' : 'w');
      }
      return rdwr ? 'r+' : 'w';
    }
    return 'r';
  }
  throw ERR_INVALID_ARG_TYPE('flags', ['string', 'number'], flags);
}

export function openSync(pathInput, flags = 'r', _mode) {
  const p = normalizePathArg(pathInput);
  const f = normalizeFlags(flags);
  const isReadOnly = f === 'r' || f === 'rs';
  const isReadPlus = f === 'r+' || f === 'rs+';
  const isExcl = f === 'wx' || f === 'wx+' || f === 'ax' || f === 'ax+';
  const isAppend = f === 'a' || f === 'a+' || f === 'ax' || f === 'ax+';
  const isWriteTrunc = f === 'w' || f === 'w+' || f === 'wx' || f === 'wx+';

  if (hostFsCall && isNativeFsPath(p)) {
    const native = hostFsCall(FS_OP_FD_OPEN, encoder.encode(JSON.stringify([p, f])), null);
    if (typeof native === 'number' && native >= 0) {
      return allocFdEntry(p, f, 0, native);
    }
  }
  if (isExcl && existsSync(p)) {
    throw makeFsError('EEXIST', `EEXIST: file already exists, open '${p}'`, 'open', p);
  }
  let pos = 0;
  if (isReadOnly || isReadPlus) {
    statSync(p);
  } else if (isWriteTrunc) {
    writeFileSync(p, Buffer.alloc(0));
  } else if (isAppend) {
    if (!existsSync(p)) {
      writeFileSync(p, Buffer.alloc(0));
    } else {
      pos = statSync(p).size;
    }
  } else {
    throw ERR_INVALID_ARG_VALUE('flags', flags);
  }
  return allocFdEntry(p, f, pos);
}

export function closeSync(fd) {
  const entry = getOpenFd(fd, 'close');
  _openFds.delete(fd);
  if (entry.native >= 0) nativeFdCall(FS_OP_FD_CLOSE, entry, `${entry.native}`, null, 'close');
}

export function fstatSync(fd, options) {
  const entry = getOpenFd(fd, 'fstat');
  return statSync(entry.path, options);
}

export function ftruncateSync(fd, len = 0) {
  const entry = getOpenFd(fd, 'ftruncate');
  truncateSync(entry.path, len);
  const nextLen = typeof len === 'number' && len > 0 ? len : 0;
  if (entry.pos > nextLen) entry.pos = nextLen;
}

export function fsyncSync(fd) {
  const entry = getOpenFd(fd, 'fsync');
  if (entry.native >= 0) nativeFdCall(FS_OP_FD_SYNC, entry, `${entry.native}`, null, 'fsync');
}

export function fdatasyncSync(fd) {
  const entry = getOpenFd(fd, 'fdatasync');
  if (entry.native >= 0) nativeFdCall(FS_OP_FD_SYNC, entry, `${entry.native}`, null, 'fdatasync');
}

export function readSync(fd, buffer, offsetOrOptions, length, position) {
  const entry = getOpenFd(fd, 'read');
  if (!ArrayBuffer.isView(buffer)) {
    throw ERR_INVALID_ARG_TYPE('buffer', ['Buffer', 'TypedArray', 'DataView'], buffer);
  }
  let offset = 0;
  let len = buffer.byteLength;
  let pos = null;
  if (offsetOrOptions !== null && typeof offsetOrOptions === 'object') {
    offset = offsetOrOptions.offset ?? 0;
    len = offsetOrOptions.length ?? (buffer.byteLength - offset);
    pos = offsetOrOptions.position ?? null;
  } else {
    if (offsetOrOptions !== undefined) offset = offsetOrOptions;
    if (length !== undefined) len = length;
    if (position !== undefined) pos = position;
  }
  const start = pos !== null && pos !== undefined && pos >= 0 ? pos : entry.pos;
  if (entry.native >= 0) {
    const want = Math.min(len, buffer.byteLength - offset);
    if (want <= 0) return 0;
    const dst = new Uint8Array(buffer.buffer, buffer.byteOffset + offset, want);
    const res = nativeFdCall(FS_OP_FD_READ, entry, `${entry.native} ${start} ${want}`, dst, 'read');
    const n = typeof res === 'number' ? res : res.byteLength;
    if (typeof res !== 'number' && n > 0) dst.subarray(0, n).set(res);
    if (pos === null || pos === undefined || pos < 0) entry.pos = start + n;
    return n;
  }
  const data = readFileSync(entry.path);
  if (start >= data.byteLength || len <= 0) return 0;
  const n = Math.min(len, data.byteLength - start, buffer.byteLength - offset);
  const dst = new Uint8Array(buffer.buffer, buffer.byteOffset + offset, n);
  dst.set(data.subarray(start, start + n));
  if (pos === null || pos === undefined || pos < 0) {
    entry.pos = start + n;
  }
  return n;
}

export function writeSync(fd, bufferOrString, offsetOrPosition, lengthOrEncoding, position) {
  const entry = getOpenFd(fd, 'write');
  let slice;
  let pos = null;
  if (typeof bufferOrString === 'string') {
    const enc = typeof lengthOrEncoding === 'string' ? lengthOrEncoding : 'utf8';
    slice = Buffer.from(bufferOrString, enc);
    if (typeof offsetOrPosition === 'number') pos = offsetOrPosition;
  } else if (ArrayBuffer.isView(bufferOrString)) {
    const off = typeof offsetOrPosition === 'number' ? offsetOrPosition : 0;
    const len = typeof lengthOrEncoding === 'number' ? lengthOrEncoding : (bufferOrString.byteLength - off);
    slice = new Uint8Array(bufferOrString.buffer, bufferOrString.byteOffset + off, len);
    if (typeof position === 'number') pos = position;
  } else {
    throw ERR_INVALID_ARG_TYPE('buffer', ['string', 'Buffer', 'TypedArray', 'DataView'], bufferOrString);
  }
  const isAppend = entry.flags.startsWith('a');
  if (entry.native >= 0) {
    const at = isAppend ? -1 : (pos !== null && pos >= 0 ? pos : entry.pos);
    const n = nativeFdCall(FS_OP_FD_WRITE, entry, `${entry.native} ${at}`, slice, 'write');
    if (isAppend || pos === null || pos < 0) entry.pos = (isAppend ? entry.pos : at) + n;
    return n;
  }
  const existing = existsSync(entry.path) ? readFileSync(entry.path) : Buffer.alloc(0);
  const start = isAppend
    ? existing.byteLength
    : (pos !== null && pos >= 0 ? pos : entry.pos);
  const end = start + slice.byteLength;
  if (end > MAX_TRUNCATE_BYTES) {
    throw makeFsError('EFBIG', `EFBIG: file too large, write '${entry.path}'`, 'write', entry.path);
  }
  const out = Buffer.alloc(Math.max(existing.byteLength, end));
  existing.copy(out, 0);
  out.set(slice, start);
  writeFileSync(entry.path, out);
  if (pos === null || pos < 0 || isAppend) {
    entry.pos = end;
  }
  return slice.byteLength;
}

// ---------------------------------------------------------------------------
// Callback-based async wrappers (defer cleanly via nextTick, preserving ALS).

function wrapAsync(syncFn) {
  return function asyncFsOp(...args) {
    const cb = args.pop();
    if (typeof cb !== 'function') {
      throw ERR_INVALID_ARG_TYPE('cb', 'function', cb);
    }
    nextTick(() => {
      try {
        const result = syncFn(...args);
        cb(null, result);
      } catch (err) {
        cb(err);
      }
    });
  };
}

export const readFile = wrapAsync(readFileSync);
export const writeFile = wrapAsync(writeFileSync);
export const appendFile = wrapAsync(appendFileSync);
export const mkdir = wrapAsync(mkdirSync);
export const readdir = wrapAsync(readdirSync);
export const stat = wrapAsync(statSync);
export const lstat = wrapAsync(lstatSync);
export const access = wrapAsync(accessSync);
export const unlink = wrapAsync(unlinkSync);
export const rm = wrapAsync(rmSync);
export const rmdir = wrapAsync(rmdirSync);
export const rename = wrapAsync(renameSync);
export const copyFile = wrapAsync(copyFileSync);
export const realpath = wrapAsync(realpathSync);
realpath.native = realpath;
export const mkdtemp = wrapAsync(mkdtempSync);
export const truncate = wrapAsync(truncateSync);
export const cp = wrapAsync(cpSync);
export const open = wrapAsync(openSync);
export const close = wrapAsync(closeSync);
export const fstat = wrapAsync(fstatSync);
export const ftruncate = wrapAsync(ftruncateSync);
export const fsync = wrapAsync(fsyncSync);
export const fdatasync = wrapAsync(fdatasyncSync);

export function read(fd, buffer, ...rest) {
  const cb = rest.pop();
  if (typeof cb !== 'function') throw ERR_INVALID_ARG_TYPE('cb', 'function', cb);
  nextTick(() => {
    try {
      const bytesRead = readSync(fd, buffer, ...rest);
      cb(null, bytesRead, buffer);
    } catch (err) {
      cb(err);
    }
  });
}

export function write(fd, data, ...rest) {
  const cb = rest.pop();
  if (typeof cb !== 'function') throw ERR_INVALID_ARG_TYPE('cb', 'function', cb);
  nextTick(() => {
    try {
      const bytesWritten = writeSync(fd, data, ...rest);
      cb(null, bytesWritten, data);
    } catch (err) {
      cb(err);
    }
  });
}

export function exists(pathInput, cb) {
  if (typeof cb !== 'function') throw ERR_INVALID_ARG_TYPE('cb', 'function', cb);
  nextTick(() => cb(existsSync(pathInput)));
}

// ---------------------------------------------------------------------------
// Streams: ReadStream & WriteStream

export class ReadStream extends Readable {
  constructor(pathInput, options) {
    const opts = typeof options === 'string'
      ? { encoding: options }
      : Object.assign({}, options || {});
    super({
      highWaterMark: opts.highWaterMark ?? 65536,
      encoding: opts.encoding,
      autoDestroy: opts.autoDestroy !== false,
      emitClose: opts.emitClose !== false,
      signal: opts.signal,
    });
    this.path = normalizePathArg(pathInput);
    this.flags = opts.flags || 'r';
    this.start = opts.start !== undefined ? opts.start : 0;
    this.end = opts.end !== undefined ? opts.end : Infinity;
    this.bytesRead = 0;
    this.fd = null;
    this.pending = true;
    this._buffer = null;
    this._pos = 0;
    this._chunkSize = opts.highWaterMark ?? 65536;
    this._opened = false;
  }

  _construct(callback) {
    nextTick(() => {
      try {
        const raw = readFileSync(this.path);
        const start = Math.max(0, Math.min(this.start, raw.byteLength));
        const endExclusive = Number.isFinite(this.end)
          ? Math.min(raw.byteLength, this.end + 1)
          : raw.byteLength;
        this._buffer = start <= endExclusive ? raw.subarray(start, endExclusive) : Buffer.alloc(0);
        this._pos = 0;
        this.fd = allocFdEntry(this.path, this.flags, start);
        this.pending = false;
        this._opened = true;
        this.emit('open', this.fd);
        this.emit('ready');
        callback();
      } catch (err) {
        this.pending = false;
        callback(err);
      }
    });
  }

  _read(size) {
    if (!this._buffer) return;
    if (this._pos >= this._buffer.byteLength) {
      this.push(null);
      return;
    }
    const n = Math.min(size || this._chunkSize, this._buffer.byteLength - this._pos);
    const slice = this._buffer.subarray(this._pos, this._pos + n);
    this._pos += n;
    this.bytesRead += slice.byteLength;
    this.push(slice);
    if (this._pos >= this._buffer.byteLength) {
      this.push(null);
    }
  }

  _destroy(err, callback) {
    if (this.fd !== null) {
      _openFds.delete(this.fd);
      this.fd = null;
    }
    this._buffer = null;
    callback(err);
  }
}

export class WriteStream extends Writable {
  constructor(pathInput, options) {
    const opts = typeof options === 'string'
      ? { encoding: options }
      : Object.assign({}, options || {});
    super({
      highWaterMark: opts.highWaterMark ?? 16384,
      defaultEncoding: opts.encoding || 'utf8',
      autoDestroy: opts.autoDestroy !== false,
      emitClose: opts.emitClose !== false,
      signal: opts.signal,
    });
    this.path = normalizePathArg(pathInput);
    this.flags = opts.flags || 'w';
    this.bytesWritten = 0;
    this.fd = null;
    this.pending = true;
    this._chunks = [];
    this._append = this.flags === 'a' || this.flags === 'a+' || this.flags === 'ax' || this.flags === 'ax+';
  }

  _construct(callback) {
    nextTick(() => {
      try {
        if ((this.flags === 'wx' || this.flags === 'ax') && existsSync(this.path)) {
          throw makeFsError('EEXIST', `EEXIST: file already exists, open '${this.path}'`, 'open', this.path);
        }
        this.fd = allocFdEntry(this.path, this.flags, 0);
        this.pending = false;
        this.emit('open', this.fd);
        this.emit('ready');
        callback();
      } catch (err) {
        this.pending = false;
        callback(err);
      }
    });
  }

  _write(chunk, encoding, callback) {
    const buf = Buffer.isBuffer(chunk)
      ? chunk
      : (ArrayBuffer.isView(chunk)
          ? Buffer.from(chunk.buffer, chunk.byteOffset, chunk.byteLength)
          : Buffer.from(String(chunk), encoding || 'utf8'));
    this._chunks.push(buf);
    this.bytesWritten += buf.byteLength;
    callback();
  }

  _final(callback) {
    try {
      const merged = this._chunks.length === 0
        ? Buffer.alloc(0)
        : (this._chunks.length === 1 ? this._chunks[0] : Buffer.concat(this._chunks));
      this._chunks = [];
      writeFileSync(this.path, merged, { flag: this._append ? 'a' : 'w' });
      callback();
    } catch (err) {
      callback(err);
    }
  }

  _destroy(err, callback) {
    if (this.fd !== null) {
      _openFds.delete(this.fd);
      this.fd = null;
    }
    this._chunks = [];
    callback(err);
  }
}

export const FileReadStream = ReadStream;
export const FileWriteStream = WriteStream;

export function createReadStream(pathInput, options) {
  return new ReadStream(pathInput, options);
}

export function createWriteStream(pathInput, options) {
  return new WriteStream(pathInput, options);
}

// ---------------------------------------------------------------------------
// Promises API (shared with node:fs/promises)

function wrapPromise(syncFn) {
  return function promiseFsOp(...args) {
    return new Promise((resolve, reject) => {
      nextTick(() => {
        try {
          resolve(syncFn(...args));
        } catch (err) {
          reject(err);
        }
      });
    });
  };
}

class FileHandle {
  constructor(fd) {
    this.fd = fd;
    this._closed = false;
  }

  async stat(options) {
    return fstatSync(this.fd, options);
  }

  async read(buffer, offset, length, position) {
    const buf = buffer || Buffer.alloc(16384);
    const bytesRead = readSync(this.fd, buf, offset, length, position);
    return { bytesRead, buffer: buf };
  }

  async write(data, offset, length, position) {
    const bytesWritten = writeSync(this.fd, data, offset, length, position);
    return { bytesWritten, buffer: data };
  }

  async readFile(options) {
    const entry = getOpenFd(this.fd, 'readFile');
    return readFileSync(entry.path, options);
  }

  async writeFile(data, options) {
    const entry = getOpenFd(this.fd, 'writeFile');
    writeFileSync(entry.path, data, options);
  }

  async truncate(len = 0) {
    ftruncateSync(this.fd, len);
  }

  async sync() {
    fsyncSync(this.fd);
  }

  async datasync() {
    fdatasyncSync(this.fd);
  }

  async close() {
    if (this._closed) return;
    this._closed = true;
    closeSync(this.fd);
  }

  async [Symbol.asyncDispose]() {
    await this.close();
  }
}

export class Dir {
  constructor(dirPath, entries) {
    this.path = dirPath;
    this._entries = entries;
    this._index = 0;
    this._closed = false;
  }

  readSync() {
    if (this._closed) {
      throw makeNodeError(Error, 'ERR_DIR_CLOSED', 'Directory handle was closed');
    }
    if (this._index >= this._entries.length) return null;
    return this._entries[this._index++];
  }

  read(callback) {
    if (typeof callback === 'function') {
      nextTick(() => {
        try {
          callback(null, this.readSync());
        } catch (err) {
          callback(err);
        }
      });
      return;
    }
    return new Promise((resolve, reject) => {
      nextTick(() => {
        try {
          resolve(this.readSync());
        } catch (err) {
          reject(err);
        }
      });
    });
  }

  closeSync() {
    if (this._closed) {
      throw makeNodeError(Error, 'ERR_DIR_CLOSED', 'Directory handle was closed');
    }
    this._closed = true;
    this._entries = [];
  }

  close(callback) {
    if (typeof callback === 'function') {
      nextTick(() => {
        try {
          this.closeSync();
          callback(null);
        } catch (err) {
          callback(err);
        }
      });
      return;
    }
    return new Promise((resolve, reject) => {
      nextTick(() => {
        try {
          this.closeSync();
          resolve();
        } catch (err) {
          reject(err);
        }
      });
    });
  }

  [Symbol.dispose]() {
    if (!this._closed) this.closeSync();
  }

  async [Symbol.asyncDispose]() {
    if (!this._closed) this.closeSync();
  }

  async *[Symbol.asyncIterator]() {
    try {
      while (true) {
        const entry = this.readSync();
        if (entry === null) break;
        yield entry;
      }
    } finally {
      if (!this._closed) this.closeSync();
    }
  }
}

export function opendirSync(pathInput, options) {
  const p = normalizePathArg(pathInput);
  const opts = options && typeof options === 'object'
    ? Object.assign({}, options, { withFileTypes: true })
    : { withFileTypes: true };
  const entries = readdirSync(p, opts);
  return new Dir(p, entries);
}

export function opendir(pathInput, options, callback) {
  if (typeof options === 'function') {
    callback = options;
    options = undefined;
  }
  if (typeof callback !== 'function') {
    throw ERR_INVALID_ARG_TYPE('callback', 'function', callback);
  }
  nextTick(() => {
    try {
      callback(null, opendirSync(pathInput, options));
    } catch (err) {
      callback(err);
    }
  });
}

export function readvSync(fd, buffers, position) {
  if (!Array.isArray(buffers)) {
    throw ERR_INVALID_ARG_TYPE('buffers', 'ArrayBufferView[]', buffers);
  }
  let total = 0;
  let pos = typeof position === 'number' ? position : null;
  for (let i = 0; i < buffers.length; i++) {
    const view = buffers[i];
    if (!ArrayBuffer.isView(view)) {
      throw ERR_INVALID_ARG_TYPE(`buffers[${i}]`, 'ArrayBufferView', view);
    }
    const n = readSync(fd, view, 0, view.byteLength, pos);
    total += n;
    if (pos !== null) pos += n;
    if (n < view.byteLength) break;
  }
  return total;
}

export function readv(fd, buffers, position, callback) {
  if (typeof position === 'function') {
    callback = position;
    position = null;
  }
  if (typeof callback !== 'function') {
    throw ERR_INVALID_ARG_TYPE('callback', 'function', callback);
  }
  nextTick(() => {
    try {
      const bytesRead = readvSync(fd, buffers, position);
      callback(null, bytesRead, buffers);
    } catch (err) {
      callback(err);
    }
  });
}

export function writevSync(fd, buffers, position) {
  if (!Array.isArray(buffers)) {
    throw ERR_INVALID_ARG_TYPE('buffers', 'ArrayBufferView[]', buffers);
  }
  let total = 0;
  let pos = typeof position === 'number' ? position : null;
  for (let i = 0; i < buffers.length; i++) {
    const view = buffers[i];
    if (!ArrayBuffer.isView(view)) {
      throw ERR_INVALID_ARG_TYPE(`buffers[${i}]`, 'ArrayBufferView', view);
    }
    const n = writeSync(fd, view, 0, view.byteLength, pos);
    total += n;
    if (pos !== null) pos += n;
  }
  return total;
}

export function writev(fd, buffers, position, callback) {
  if (typeof position === 'function') {
    callback = position;
    position = null;
  }
  if (typeof callback !== 'function') {
    throw ERR_INVALID_ARG_TYPE('callback', 'function', callback);
  }
  nextTick(() => {
    try {
      const bytesWritten = writevSync(fd, buffers, position);
      callback(null, bytesWritten, buffers);
    } catch (err) {
      callback(err);
    }
  });
}

export async function openAsBlob(pathInput, options) {
  const bytes = readFileSync(pathInput);
  const type = options && typeof options === 'object' && options.type ? String(options.type) : '';
  return new Blob([bytes], { type });
}

export function mkdtempDisposableSync(prefix, options) {
  const dirPath = mkdtempSync(prefix, options);
  let removed = false;
  const remove = () => {
    if (removed) return;
    removed = true;
    rmSync(dirPath, { recursive: true, force: true });
  };
  return {
    path: dirPath,
    remove,
    [Symbol.dispose]: remove,
  };
}

export function statfsSync(pathInput, options) {
  const p = normalizePathArg(pathInput);
  statSync(p);
  const bigint = Boolean(options && typeof options === 'object' && options.bigint);
  const v = (n) => (bigint ? BigInt(n) : n);
  return {
    type: v(0),
    bsize: v(4096),
    blocks: v(0),
    bfree: v(0),
    bavail: v(0),
    files: v(0),
    ffree: v(0),
  };
}

export function statfs(pathInput, options, callback) {
  if (typeof options === 'function') {
    callback = options;
    options = undefined;
  }
  if (typeof callback !== 'function') {
    throw ERR_INVALID_ARG_TYPE('callback', 'function', callback);
  }
  nextTick(() => {
    try {
      callback(null, statfsSync(pathInput, options));
    } catch (err) {
      callback(err);
    }
  });
}

function makeUnsupportedSync(syscall) {
  return function unsupportedFsSync(p) {
    const pathStr = typeof p === 'string' || p instanceof URL || ArrayBuffer.isView(p)
      ? normalizePathArg(p)
      : undefined;
    throw makeFsError('ENOSYS', `${syscall} is not supported in the sandboxed virtual filesystem`, syscall, pathStr);
  };
}

function makeUnsupportedCb(syscall) {
  const syncFn = makeUnsupportedSync(syscall);
  return function unsupportedFsCb(...args) {
    const cb = args[args.length - 1];
    if (typeof cb !== 'function') {
      throw ERR_INVALID_ARG_TYPE('callback', 'function', cb);
    }
    nextTick(() => {
      try {
        syncFn(args[0]);
      } catch (err) {
        cb(err);
      }
    });
  };
}

export const chmodSync = makeUnsupportedSync('chmod');
export const chmod = makeUnsupportedCb('chmod');
export const chownSync = makeUnsupportedSync('chown');
export const chown = makeUnsupportedCb('chown');
export const lchmodSync = makeUnsupportedSync('lchmod');
export const lchmod = makeUnsupportedCb('lchmod');
export const lchownSync = makeUnsupportedSync('lchown');
export const lchown = makeUnsupportedCb('lchown');
export const fchmodSync = makeUnsupportedSync('fchmod');
export const fchmod = makeUnsupportedCb('fchmod');
export const fchownSync = makeUnsupportedSync('fchown');
export const fchown = makeUnsupportedCb('fchown');
export const utimesSync = makeUnsupportedSync('utimes');
export const utimes = makeUnsupportedCb('utimes');
export const lutimesSync = makeUnsupportedSync('lutimes');
export const lutimes = makeUnsupportedCb('lutimes');
export const futimesSync = makeUnsupportedSync('futimes');
export const futimes = makeUnsupportedCb('futimes');
export const linkSync = makeUnsupportedSync('link');
export const link = makeUnsupportedCb('link');
export const symlinkSync = makeUnsupportedSync('symlink');
export const symlink = makeUnsupportedCb('symlink');
export const readlinkSync = makeUnsupportedSync('readlink');
export const readlink = makeUnsupportedCb('readlink');
export const watch = makeUnsupportedSync('watch');
export const watchFile = makeUnsupportedSync('watchFile');
export function unwatchFile() {}
export const globSync = makeUnsupportedSync('glob');
export const glob = makeUnsupportedCb('glob');

export const promises = {
  constants,
  open: wrapPromise((pathInput, flags = 'r', mode) => new FileHandle(openSync(pathInput, flags, mode))),
  opendir: wrapPromise(opendirSync),
  readFile: wrapPromise(readFileSync),
  writeFile: wrapPromise(writeFileSync),
  appendFile: wrapPromise(appendFileSync),
  mkdir: wrapPromise(mkdirSync),
  readdir: wrapPromise(readdirSync),
  stat: wrapPromise(statSync),
  lstat: wrapPromise(lstatSync),
  statfs: wrapPromise(statfsSync),
  access: wrapPromise(accessSync),
  unlink: wrapPromise(unlinkSync),
  rm: wrapPromise(rmSync),
  rmdir: wrapPromise(rmdirSync),
  rename: wrapPromise(renameSync),
  copyFile: wrapPromise(copyFileSync),
  realpath: wrapPromise(realpathSync),
  mkdtemp: wrapPromise(mkdtempSync),
  mkdtempDisposable: wrapPromise((prefix, options) => {
    const dir = mkdtempDisposableSync(prefix, options);
    return {
      path: dir.path,
      async remove() { dir.remove(); },
      async [Symbol.asyncDispose]() { dir.remove(); },
    };
  }),
  truncate: wrapPromise(truncateSync),
  cp: wrapPromise(cpSync),
  chmod: wrapPromise(chmodSync),
  chown: wrapPromise(chownSync),
  lchmod: wrapPromise(lchmodSync),
  lchown: wrapPromise(lchownSync),
  utimes: wrapPromise(utimesSync),
  lutimes: wrapPromise(lutimesSync),
  link: wrapPromise(linkSync),
  symlink: wrapPromise(symlinkSync),
  readlink: wrapPromise(readlinkSync),
  watch: wrapPromise(watch),
  glob: wrapPromise(globSync),
};

const fsExports = {
  constants,
  Stats,
  Dirent,
  Dir,
  ReadStream,
  WriteStream,
  FileReadStream,
  FileWriteStream,
  openSync,
  closeSync,
  fstatSync,
  readSync,
  writeSync,
  readvSync,
  writevSync,
  ftruncateSync,
  fsyncSync,
  fdatasyncSync,
  opendirSync,
  readFileSync,
  writeFileSync,
  appendFileSync,
  mkdirSync,
  readdirSync,
  statSync,
  lstatSync,
  statfsSync,
  existsSync,
  accessSync,
  unlinkSync,
  rmSync,
  rmdirSync,
  renameSync,
  copyFileSync,
  realpathSync,
  mkdtempSync,
  mkdtempDisposableSync,
  truncateSync,
  cpSync,
  chmodSync,
  chownSync,
  lchmodSync,
  lchownSync,
  fchmodSync,
  fchownSync,
  utimesSync,
  lutimesSync,
  futimesSync,
  linkSync,
  symlinkSync,
  readlinkSync,
  globSync,
  open,
  close,
  fstat,
  read,
  write,
  readv,
  writev,
  ftruncate,
  fsync,
  fdatasync,
  opendir,
  openAsBlob,
  readFile,
  writeFile,
  appendFile,
  mkdir,
  readdir,
  stat,
  lstat,
  statfs,
  exists,
  access,
  unlink,
  rm,
  rmdir,
  rename,
  copyFile,
  realpath,
  mkdtemp,
  truncate,
  cp,
  chmod,
  chown,
  lchmod,
  lchown,
  fchmod,
  fchown,
  utimes,
  lutimes,
  futimes,
  link,
  symlink,
  readlink,
  watch,
  watchFile,
  unwatchFile,
  glob,
  createReadStream,
  createWriteStream,
  promises,
};

export default fsExports;
